// The layer's use of D3D12 Memory Allocator (D3D12MemAlloc.h, D3D12MemAlloc.cpp: AMD's, v3.3.0, as
// released; LICENSE.txt, NOTICES.txt), as C functions for `leonida_gpu::texheap`.
//
// A texture is placed in a piece of a heap of one of three pools of the allocator's: by what the heap
// may hold (textures that are targets, and those that are not: as the lowest heap tier wants them),
// and the textures placed on 4 KiB apart from the others (below).
// The pools have a fixed heap size. That is what keeps the allocator's own budget rule out: in its
// default pools, and in a pool that sizes its heaps itself, an allocation made while the process is
// over the system's budget gets a heap of its own before the heaps there are looked at
// (`CalcAllocationParams`, `AllocateMemory`), so their free space is never taken again and every
// texture is a heap. A pool with a fixed heap size has no such path. Whether a pool may make a heap
// is the caller's word (`grow`).
//
// A small texture is placed on 4 KiB where the host allows it (`on_4k`): at the default alignment
// every texture takes a multiple of 64 KiB, and most streamed textures are smaller than that. The
// allocator asks for it only on its own `CreateResource` path, which would own the texture; here
// the caller's `AllocateMemory` is given the sizes the device answers. These textures have heaps of
// their own: tens of thousands of pieces of a few KiB, taken and given back among pieces of
// megabytes, leave free space in which no large texture fits, and a heap is then made for one with
// hundreds of megabytes free (a drive as a Series S: 12 heaps made so with 600 to 870 MB free).
//
// The piece is the texture's private data, so it goes back to the allocator when the host destroys
// the texture, whoever held it last. It is held through a `Held` of this file's, which keeps the bytes
// each heap of the pools has taken: a heap goes back to the system only once it is empty, and the
// title's streaming leaves most heaps holding a few textures each (a drive at 4K output on a card of
// 8 GB: 21 heaps of 64 MB holding 440 to 500 MB, 700 to 900 MB of them free while the card was past
// its budget). `leonida_d3d12ma_pools` says how full the heaps are, `leonida_d3d12ma_sparse` lists
// those that hold little and `leonida_d3d12ma_relocate` places a texture like one of theirs in a
// fuller heap, for `crate::mips` to move the handles' textures out (`LEONIDA_TEX_COMPACT`).
//
// No exception leaves this file: the account's map may throw `std::bad_alloc` when the process is
// short of memory; a piece whose heap could not be counted is placed all the same and left out of
// the account (its heap is then never listed as sparse), and a listing that could not be made is
// empty.
#include "D3D12MemAlloc.h"

#include <algorithm>
#include <atomic>
#include <mutex>
#include <unordered_map>
#include <utility>
#include <vector>

// {5C2E8E1B-93F4-4B0C-A6D1-3E7F0B2A9C44}
static const GUID PIECE = { 0x5c2e8e1b, 0x93f4, 0x4b0c, { 0xa6, 0xd1, 0x3e, 0x7f, 0x0b, 0x2a, 0x9c, 0x44 } };

// What a heap of the pools holds: the bytes of its pieces taken, and its pool.
struct Taken {
    UINT64 bytes;
    int pool;
};

struct Heaps {
    D3D12MA::Allocator* allocator;
    // [0] textures that are no targets, [1] targets, [2] textures placed on 4 KiB (no targets).
    D3D12MA::Pool* pools[3];
    UINT64 block;
    // The pools' heaps that hold a piece, by heap (`Held`).
    std::mutex lock;
    std::unordered_map<ID3D12Heap*, Taken> taken;
};

// A piece held by its texture (its private data): the allocation, and where it lies for the account.
// Its last release takes its bytes out of its heap's count and gives the piece back.
struct Held final : IUnknown {
    std::atomic<ULONG> refs{1};
    Heaps* heaps;
    D3D12MA::Allocation* allocation;
    ID3D12Heap* heap;
    UINT64 bytes;
    // Its pool, -1 for a heap of its own; `counted`: its bytes are in `heaps->taken`.
    int pool;
    bool counted;

    Held(Heaps* h, D3D12MA::Allocation* a, int p) : heaps(h), allocation(a), heap(a->GetHeap()), bytes(a->GetSize()), pool(p), counted(false) {
        if (pool < 0 || !heap) return;
        try {
            std::lock_guard<std::mutex> g(heaps->lock);
            Taken& t = heaps->taken[heap];
            t.bytes += bytes;
            t.pool = pool;
            counted = true;
        } catch (...) {
        }
    }

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** out) override {
        if (!out) return E_POINTER;
        if (riid == IID_IUnknown) {
            AddRef();
            *out = static_cast<IUnknown*>(this);
            return S_OK;
        }
        *out = nullptr;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG left = --refs;
        if (left == 0) {
            if (counted) {
                std::lock_guard<std::mutex> g(heaps->lock);
                auto it = heaps->taken.find(heap);
                if (it != heaps->taken.end()) {
                    it->second.bytes -= (std::min)(it->second.bytes, bytes);
                    // Erased while the heap is still the allocator's: its address is not another's yet.
                    if (it->second.bytes == 0) heaps->taken.erase(it);
                }
            }
            allocation->Release();
            delete this;
        }
        return left;
    }
};

// The piece `texture` holds, with a reference; none for a texture not placed here.
static Held* held_by(ID3D12Resource* texture) {
    IUnknown* held = nullptr;
    UINT size = sizeof(held);
    if (FAILED(texture->GetPrivateData(PIECE, &size, &held)) || size != sizeof(held) || !held) return nullptr;
    return static_cast<Held*>(held);
}

static D3D12_HEAP_FLAGS holds(int target) {
    return target ? D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES : D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES;
}

// The allocator and its pools of heaps of `block` bytes.
extern "C" HRESULT leonida_d3d12ma_create(ID3D12Device* device, IDXGIAdapter* adapter, UINT64 block, Heaps** heaps) {
    *heaps = nullptr;
    D3D12MA::ALLOCATOR_DESC desc = {};
    desc.pDevice = device;
    desc.pAdapter = adapter;
    // A heap is not zeroed at its making: a piece holds what the texture before it held anyway.
    desc.Flags = D3D12MA::ALLOCATOR_FLAG_DEFAULT_POOLS_NOT_ZEROED;
    Heaps* made = nullptr;
    try {
        made = new Heaps();
    } catch (...) {
        return E_OUTOFMEMORY;
    }
    made->allocator = nullptr;
    for (D3D12MA::Pool*& pool : made->pools) pool = nullptr;
    made->block = block;
    HRESULT hr = D3D12MA::CreateAllocator(&desc, &made->allocator);
    for (int i = 0; SUCCEEDED(hr) && i < 3; ++i) {
        D3D12MA::POOL_DESC pool = {};
        pool.HeapProperties.Type = D3D12_HEAP_TYPE_DEFAULT;
        pool.HeapFlags = holds(i == 1) | D3D12MA_RECOMMENDED_HEAP_FLAGS;
        pool.BlockSize = block;
        hr = made->allocator->CreatePool(&pool, &made->pools[i]);
    }
    if (FAILED(hr)) {
        for (D3D12MA::Pool* pool : made->pools)
            if (pool) pool->Release();
        if (made->allocator) made->allocator->Release();
        delete made;
        return hr;
    }
    *heaps = made;
    return S_OK;
}

// The most a texture takes at the default alignment for the small alignment to be asked for it.
// The host allows 4 KiB for a texture whose most detailed level is 64 KiB at most, and such a
// texture with all its levels takes under 128 KiB; the device says whether one asked is allowed.
static const UINT64 SMALL_MOST = 128 << 10;

// DirectX-Headers exposes the COM return buffer explicitly on Windows GNU.
static D3D12_RESOURCE_ALLOCATION_INFO allocation_info(ID3D12Device* device, const D3D12_RESOURCE_DESC* desc) {
#if defined(_MSC_VER) || !defined(_WIN32)
    return device->GetResourceAllocationInfo(0, 1, desc);
#else
    D3D12_RESOURCE_ALLOCATION_INFO info;
    return *device->GetResourceAllocationInfo(&info, 0, 1, desc);
#endif
}

// What `desc` takes placed on 4 KiB, where that is allowed and is less than `whole` (what it takes
// at the default alignment): `desc` then names that alignment, as the placed texture's description
// must. Not for a target (the host allows those only the default) nor a texture of several samples.
// A host that cannot place on 4 KiB answers with the default alignment, with a size made larger so
// that it can align the texture itself (vkd3d-proton, where the driver wants more), or with no
// size: each leaves `desc` as it was.
static bool on_4k(ID3D12Device* device, D3D12_RESOURCE_DESC* desc, D3D12_RESOURCE_ALLOCATION_INFO* whole) {
    if (whole->SizeInBytes > SMALL_MOST || desc->Alignment != 0 || desc->SampleDesc.Count != 1 ||
        desc->Layout != D3D12_TEXTURE_LAYOUT_UNKNOWN || desc->Dimension == D3D12_RESOURCE_DIMENSION_BUFFER ||
        (desc->Flags & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)))
        return false;
    desc->Alignment = D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT;
    const D3D12_RESOURCE_ALLOCATION_INFO on = allocation_info(device, desc);
    if (on.SizeInBytes != UINT64_MAX && on.Alignment == D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT &&
        on.SizeInBytes < whole->SizeInBytes) {
        *whole = on;
        return true;
    }
    desc->Alignment = 0;
    return false;
}

// A texture of `desc` in `state` made in `piece` (of pool `pool`, -1: a heap of its own), which it
// holds from then on; where it is not made, the piece goes back.
static HRESULT made_in(Heaps* heaps, ID3D12Device* device, D3D12MA::Allocation* piece, int pool,
                       const D3D12_RESOURCE_DESC* desc, D3D12_RESOURCE_STATES state, ID3D12Resource** texture) {
    *texture = nullptr;
    Held* held = nullptr;
    try {
        held = new Held(heaps, piece, pool);
    } catch (...) {
        piece->Release();
        return E_OUTOFMEMORY;
    }
    HRESULT hr = device->CreatePlacedResource(piece->GetHeap(), piece->GetOffset(), desc, state, nullptr, IID_PPV_ARGS(texture));
    if (SUCCEEDED(hr)) hr = (*texture)->SetPrivateDataInterface(PIECE, held);
    // The texture holds the piece now; where it does not, this gives the piece back.
    held->Release();
    if (FAILED(hr) && *texture) {
        (*texture)->Release();
        *texture = nullptr;
    }
    return hr;
}

// A texture of `desc` in `state`, placed in a piece of `info`'s size and alignment (what the device
// answered for `desc`) of a heap, of the pool of the textures on 4 KiB with `on_small`; `how` as
// `leonida_d3d12ma_texture`'s, without the 4.
static HRESULT place(Heaps* heaps, ID3D12Device* device, const D3D12_RESOURCE_DESC* desc,
                     const D3D12_RESOURCE_ALLOCATION_INFO* info, bool on_small, D3D12_RESOURCE_STATES state, BOOL grow,
                     ID3D12Resource** texture, UINT32* how) {
    *texture = nullptr;
    *how = 0;
    const int target = (desc->Flags & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)) != 0;
    D3D12MA::Allocation* piece = nullptr;
    HRESULT hr;
    if (info->SizeInBytes > heaps->block) {
        D3D12MA::ALLOCATION_DESC own = {};
        own.HeapType = D3D12_HEAP_TYPE_DEFAULT;
        own.ExtraHeapFlags = holds(target);
        own.Flags = D3D12MA::ALLOCATION_FLAG_COMMITTED;
        hr = heaps->allocator->AllocateMemory(&own, info, &piece);
        *how = 2;
    } else {
        D3D12MA::ALLOCATION_DESC in = {};
        in.CustomPool = heaps->pools[on_small ? 2 : target];
        in.Flags = grow ? D3D12MA::ALLOCATION_FLAG_NONE : D3D12MA::ALLOCATION_FLAG_NEVER_ALLOCATE;
        hr = heaps->allocator->AllocateMemory(&in, info, &piece);
        if (FAILED(hr) && !grow) {
            in.Flags = D3D12MA::ALLOCATION_FLAG_NONE;
            hr = heaps->allocator->AllocateMemory(&in, info, &piece);
            *how = 1;
        }
    }
    if (FAILED(hr)) return hr;
    return made_in(heaps, device, piece, *how == 2 ? -1 : (on_small ? 2 : target), desc, state, texture);
}

// A texture of `asked` in `state`, placed in a piece of a heap; `bytes` is the piece's size. With
// `grow` its pool may make a heap for it; without, it is placed in the heaps there are, and only
// where none has room is a heap made all the same (`how` 1: the texture is needed). A texture
// larger than a heap gets a heap of its own (`how` 2). `how` has 4 added for a texture placed on
// 4 KiB, and `saved` is what that took less than the default alignment would have. A texture the
// device said it places on 4 KiB and then does not is placed at the default alignment.
extern "C" HRESULT leonida_d3d12ma_texture(Heaps* heaps, ID3D12Device* device, const D3D12_RESOURCE_DESC* asked,
                                           D3D12_RESOURCE_STATES state, BOOL grow, ID3D12Resource** texture,
                                           UINT64* bytes, UINT32* how, UINT64* saved) {
    *texture = nullptr;
    *how = 0;
    *saved = 0;
    D3D12_RESOURCE_DESC desc = *asked;
    const D3D12_RESOURCE_ALLOCATION_INFO whole = allocation_info(device, &desc);
    if (whole.SizeInBytes == UINT64_MAX) return E_INVALIDARG;
    D3D12_RESOURCE_ALLOCATION_INFO info = whole;
    if (on_4k(device, &desc, &info)) {
        *bytes = info.SizeInBytes;
        if (SUCCEEDED(place(heaps, device, &desc, &info, true, state, grow, texture, how))) {
            *how += 4;
            *saved = whole.SizeInBytes - info.SizeInBytes;
            return S_OK;
        }
        desc.Alignment = 0;
    }
    *bytes = whole.SizeInBytes;
    return place(heaps, device, &desc, &whole, false, state, grow, texture, how);
}

// The bytes of the allocator's heaps of the card's own memory, and those of them in pieces taken (the
// allocator's own counts; no pass over its heaps).
extern "C" void leonida_d3d12ma_bytes(Heaps* heaps, UINT64* all, UINT64* taken) {
    D3D12MA::Budget own = {};
    heaps->allocator->GetBudget(&own, nullptr);
    *all = own.Stats.BlockBytes;
    *taken = own.Stats.AllocationBytes;
}

// The pools' heaps: their count and bytes (a pass over them, for a line said now and then). What
// `leonida_d3d12ma_bytes` counts beyond these bytes is in heaps of one texture.
extern "C" void leonida_d3d12ma_blocks(Heaps* heaps, UINT64* count, UINT64* bytes) {
    *count = 0;
    *bytes = 0;
    for (D3D12MA::Pool* pool : heaps->pools) {
        D3D12MA::Statistics s = {};
        pool->GetStatistics(&s);
        *count += s.BlockCount;
        *bytes += s.BlockBytes;
    }
}

// The pools' heaps, pool by pool ([0] no targets, [1] targets, [2] on 4 KiB): for each, its heaps,
// their bytes and the bytes of their pieces taken (the allocator's counts), then the free bytes of
// the heaps that hold at most `most` thousandths of their size, and how many such heaps there are
// (the account's). Four numbers a pool, twelve in all.
extern "C" void leonida_d3d12ma_pools(Heaps* heaps, UINT32 most, UINT64* out) {
    for (int i = 0; i < 3; ++i) {
        D3D12MA::Statistics s = {};
        heaps->pools[i]->GetStatistics(&s);
        out[i * 4 + 0] = s.BlockCount;
        out[i * 4 + 1] = s.BlockBytes;
        out[i * 4 + 2] = s.AllocationBytes;
        out[i * 4 + 3] = 0;
    }
    UINT64 thin[3] = {0, 0, 0};
    std::lock_guard<std::mutex> g(heaps->lock);
    for (const auto& [heap, t] : heaps->taken) {
        if (t.pool < 0 || t.pool > 2) continue;
        if (t.bytes * 1000 <= heaps->block * most) {
            out[t.pool * 4 + 3] += heaps->block - (std::min)(t.bytes, heaps->block);
            thin[t.pool] += 1;
        }
    }
    // The count of thin heaps goes in the high 16 bits of the free figure (a pool has far fewer).
    for (int i = 0; i < 3; ++i) out[i * 4 + 3] |= (std::min<UINT64>)(thin[i], 0xffff) << 48;
}

// The heaps of the pools of textures that are no targets ([0] and [2]) that hold at most `most`
// thousandths of their size, those that hold least first, at most `cap` of them into `sparse`;
// `count` is how many. `room` is the free bytes of the other heaps of those pools: what moving
// the textures out of the sparse ones can take. Where the list could not be made, none.
extern "C" void leonida_d3d12ma_sparse(Heaps* heaps, UINT32 most, UINT64* sparse, UINT64 cap, UINT64* count, UINT64* room) {
    *count = 0;
    *room = 0;
    try {
        std::vector<std::pair<UINT64, ID3D12Heap*>> found;
        UINT64 elsewhere = 0;
        {
            std::lock_guard<std::mutex> g(heaps->lock);
            for (const auto& [heap, t] : heaps->taken) {
                if (t.pool != 0 && t.pool != 2) continue;
                if (t.bytes * 1000 <= heaps->block * most) {
                    found.emplace_back(t.bytes, heap);
                } else {
                    elsewhere += heaps->block - (std::min)(t.bytes, heaps->block);
                }
            }
        }
        std::sort(found.begin(), found.end());
        for (const auto& [bytes, heap] : found) {
            if (*count == cap) break;
            sparse[(*count)++] = reinterpret_cast<UINT64>(heap);
        }
        *room = elsewhere;
    } catch (...) {
        *count = 0;
        *room = 0;
    }
}

// The heap `texture`'s piece lies in, as a number: 0 for a texture not placed in a pool's heap here.
extern "C" UINT64 leonida_d3d12ma_heap_of(ID3D12Resource* texture) {
    Held* held = held_by(texture);
    if (!held) return 0;
    const UINT64 heap = held->pool >= 0 ? reinterpret_cast<UINT64>(held->heap) : 0;
    held->Release();
    return heap;
}

// A texture like `old` (its description, alignment and pool), in the copy destination state, placed
// in the free space of a heap there is that holds more than `old`'s: no heap is made for it. `old`
// is left as it is; the caller copies it into the new texture and lets it go. `bytes` is the new
// piece's size. Fails (E_FAIL) where there is no such place, or `old` is not in a pool's heap
// (a target's pool is never asked: its textures are the title's to write).
extern "C" HRESULT leonida_d3d12ma_relocate(Heaps* heaps, ID3D12Device* device, ID3D12Resource* old,
                                            ID3D12Resource** texture, UINT64* bytes) {
    *texture = nullptr;
    *bytes = 0;
    Held* from = held_by(old);
    if (!from) return E_FAIL;
    const int pool = from->pool;
    ID3D12Heap* const old_heap = from->heap;
    const bool counted = from->counted;
    from->Release();
    if ((pool != 0 && pool != 2) || !counted) return E_FAIL;
#if defined(_MSC_VER) || !defined(_WIN32)
    const D3D12_RESOURCE_DESC desc = old->GetDesc();
#else
    D3D12_RESOURCE_DESC desc;
    old->GetDesc(&desc);
#endif
    const D3D12_RESOURCE_ALLOCATION_INFO info = allocation_info(device, &desc);
    if (info.SizeInBytes == UINT64_MAX || info.SizeInBytes == 0) return E_FAIL;
    D3D12MA::ALLOCATION_DESC in = {};
    in.CustomPool = heaps->pools[pool];
    in.Flags = D3D12MA::ALLOCATION_FLAG_NEVER_ALLOCATE | D3D12MA::ALLOCATION_FLAG_STRATEGY_MIN_MEMORY;
    D3D12MA::Allocation* piece = nullptr;
    HRESULT hr = heaps->allocator->AllocateMemory(&in, &info, &piece);
    if (FAILED(hr)) return hr;
    // Only into a heap that held more than the one it leaves (before this piece), or the move frees
    // nothing.
    bool denser = false;
    if (piece->GetHeap() != old_heap) {
        std::lock_guard<std::mutex> g(heaps->lock);
        auto there = heaps->taken.find(piece->GetHeap());
        auto here = heaps->taken.find(old_heap);
        denser = there != heaps->taken.end() && here != heaps->taken.end() && there->second.bytes > here->second.bytes;
    }
    if (!denser) {
        piece->Release();
        return E_FAIL;
    }
    *bytes = piece->GetSize();
    return made_in(heaps, device, piece, pool, &desc, D3D12_RESOURCE_STATE_COPY_DEST, texture);
}
