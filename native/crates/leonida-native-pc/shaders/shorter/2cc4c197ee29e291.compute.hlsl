// 2cc4c197ee29e291, compute: which tiles of 8 x 8 places a later pass has to do. A place is four pixels. A tile counts if one of its pixels has a mark and
// not the bit 4 in it; then it goes into the lists of tiles, one of them by whether a pixel of the kinds 2 or 13 is in it. Where no pixel counts, each
// place of the picture behind it is cleared.
//
// Only the thread in a tile's corner puts it into the lists. The translation of the game's program does not make use of that: for each counter it asks
// anew which of the 64 threads take part, and has the two waves of 32 agree, with 58 waits in all. Here the threads vote once, and that one thread goes on alone.
cbuffer Roots : register(b0) {
    uint4 unused;
    uint unused_too;
    uint views;         // where the table of the program's views begins, eight times its place in `words`
    uint2 not_used;
    uint not_used_too;
    uint only_mark;     // not nought: the tile goes into no list by its kind
    uint shifts;        // two bits for each raw view: the words it begins behind a multiple of 16 bytes
    uint nor_this;
};
cbuffer Pass : register(b128, space1) { uint4 k[4096]; };
ByteAddressBuffer words : register(t252, space1);
Texture2D<float4> kinds : register(t0, space2);
Texture2D<float4> marks : register(t1, space2);
SamplerState nearest : register(s0);
RWByteAddressBuffer counts : register(u0, space2);
RWByteAddressBuffer counts_by_kind : register(u1, space2);
RWByteAddressBuffer some_there : register(u2, space2);
RWTexture2D<float4> cleared : register(u3, space2);
RWBuffer<float4> steps : register(u4, space2);
RWBuffer<float4> halves : register(u5, space2);
RWBuffer<float4> tiles : register(u6, space2);

static const uint MAX_ELEMENT = 134217727u;
static const uint MAX_BYTE = 2147483584u;

groupshared uint g_counts;
groupshared uint g_kind;

uint view(uint at) { return words.Load(((views + at * 32u) >> 5u) << 2u) & 0xfffffffu; }

void put(uint slot, uint at, uint v) {
    RWBuffer<float4> to = ResourceDescriptorHeap[NonUniformResourceIndex(slot)];
    to[min(at, MAX_ELEMENT)] = asfloat(v).xxxx;
}

// The tile whose first place is p goes into the lists. (All are multiples of 8, so the bits of p and the bits of 2 p do not meet.)
void enlist(uint2 p, bool whole) {
    const uint place = p.y << 16u | p.x, pixel = p.y << 17u | p.x << 1u, by = (shifts >> 28u) & 12u;
    uint at, unused_count;
    if (!whole) {
        counts.InterlockedAdd(64u + by, 1u, at);
        counts.InterlockedAdd(96u + by, 2u, unused_count);
        halves[min(at, MAX_ELEMENT)] = asfloat(place).xxxx;
    }
    counts.InterlockedAdd(by, 4u, at);
    counts.InterlockedAdd(32u + by, 8u, unused_count);
    tiles[min(at >> 2u, MAX_ELEMENT)] = asfloat(pixel).xxxx;

    RWTexture2D<uint> coarse = ResourceDescriptorHeap[view(13u)];
    InterlockedOr(coarse[uint2(p.x >> 9u, p.y >> 8u)], 1u << ((p.y >> 3u & 24u) | (p.x >> 6u & 7u)));
    RWTexture2D<uint> fine = ResourceDescriptorHeap[view(12u)];
    InterlockedOr(fine[uint2(p.x >> 6u, p.y >> 5u)], 1u << ((p.y & 24u) | (p.x >> 3u & 7u)));
    some_there.Store(4u + ((shifts >> 24u) & 12u), 1u);
    if (only_mark != 0u) return;

    const uint kind = g_kind, first = kind << 5u, shift = (shifts >> 26u) & 12u;
    uint four;
    counts_by_kind.InterlockedAdd(min(first + shift, MAX_BYTE), 1u, at);
    counts_by_kind.InterlockedAdd(min(first + 64u + shift, MAX_BYTE), 4u, four);
    put(view(kind == 0u ? 5u : 7u), four >> 2u, pixel);
    put(view(kind == 0u ? 9u : 3u), at, place);
}

[numthreads(8, 8, 1)]
void main(uint3 group : SV_GroupID, uint3 local : SV_GroupThreadID, uint t : SV_GroupIndex) {
    const uint2 p = group.xy * 8u + local.xy;
    const float2 size = asfloat(k[3].xy), step = asfloat(k[3].zw);
    const uint2 pixels = uint2(size);
    const bool there = p.x * 2u < pixels.x && p.y * 2u < pixels.y;
    precise const float2 uv = (0.5f + float2(p)) * (step + step);
    bool counts_here = false, kind_here = false;
    if (there) {
        const uint4 mark = asuint(marks.GatherGreen(nearest, uv));
        counts_here = any(and(mark != 0u, (mark & 4u) == 0u));
        [branch] if (counts_here && only_mark == 0u) {
            const uint4 kind = uint4(255.0f * kinds.GatherAlpha(nearest, uv)) & 31u;
            kind_here = any(or(kind == 2u, kind == 13u));
        }
    }
    if (t == 0u) {
        g_counts = 0u;
        g_kind = 0u;
    }
    GroupMemoryBarrierWithGroupSync();
    if (counts_here) g_counts = 1u;
    if (kind_here) g_kind = 1u;
    GroupMemoryBarrierWithGroupSync();

    const float whole = asfloat(k[0].x);
    if (g_counts != 0u) {
        if (t == 0u) enlist(p, whole >= size.x);
    } else if (there) {
        const float4 nothing = asfloat(0xffffffffu).xxxx;
        if (whole < size.x || whole > size.x) {
            cleared[p] = nothing;
        } else {
            const uint2 q = p * 2u;
            cleared[q] = nothing;
            cleared[q | uint2(1u, 0u)] = nothing;
            cleared[q | uint2(1u, 1u)] = nothing;
            cleared[q | uint2(0u, 1u)] = nothing;
        }
    }
    const uint at = (pixels.x >> 1u) * p.y + p.x;
    if (k[49].z > at) steps[min(at, MAX_ELEMENT)] = 0.0f;
}
