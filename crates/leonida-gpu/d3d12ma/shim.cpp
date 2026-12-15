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
// the texture, whoever held it last. With the account (`ACCOUNT`, asked only with
// `LEONIDA_TEX_COMPACT`) it is held through a `Held` of this file's, which keeps the bytes each heap
// of the pools has taken; without it the piece itself is the private data, and nothing of the account
// is made, locked or read (`Heaps::touches` stays 0): a heap goes back to the system only once it is empty, and the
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
#include <cstring>
#include <mutex>
#include <shared_mutex>
#include <tuple>
#include <unordered_map>
#include <utility>
#include <vector>

// {5C2E8E1B-93F4-4B0C-A6D1-3E7F0B2A9C44}
static const GUID PIECE = { 0x5c2e8e1b, 0x93f4, 0x4b0c, { 0xa6, 0xd1, 0x3e, 0x7f, 0x0b, 0x2a, 0x9c, 0x44 } };

namespace D3D12MA {
// D3D12MemAlloc.cpp: the TLSF worst-case search walks only the lists that can hold the allocation,
// and the searches it made shorter.
extern std::atomic<bool> g_LeonidaNarrowSearch;
extern std::atomic<UINT64> g_LeonidaNarrowed;
}

// `leonida_d3d12ma_create`'s flags (`texheap.rs`).
static const UINT32 INFO_CACHE = 1;
static const UINT32 NARROW_SEARCH = 2;
// The account of the bytes each heap holds (`Held`), for the compaction (`LEONIDA_TEX_COMPACT`).
static const UINT32 ACCOUNT = 4;
// The compaction between heaps at most half full (`LEONIDA_TEX_COMPACT_HALF`, with `ACCOUNT` only):
// `leonida_d3d12ma_sparse` counts as room the free space of every heap fuller than the sparse ones
// (`sparse_half`), and `relocate` takes a heap ranked after the one the texture leaves (`ranks_after`).
static const UINT32 HALF = 8;

// Why `relocate` refused a move (`Heaps::refused`, `leonida_d3d12ma_compaction_counts`).
enum Refusal {
    // The texture is not in a counted piece of a pool of textures that are no targets, or the device
    // gave no size for it.
    NOT_OURS = 0,
    // No place for it in the heaps there are of its pool (none is made).
    NO_PLACE = 1,
    // The allocator's place was in the heap it leaves, or in one no fuller.
    NOT_FULLER = 2,
    // The texture could not be made in its new place.
    NOT_MADE = 3,
    REFUSALS = 4,
};

// A resource description as a key of the answers kept (`allocation_info`): each of its fields in
// words of its own, so two descriptions are one key only when every field is the same.
struct InfoKey {
    UINT64 w[6];
    bool operator==(const InfoKey& o) const { return std::memcmp(w, o.w, sizeof w) == 0; }
};

struct InfoKeyHash {
    size_t operator()(const InfoKey& k) const {
        // FNV-1a over the words, with a shift to spread the high bits.
        UINT64 h = 0xcbf29ce484222325ull;
        for (UINT64 x : k.w) {
            h = (h ^ x) * 0x100000001b3ull;
            h ^= h >> 29;
        }
        return static_cast<size_t>(h);
    }
};

static InfoKey info_key(const D3D12_RESOURCE_DESC* d) {
    InfoKey k = {};
    k.w[0] = static_cast<UINT64>(static_cast<UINT32>(d->Dimension)) | static_cast<UINT64>(static_cast<UINT32>(d->Layout)) << 32;
    k.w[1] = d->Alignment;
    k.w[2] = d->Width;
    k.w[3] = static_cast<UINT64>(d->Height) | static_cast<UINT64>(d->DepthOrArraySize) << 32 | static_cast<UINT64>(d->MipLevels) << 48;
    k.w[4] = static_cast<UINT64>(static_cast<UINT32>(d->Format)) | static_cast<UINT64>(static_cast<UINT32>(d->Flags)) << 32;
    k.w[5] = static_cast<UINT64>(d->SampleDesc.Count) | static_cast<UINT64>(d->SampleDesc.Quality) << 32;
    return k;
}

// The most answers kept; past it they are all let go and kept again from there.
static const size_t INFO_KEPT = 16384;

// With INFO_CACHE (`on`): the device's answers to `GetResourceAllocationInfo`, by description.
struct InfoCache {
    bool on = false;
    std::shared_mutex lock;
    std::unordered_map<InfoKey, D3D12_RESOURCE_ALLOCATION_INFO, InfoKeyHash> infos;
    std::atomic<UINT64> hits{0};
    std::atomic<UINT64> asked{0};
};

// What a heap of the pools holds: the bytes of its pieces taken, and its pool.
struct Taken {
    UINT64 bytes;
    int pool;
};

struct Heaps {
    InfoCache info;
    D3D12MA::Allocator* allocator;
    // [0] textures that are no targets, [1] targets, [2] textures placed on 4 KiB (no targets).
    D3D12MA::Pool* pools[3];
    UINT64 block;
    // With `ACCOUNT`: the pools' heaps that hold a piece, by heap (`Held`). Without it, never
    // touched.
    bool account = false;
    std::mutex lock;
    std::unordered_map<ID3D12Heap*, Taken> taken;
    // Every use of the account (a piece counted or let go, a listing, a heap asked): 0 without it
    // (the layer's tests read it).
    std::atomic<UINT64> touches{0};
    // With `HALF` (and the account): the compaction between heaps at most half full.
    bool half = false;
    // With the account: the heaps of the pools the compaction moves in ([0] and [2]) whose last
    // counted piece was let go, and `relocate`'s refusals by reason (`Refusal`). Counts only: no
    // decision reads them.
    std::atomic<UINT64> emptied{0};
    std::atomic<UINT64> refused[REFUSALS] = {};
};

// Adds a piece of `bytes` in `heap` (of pool `pool`) to the account: whether it is counted. Nothing
// without the account, for a heap of its own (`pool` -1), or where the map could not take it.
static bool account_add(Heaps* heaps, ID3D12Heap* heap, UINT64 bytes, int pool) noexcept {
    if (!heaps->account || pool < 0 || !heap) return false;
    heaps->touches.fetch_add(1, std::memory_order_relaxed);
    try {
        std::lock_guard<std::mutex> g(heaps->lock);
        Taken& t = heaps->taken[heap];
        t.bytes += bytes;
        t.pool = pool;
        return true;
    } catch (...) {
        return false;
    }
}

// Takes a counted piece of `bytes` out of `heap`'s count. Where the lock cannot be taken (a system
// error), the bytes stay counted: the heap is held fuller than it is, so it is never listed as
// sparse for them.
static void account_sub(Heaps* heaps, ID3D12Heap* heap, UINT64 bytes) noexcept {
    if (!heaps->account) return;
    heaps->touches.fetch_add(1, std::memory_order_relaxed);
    try {
        std::lock_guard<std::mutex> g(heaps->lock);
        auto it = heaps->taken.find(heap);
        if (it != heaps->taken.end()) {
            it->second.bytes -= (std::min)(it->second.bytes, bytes);
            // Erased while the heap is still the allocator's: its address is not another's yet.
            if (it->second.bytes == 0) {
                const bool moved_in = it->second.pool == 0 || it->second.pool == 2;
                if (moved_in) heaps->emptied.fetch_add(1, std::memory_order_relaxed);
                heaps->taken.erase(it);
            }
        }
    } catch (...) {
    }
}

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
        counted = account_add(heaps, heap, bytes, pool);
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
    ULONG STDMETHODCALLTYPE AddRef() noexcept override { return ++refs; }
    // Called by the host from C: nothing is thrown out of it (`account_sub`).
    ULONG STDMETHODCALLTYPE Release() noexcept override {
        const ULONG left = --refs;
        if (left == 0) {
            if (counted) account_sub(heaps, heap, bytes);
            allocation->Release();
            delete this;
        }
        return left;
    }
};

// The piece `texture` holds, with a reference; none for a texture not placed here. Only with the
// account: without it the private data is the allocation itself, no `Held`.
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
extern "C" HRESULT leonida_d3d12ma_create(ID3D12Device* device, IDXGIAdapter* adapter, UINT64 block, UINT32 flags,
                                          Heaps** heaps) {
    *heaps = nullptr;
    D3D12MA::ALLOCATOR_DESC desc = {};
    desc.pDevice = device;
    desc.pAdapter = adapter;
    // A heap is not zeroed at its making: a piece holds what the texture before it held anyway.
    desc.Flags = D3D12MA::ALLOCATOR_FLAG_DEFAULT_POOLS_NOT_ZEROED;
    D3D12MA::Allocator* allocator = nullptr;
    D3D12MA::Pool* pools[3] = {};
    HRESULT hr = D3D12MA::CreateAllocator(&desc, &allocator);
    for (int i = 0; SUCCEEDED(hr) && i < 3; ++i) {
        D3D12MA::POOL_DESC pool = {};
        pool.HeapProperties.Type = D3D12_HEAP_TYPE_DEFAULT;
        pool.HeapFlags = holds(i == 1) | D3D12MA_RECOMMENDED_HEAP_FLAGS;
        pool.BlockSize = block;
        hr = allocator->CreatePool(&pool, &pools[i]);
    }
    if (FAILED(hr)) {
        for (D3D12MA::Pool* pool : pools)
            if (pool) pool->Release();
        if (allocator) allocator->Release();
        return hr;
    }
    D3D12MA::g_LeonidaNarrowSearch.store((flags & NARROW_SEARCH) != 0, std::memory_order_relaxed);
    Heaps* made = nullptr;
    try {
        made = new Heaps();
    } catch (...) {
        for (D3D12MA::Pool* pool : pools) pool->Release();
        allocator->Release();
        return E_OUTOFMEMORY;
    }
    made->info.on = (flags & INFO_CACHE) != 0;
    made->account = (flags & ACCOUNT) != 0;
    made->half = made->account && (flags & HALF) != 0;
    made->allocator = allocator;
    for (int i = 0; i < 3; ++i) made->pools[i] = pools[i];
    made->block = block;
    *heaps = made;
    return S_OK;
}

// The most a texture takes at the default alignment for the small alignment to be asked for it.
// The host allows 4 KiB for a texture whose most detailed level is 64 KiB at most, and such a
// texture with all its levels takes under 128 KiB; the device says whether one asked is allowed.
static const UINT64 SMALL_MOST = 128 << 10;

// DirectX-Headers exposes the COM return buffer explicitly on Windows GNU.
static D3D12_RESOURCE_ALLOCATION_INFO ask_device(ID3D12Device* device, const D3D12_RESOURCE_DESC* desc) {
#if defined(_MSC_VER) || !defined(_WIN32)
    return device->GetResourceAllocationInfo(0, 1, desc);
#else
    D3D12_RESOURCE_ALLOCATION_INFO info;
    return *device->GetResourceAllocationInfo(&info, 0, 1, desc);
#endif
}

// What `desc` takes, as the device answers. With the cache, the device's first answer for a
// description is kept and given again (the answer depends on the description and the device
// alone); an answer of no size (refused) is not kept. Idea from skuza-oss/vodka v0.6.1 (a3afc7a).
// `ask` is the device (the layer's tests give answers of their own: `leonida_d3d12ma_test_cache_get`).
template <class Ask>
static D3D12_RESOURCE_ALLOCATION_INFO cached_info(InfoCache& cache, const D3D12_RESOURCE_DESC* desc, Ask ask) {
    if (!cache.on) return ask(desc);
    const InfoKey key = info_key(desc);
    {
        std::shared_lock<std::shared_mutex> read(cache.lock);
        const auto found = cache.infos.find(key);
        if (found != cache.infos.end()) {
            cache.hits.fetch_add(1, std::memory_order_relaxed);
            return found->second;
        }
    }
    cache.asked.fetch_add(1, std::memory_order_relaxed);
    const D3D12_RESOURCE_ALLOCATION_INFO info = ask(desc);
    if (info.SizeInBytes == UINT64_MAX) return info;
    try {
        std::unique_lock<std::shared_mutex> write(cache.lock);
        if (cache.infos.size() >= INFO_KEPT) cache.infos.clear();
        cache.infos.emplace(key, info);
    } catch (...) {
        // Not kept (no memory): asked again the next time.
    }
    return info;
}

static D3D12_RESOURCE_ALLOCATION_INFO allocation_info(Heaps* heaps, ID3D12Device* device, const D3D12_RESOURCE_DESC* desc) {
    return cached_info(heaps->info, desc, [device](const D3D12_RESOURCE_DESC* d) { return ask_device(device, d); });
}

// Whether two descriptions are one key of the cache (for the layer's tests).
extern "C" int leonida_d3d12ma_info_key_equal(const D3D12_RESOURCE_DESC* a, const D3D12_RESOURCE_DESC* b) {
    return info_key(a) == info_key(b) ? 1 : 0;
}

// The cache's answers given, and the device's asked through it (0, 0 without the cache).
extern "C" void leonida_d3d12ma_info_counts(Heaps* heaps, UINT64* hits, UINT64* asked) {
    *hits = heaps->info.hits.load(std::memory_order_relaxed);
    *asked = heaps->info.asked.load(std::memory_order_relaxed);
}

// For the layer's tests (`texheap.rs`), with no device: a cache of its own, switched on; an answer
// through it (`size`, `alignment`: what the device would answer; `UINT64_MAX`, refused), and
// whether it asked for it; the answers it keeps; and how many it keeps at most.
extern "C" InfoCache* leonida_d3d12ma_test_cache_new() {
    InfoCache* cache = new InfoCache();
    cache->on = true;
    return cache;
}

extern "C" void leonida_d3d12ma_test_cache_free(InfoCache* cache) { delete cache; }

extern "C" int leonida_d3d12ma_test_cache_get(InfoCache* cache, const D3D12_RESOURCE_DESC* desc, UINT64 size,
                                              UINT64 alignment, D3D12_RESOURCE_ALLOCATION_INFO* out) {
    int asked = 0;
    *out = cached_info(*cache, desc, [&](const D3D12_RESOURCE_DESC*) {
        asked = 1;
        D3D12_RESOURCE_ALLOCATION_INFO info = {};
        info.SizeInBytes = size;
        info.Alignment = alignment;
        return info;
    });
    return asked;
}

extern "C" UINT64 leonida_d3d12ma_test_cache_len(InfoCache* cache) {
    std::shared_lock<std::shared_mutex> read(cache->lock);
    return cache->infos.size();
}

extern "C" UINT64 leonida_d3d12ma_info_kept() { return INFO_KEPT; }

// For the layer's tests (`texheap.rs`), with no device: a seeded sequence of allocations (sizes of
// 16 B to 8 MiB, alignments of 1 B to 64 KiB) and frees in a virtual block of 64 MiB, which D3D12MA
// cuts with the TLSF algorithm of the placed textures' heaps, with `strategy` (its allocation
// flags) and the narrowed search on or off. Writes each allocation's offset (`UINT64_MAX`:
// refused) to `out`, up to `cap`; the allocations made; the searches the narrowing made shorter.
extern "C" UINT32 leonida_d3d12ma_test_replay(int narrow, UINT64 seed, UINT32 strategy, UINT32 steps, UINT64* out,
                                              UINT32 cap, UINT64* narrowed) {
    const bool was = D3D12MA::g_LeonidaNarrowSearch.exchange(narrow != 0);
    const UINT64 narrowed_before = D3D12MA::g_LeonidaNarrowed.load();
    D3D12MA::VIRTUAL_BLOCK_DESC block_desc = {};
    block_desc.Size = 64ull << 20;
    D3D12MA::VirtualBlock* block = nullptr;
    UINT32 n = 0;
    if (SUCCEEDED(D3D12MA::CreateVirtualBlock(&block_desc, &block))) {
        UINT64 x = seed | 1;
        auto next = [&x]() {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            return x;
        };
        static const UINT64 ALIGNMENTS[] = {0, 16, 256, 4096, 65536};
        std::vector<D3D12MA::VirtualAllocation> live;
        for (UINT32 step = 0; step < steps; ++step) {
            if (live.empty() || next() % 100 < 60) {
                const UINT32 shift = 4 + static_cast<UINT32>(next() % 19);
                D3D12MA::VIRTUAL_ALLOCATION_DESC a = {};
                a.Flags = static_cast<D3D12MA::VIRTUAL_ALLOCATION_FLAGS>(strategy);
                a.Size = (1ull << shift) + next() % (1ull << shift);
                a.Alignment = ALIGNMENTS[next() % 5];
                D3D12MA::VirtualAllocation alloc = {};
                UINT64 offset = UINT64_MAX;
                if (SUCCEEDED(block->Allocate(&a, &alloc, &offset))) live.push_back(alloc);
                else offset = UINT64_MAX;
                if (n < cap) out[n] = offset;
                ++n;
            } else {
                const size_t i = static_cast<size_t>(next() % live.size());
                block->FreeAllocation(live[i]);
                live[i] = live.back();
                live.pop_back();
            }
        }
        block->Clear();
        block->Release();
    }
    *narrowed = D3D12MA::g_LeonidaNarrowed.load() - narrowed_before;
    D3D12MA::g_LeonidaNarrowSearch.store(was);
    return n;
}

// What `desc` takes placed on 4 KiB, where that is allowed and is less than `whole` (what it takes
// at the default alignment): `desc` then names that alignment, as the placed texture's description
// must. Not for a target (the host allows those only the default) nor a texture of several samples.
// A host that cannot place on 4 KiB answers with the default alignment, with a size made larger so
// that it can align the texture itself (vkd3d-proton, where the driver wants more), or with no
// size: each leaves `desc` as it was.
static bool on_4k(Heaps* heaps, ID3D12Device* device, D3D12_RESOURCE_DESC* desc, D3D12_RESOURCE_ALLOCATION_INFO* whole) {
    if (whole->SizeInBytes > SMALL_MOST || desc->Alignment != 0 || desc->SampleDesc.Count != 1 ||
        desc->Layout != D3D12_TEXTURE_LAYOUT_UNKNOWN || desc->Dimension == D3D12_RESOURCE_DIMENSION_BUFFER ||
        (desc->Flags & (D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET | D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL)))
        return false;
    desc->Alignment = D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT;
    const D3D12_RESOURCE_ALLOCATION_INFO on = allocation_info(heaps, device, desc);
    if (on.SizeInBytes != UINT64_MAX && on.Alignment == D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT &&
        on.SizeInBytes < whole->SizeInBytes) {
        *whole = on;
        return true;
    }
    desc->Alignment = 0;
    return false;
}

// A texture of `desc` in `state` made in `piece` (of pool `pool`, -1: a heap of its own), which it
// holds from then on; where it is not made, the piece goes back. Without the account the texture
// holds the piece itself, as before the compaction.
static HRESULT made_in(Heaps* heaps, ID3D12Device* device, D3D12MA::Allocation* piece, int pool,
                       const D3D12_RESOURCE_DESC* desc, D3D12_RESOURCE_STATES state, ID3D12Resource** texture) {
    *texture = nullptr;
    if (!heaps->account) {
        HRESULT hr = device->CreatePlacedResource(piece->GetHeap(), piece->GetOffset(), desc, state, nullptr, IID_PPV_ARGS(texture));
        if (SUCCEEDED(hr)) hr = (*texture)->SetPrivateDataInterface(PIECE, piece);
        // The texture holds the piece now; where it does not, this gives the piece back.
        piece->Release();
        if (FAILED(hr) && *texture) {
            (*texture)->Release();
            *texture = nullptr;
        }
        return hr;
    }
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
    const D3D12_RESOURCE_ALLOCATION_INFO whole = allocation_info(heaps, device, &desc);
    if (whole.SizeInBytes == UINT64_MAX) return E_INVALIDARG;
    D3D12_RESOURCE_ALLOCATION_INFO info = whole;
    if (on_4k(heaps, device, &desc, &info)) {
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

// The heaps of the pools in `mask` (bit i for pool i: [0] no targets, [1] targets, [2] on 4 KiB): their
// count, their bytes and the bytes of their pieces taken (the pools' own statistics; a pass over their
// heaps, for a line said now and then or the guarded compaction's guard). What `leonida_d3d12ma_bytes`
// counts beyond the bytes of all three is in heaps of one texture.
extern "C" void leonida_d3d12ma_blocks(Heaps* heaps, UINT32 mask, UINT64* count, UINT64* bytes, UINT64* taken) {
    *count = 0;
    *bytes = 0;
    *taken = 0;
    for (int i = 0; i < 3; ++i) {
        if ((mask & (1u << i)) == 0) continue;
        D3D12MA::Statistics s = {};
        heaps->pools[i]->GetStatistics(&s);
        *count += s.BlockCount;
        *bytes += s.BlockBytes;
        *taken += s.AllocationBytes;
    }
}

// The pools' heaps, pool by pool ([0] no targets, [1] targets, [2] on 4 KiB): for each, its heaps,
// their bytes and the bytes of their pieces taken (the allocator's counts), then the free bytes of
// the heaps that hold at most `most` thousandths of their size, and how many such heaps there are
// (the account's). Four numbers a pool, twelve in all. Without the account, or where it cannot be
// read (its lock refused), no heap is said to be thin.
extern "C" void leonida_d3d12ma_pools(Heaps* heaps, UINT32 most, UINT64* out) noexcept {
    for (int i = 0; i < 3; ++i) {
        D3D12MA::Statistics s = {};
        heaps->pools[i]->GetStatistics(&s);
        out[i * 4 + 0] = s.BlockCount;
        out[i * 4 + 1] = s.BlockBytes;
        out[i * 4 + 2] = s.AllocationBytes;
        out[i * 4 + 3] = 0;
    }
    UINT64 thin[3] = {0, 0, 0};
    if (!heaps->account) return;
    heaps->touches.fetch_add(1, std::memory_order_relaxed);
    try {
        std::lock_guard<std::mutex> g(heaps->lock);
        for (const auto& [heap, t] : heaps->taken) {
            if (t.pool < 0 || t.pool > 2) continue;
            if (t.bytes * 1000 <= heaps->block * most) {
                out[t.pool * 4 + 3] += heaps->block - (std::min)(t.bytes, heaps->block);
                thin[t.pool] += 1;
            }
        }
    } catch (...) {
        for (int i = 0; i < 3; ++i) {
            out[i * 4 + 3] = 0;
            thin[i] = 0;
        }
    }
    // The count of thin heaps goes in the high 16 bits of the free figure (a pool has far fewer).
    for (int i = 0; i < 3; ++i) out[i * 4 + 3] |= (std::min<UINT64>)(thin[i], 0xffff) << 48;
}

// The heaps of the pools of textures that are no targets ([0] and [2]) that hold at most `most`
// thousandths of their size, those that hold least first, at most `cap` of them into `sparse`;
// `count` is how many. `room` is the free bytes of the other heaps of the pools listed: what moving
// the textures out of the sparse ones can take. A texture moves only within its own pool
// (`relocate`), so a sparse heap is listed only where the other heaps of its own pool have free
// space: the free space of the other pool is no room for it, and a pass over it would only be
// refused. Without the account, or where the list could not be made, none.
// Changed by the same-pool rule: a pool whose heaps are all sparse (no fuller heap to move into) is
// no longer listed, so where that is every pool the listing is empty and `crate::mips` reads it as
// "nothing sparse" (`Listing::NoSparse`) where it read "sparse heaps, no room" (`Listing::NoRoom`)
// before: the budget line's count of passes not made for no room no longer counts those.
// The same-pool rule is adapted from skuza-oss/vodka v0.7.2, GPL-3.0-or-later.
// With `HALF` the listing is `sparse_half`'s.
static void sparse_half(Heaps* heaps, UINT32 most, UINT64* sparse, UINT64 cap, UINT64* count, UINT64* room);

extern "C" void leonida_d3d12ma_sparse(Heaps* heaps, UINT32 most, UINT64* sparse, UINT64 cap, UINT64* count,
                                       UINT64* room) noexcept {
    *count = 0;
    *room = 0;
    if (!heaps->account) return;
    heaps->touches.fetch_add(1, std::memory_order_relaxed);
    if (heaps->half) {
        try {
            sparse_half(heaps, most, sparse, cap, count, room);
        } catch (...) {
            *count = 0;
            *room = 0;
        }
        return;
    }
    try {
        // (bytes held, pool, heap).
        std::vector<std::tuple<UINT64, int, ID3D12Heap*>> found;
        UINT64 elsewhere[3] = {0, 0, 0};
        {
            std::lock_guard<std::mutex> g(heaps->lock);
            for (const auto& [heap, t] : heaps->taken) {
                if (t.pool != 0 && t.pool != 2) continue;
                if (t.bytes * 1000 <= heaps->block * most) {
                    found.emplace_back(t.bytes, t.pool, heap);
                } else {
                    elsewhere[t.pool] += heaps->block - (std::min)(t.bytes, heaps->block);
                }
            }
        }
        std::sort(found.begin(), found.end());
        bool listed[3] = {false, false, false};
        for (const auto& [bytes, pool, heap] : found) {
            if (*count == cap) break;
            if (elsewhere[pool] == 0) continue;
            sparse[(*count)++] = reinterpret_cast<UINT64>(heap);
            listed[pool] = true;
        }
        for (int pool = 0; pool < 3; ++pool) {
            if (listed[pool]) *room += elsewhere[pool];
        }
    } catch (...) {
        *count = 0;
        *room = 0;
    }
}

// How full a heap is, for the compaction between heaps at most half full: its bytes taken, then its
// address for heaps that hold as much, so that every two heaps are in one order. `relocate` with
// `HALF` moves a texture only into a heap after the one it leaves in that order, so a move never
// goes back: moving x bytes from a heap of s to one of t >= s adds 2x(t - s) + 2x^2 > 0 to the sum
// of the squares of the heaps' bytes.
static bool ranks_after(UINT64 bytes, ID3D12Heap* heap, UINT64 other_bytes, ID3D12Heap* other) {
    const UINT64 a = reinterpret_cast<UINT64>(heap);
    const UINT64 b = reinterpret_cast<UINT64>(other);
    return bytes > other_bytes || (bytes == other_bytes && a > b);
}

// Whether `relocate` moves a texture out of `here` (holding `here_bytes`) into `there` (holding
// `there_bytes`), another heap of its pool: a heap that holds more, or with `half` one after it in
// `ranks_after`'s order.
static bool moves_into(bool half, UINT64 there_bytes, ID3D12Heap* there, UINT64 here_bytes, ID3D12Heap* here) {
    return half ? ranks_after(there_bytes, there, here_bytes, here) : there_bytes > here_bytes;
}

// `leonida_d3d12ma_sparse` with `HALF`: the free space of every heap fuller than a sparse one is room
// for it, the heaps at most half full included (without `HALF`, only that of the heaps more than
// half full: a pool whose heaps are all at most half full is never listed, and nothing of it moves).
// Pool by pool, its heaps in the order of `ranks_after`, the emptiest first: the sparse heaps (at
// most `most` thousandths of their size) are taken as sources from the emptiest while what they
// hold, together, fits in the free space of the heaps after the last of them (the room), with at
// least one heap left to move into. So a pool of three heaps at 40 % lists the emptiest (its 40 %
// fits in the others' 120 %) and not the second (80 % in 60 %); a pool at 90/40/10 lists the 10 %
// one, with the free space of both others as its room. The sources of all pools are listed the
// emptiest first, at most `cap`; the room is that of the pools a heap is listed of. Throws only
// `std::bad_alloc` (its caller's catch).
static void sparse_half(Heaps* heaps, UINT32 most, UINT64* sparse, UINT64 cap, UINT64* count, UINT64* room) {
    // (bytes held, heap) by pool: [0] no targets, [2] on 4 KiB.
    std::vector<std::pair<UINT64, ID3D12Heap*>> by_pool[3];
    {
        std::lock_guard<std::mutex> g(heaps->lock);
        for (const auto& [heap, t] : heaps->taken) {
            if (t.pool != 0 && t.pool != 2) continue;
            by_pool[t.pool].emplace_back((std::min)(t.bytes, heaps->block), heap);
        }
    }
    // (bytes held, pool, heap) of the sources, and each pool's room.
    std::vector<std::tuple<UINT64, int, ID3D12Heap*>> found;
    UINT64 pool_room[3] = {0, 0, 0};
    for (int pool : {0, 2}) {
        auto& h = by_pool[pool];
        std::sort(h.begin(), h.end(),
                  [](const auto& x, const auto& y) { return ranks_after(y.first, y.second, x.first, x.second); });
        const size_t n = h.size();
        // after[i]: the free space of the heaps from i on.
        std::vector<UINT64> after(n + 1, 0);
        for (size_t i = n; i-- > 0;) after[i] = after[i + 1] + (heaps->block - h[i].first);
        UINT64 held = 0;
        size_t k = 0;
        while (k + 1 < n && h[k].first * 1000 <= heaps->block * most && held + h[k].first <= after[k + 1]) {
            held += h[k].first;
            ++k;
        }
        for (size_t i = 0; i < k; ++i) found.emplace_back(h[i].first, pool, h[i].second);
        pool_room[pool] = k > 0 ? after[k] : 0;
    }
    std::sort(found.begin(), found.end(), [](const auto& x, const auto& y) {
        return ranks_after(std::get<0>(y), std::get<2>(y), std::get<0>(x), std::get<2>(x));
    });
    bool listed[3] = {false, false, false};
    for (const auto& [bytes, pool, heap] : found) {
        if (*count == cap) break;
        sparse[(*count)++] = reinterpret_cast<UINT64>(heap);
        listed[pool] = true;
    }
    for (int pool = 0; pool < 3; ++pool) {
        if (listed[pool]) *room += pool_room[pool];
    }
}

// The heap `texture`'s piece lies in, as a number: 0 for a texture not placed in a pool's heap here,
// and for every texture without the account (`texture` is then not looked at).
extern "C" UINT64 leonida_d3d12ma_heap_of(Heaps* heaps, ID3D12Resource* texture) noexcept {
    if (!heaps->account) return 0;
    heaps->touches.fetch_add(1, std::memory_order_relaxed);
    Held* held = held_by(texture);
    if (!held) return 0;
    const UINT64 heap = held->pool >= 0 ? reinterpret_cast<UINT64>(held->heap) : 0;
    held->Release();
    return heap;
}

// A texture like `old` (its description, alignment and pool), in the copy destination state, placed
// in the free space of a heap there is that holds more than `old`'s: no heap is made for it. `old`
// is left as it is; the caller copies it into the new texture and lets it go. `bytes` is the new
// piece's size. Fails (E_FAIL) without the account (nothing looked at), where there is no such place,
// or `old` is not in a pool's heap (a target's pool is never asked: its textures are the title's to
// write).
static HRESULT relocate(Heaps* heaps, ID3D12Device* device, ID3D12Resource* old, ID3D12Resource** texture,
                        UINT64* bytes) {
    if (!heaps->account) return E_FAIL;
    heaps->touches.fetch_add(1, std::memory_order_relaxed);
    auto refuse = [heaps](Refusal why, HRESULT hr) {
        heaps->refused[why].fetch_add(1, std::memory_order_relaxed);
        return hr;
    };
    Held* from = held_by(old);
    if (!from) return refuse(NOT_OURS, E_FAIL);
    const int pool = from->pool;
    ID3D12Heap* const old_heap = from->heap;
    const bool counted = from->counted;
    from->Release();
    if ((pool != 0 && pool != 2) || !counted) return refuse(NOT_OURS, E_FAIL);
#if defined(_MSC_VER) || !defined(_WIN32)
    const D3D12_RESOURCE_DESC desc = old->GetDesc();
#else
    D3D12_RESOURCE_DESC desc;
    old->GetDesc(&desc);
#endif
    const D3D12_RESOURCE_ALLOCATION_INFO info = allocation_info(heaps, device, &desc);
    if (info.SizeInBytes == UINT64_MAX || info.SizeInBytes == 0) return refuse(NOT_OURS, E_FAIL);
    D3D12MA::ALLOCATION_DESC in = {};
    in.CustomPool = heaps->pools[pool];
    in.Flags = D3D12MA::ALLOCATION_FLAG_NEVER_ALLOCATE | D3D12MA::ALLOCATION_FLAG_STRATEGY_MIN_MEMORY;
    D3D12MA::Allocation* piece = nullptr;
    HRESULT hr = heaps->allocator->AllocateMemory(&in, &info, &piece);
    if (FAILED(hr)) return refuse(NO_PLACE, hr);
    // Only into a heap that held more than the one it leaves (before this piece), or the move frees
    // nothing; with `HALF`, one after it in `ranks_after`'s order (as full, a higher address); where
    // the account cannot be read, no move.
    bool denser = false;
    if (piece->GetHeap() != old_heap) {
        try {
            std::lock_guard<std::mutex> g(heaps->lock);
            auto there = heaps->taken.find(piece->GetHeap());
            auto here = heaps->taken.find(old_heap);
            denser = there != heaps->taken.end() && here != heaps->taken.end() &&
                     moves_into(heaps->half, there->second.bytes, there->first, here->second.bytes, here->first);
        } catch (...) {
            denser = false;
        }
    }
    if (!denser) {
        piece->Release();
        return refuse(NOT_FULLER, E_FAIL);
    }
    *bytes = piece->GetSize();
    hr = made_in(heaps, device, piece, pool, &desc, D3D12_RESOURCE_STATE_COPY_DEST, texture);
    if (FAILED(hr)) return refuse(NOT_MADE, hr);
    return hr;
}

// Whether `there` (holding `there_bytes`) is a heap `relocate` moves a texture of `here` (holding
// `here_bytes`) into, with `half` or without, as the account says (for the layer's tests).
extern "C" int leonida_d3d12ma_test_moves_into(int half, UINT64 there_bytes, UINT64 there, UINT64 here_bytes,
                                               UINT64 here) {
    if (there == here) return 0;
    return moves_into(half != 0, there_bytes, reinterpret_cast<ID3D12Heap*>(there), here_bytes,
                      reinterpret_cast<ID3D12Heap*>(here))
               ? 1
               : 0;
}

// `relocate` for the layer, from C: what it might throw (the allocation info cache's lock) ends
// here as E_FAIL, with nothing made.
extern "C" HRESULT leonida_d3d12ma_relocate(Heaps* heaps, ID3D12Device* device, ID3D12Resource* old,
                                            ID3D12Resource** texture, UINT64* bytes) noexcept {
    *texture = nullptr;
    *bytes = 0;
    try {
        return relocate(heaps, device, old, texture, bytes);
    } catch (...) {
        if (*texture) {
            (*texture)->Release();
            *texture = nullptr;
        }
        *bytes = 0;
        return E_FAIL;
    }
}

// The account's uses so far (`Heaps::touches`): 0 for allocators made without `ACCOUNT`.
extern "C" UINT64 leonida_d3d12ma_account_touches(Heaps* heaps) noexcept {
    return heaps->touches.load(std::memory_order_relaxed);
}

// The compaction's counts since the start, five numbers: the heaps of the pools it moves in ([0] and
// [2]) whose last counted piece was let go, then `relocate`'s refusals by reason (`Refusal`: not a
// counted piece of those pools, no place in its pool's heaps, a place only in its own heap or one no
// fuller, the texture not made). All 0 without the account. Not a use of the account.
extern "C" void leonida_d3d12ma_compaction_counts(Heaps* heaps, UINT64* out) noexcept {
    out[0] = heaps->emptied.load(std::memory_order_relaxed);
    for (int i = 0; i < REFUSALS; ++i) out[1 + i] = heaps->refused[i].load(std::memory_order_relaxed);
}

// For the layer's tests (`texheap.rs`), with no device: a `Heaps` with no allocator nor pools, the
// account on or off, for the account's own calls (`leonida_d3d12ma_sparse`, `_heap_of`, `_relocate`
// and the two below, which count and let go a piece of `bytes` in the heap numbered `heap`).
extern "C" Heaps* leonida_d3d12ma_test_heaps_new(int account, UINT64 block) {
    Heaps* heaps = new Heaps();
    heaps->allocator = nullptr;
    for (D3D12MA::Pool*& pool : heaps->pools) pool = nullptr;
    heaps->block = block;
    heaps->account = account != 0;
    return heaps;
}

extern "C" void leonida_d3d12ma_test_heaps_free(Heaps* heaps) { delete heaps; }

// With the account on: the compaction between heaps at most half full on or off (`HALF`).
extern "C" void leonida_d3d12ma_test_heaps_half(Heaps* heaps, int half) { heaps->half = heaps->account && half != 0; }

extern "C" int leonida_d3d12ma_test_account_add(Heaps* heaps, UINT64 heap, UINT64 bytes, int pool) {
    return account_add(heaps, reinterpret_cast<ID3D12Heap*>(heap), bytes, pool) ? 1 : 0;
}

extern "C" void leonida_d3d12ma_test_account_sub(Heaps* heaps, UINT64 heap, UINT64 bytes) {
    account_sub(heaps, reinterpret_cast<ID3D12Heap*>(heap), bytes);
}
