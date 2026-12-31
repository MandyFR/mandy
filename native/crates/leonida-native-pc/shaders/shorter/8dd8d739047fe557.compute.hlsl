// 8dd8d739047fe557, compute: of the rays that hit each material it makes the calls for the programs of the materials. A thread is a material.
//
// In: how many rays hit each material, of one kind of ray or of two. Out, for each kind:
// - where the material's rays begin in the list of all rays: a counter gives each wave its place, in no fixed order;
// - a call for each kind of material: along x the groups for the most rays of one of its materials, along y how many of its materials were hit;
// - the list of these materials, `materials` places for each call.
//
// What is not done as in the pack's translation:
// - a material's record (116 bytes) says which call it belongs to. The game reads it for all 16,385; here only that of a material that was hit is read,
//   for nothing else asks for it. In a frame that is one in a hundred;
// - the game's group is one wave of 64. The translation puts two of 32 together behind each sum, with 33 waits. Here each wave takes its place from the
//   counter by itself. Then the materials of a group need not lie side by side in the list of rays. Nobody can rely on that: those of two groups never did.
//
// The size of the waves does not matter.
cbuffer Roots : register(b0) {
    uint4 unused;
    uint2 unused_too;
    uint calls;         // how many calls there are
    uint rays_of_group; // how many rays fill a group
    uint two_kinds;
    uint materials;
    uint first_group;
    uint shifts;        // two bits for each raw view: the words it begins behind a multiple of 16 bytes
};
ByteAddressBuffer records : register(t0, space2);
Buffer<float4> rays_b : register(t1, space2);
Buffer<float4> rays_a : register(t2, space2);
RWByteAddressBuffer counters : register(u0, space2);
RWByteAddressBuffer calls_a : register(u1, space2);
RWByteAddressBuffer calls_b : register(u2, space2);
RWBuffer<float4> list_b : register(u3, space2);
RWBuffer<float4> begin_b : register(u4, space2);
RWBuffer<float4> begin_a : register(u5, space2);
RWBuffer<float4> list_a : register(u6, space2);

static const uint MAX_ELEMENT = 134217727u;
static const uint MAX_BYTE = 2147483584u;

#ifdef IN_ORDER
groupshared uint g_lanes;       // the lanes of the waves that have come so far
groupshared uint2 g_rays[16];   // the rays of each wave, of either kind (as many as there are waves of 4)
groupshared uint2 g_first;
#else
// Where the rays of each material of this wave begin.
uint begins(uint rays, uint at) {
    const uint all = WaveActiveSum(rays), before = WavePrefixSum(rays);
    uint first = 0u;
    if (WaveIsFirstLane()) counters.InterlockedAdd(at, all, first);
    return WaveReadLaneFirst(first) + before;
}
#endif

// How many groups they fill. The game's own division, with what it makes of a group of no rays and of a sum past 32 bits.
uint groups_for(uint rays) {
    const uint by = rays_of_group, n = by + rays - 1u;
    uint r = uint(asfloat(0x4f7ffffeu) * (1.0f / float(by)));
    r += uint((uint64_t(r) * uint64_t((0u - by) * r)) >> 32u);
    uint q = uint((uint64_t(n) * uint64_t(r)) >> 32u), rest = n - q * by;
    if (by <= rest) { ++q; rest -= by; }
    return by <= rest ? q + 1u : q;
}

void add(RWByteAddressBuffer to, RWBuffer<float4> list, uint call, uint shift, uint rays, uint material) {
    uint most, place;
    to.InterlockedMax(min(call * 32u + shift, MAX_BYTE), groups_for(rays), most);
    to.InterlockedAdd(min(call * 32u + 4u + shift, MAX_BYTE), 1u, place);
    list[min(place + call * materials, MAX_ELEMENT)] = asfloat(material).xxxx;
}

[numthreads(64, 1, 1)]
void main(uint3 group : SV_GroupID, uint t : SV_GroupIndex) {
#ifdef IN_ORDER
    if (t == 0u) g_lanes = 0u;
    GroupMemoryBarrierWithGroupSync();
    // Whichever wave comes first has the first materials.
    const uint lanes = WaveActiveCountBits(true);
    uint lane = 0u;
    if (WaveIsFirstLane()) InterlockedAdd(g_lanes, lanes, lane);
    const uint wave = WaveReadLaneFirst(lane) / lanes;
    lane = WaveReadLaneFirst(lane) + WavePrefixCountBits(true);
    const uint m = (group.x + first_group) * 64u + lane, at = min(m, MAX_ELEMENT);
#else
    const uint m = (group.x + first_group) * 64u + t, at = min(m, MAX_ELEMENT);
#endif
    const bool there = m < materials;
    const uint counter = (shifts >> 26u) & 12u;
    const uint a = there ? asuint(rays_a[at].x) : 0u;
#ifdef IN_ORDER
    const uint b = there && two_kinds != 0u ? asuint(rays_b[at].x) : 0u;
    const uint2 of_wave = WaveActiveSum(uint2(a, b));
    uint2 before = WavePrefixSum(uint2(a, b));
    if (WaveIsFirstLane()) g_rays[wave] = of_wave;
    GroupMemoryBarrierWithGroupSync();
    uint i;
    for (i = 0u; i < wave; ++i) before += g_rays[i];
    if (lane == 0u) {
        uint2 all = 0u, first = 0u;
        for (i = 0u; i < 64u / lanes; ++i) all += g_rays[i];
        counters.InterlockedAdd(counter, all.x, first.x);
        if (two_kinds != 0u) counters.InterlockedAdd(counter + 4u, all.y, first.y);
        g_first = first;
    }
    GroupMemoryBarrierWithGroupSync();
    before += g_first;
    if (there) begin_a[at] = asfloat(before.x).xxxx;
    if (there && two_kinds != 0u) begin_b[at] = asfloat(before.y).xxxx;
#else
    const uint from_a = begins(a, counter);
    if (there) begin_a[at] = asfloat(from_a).xxxx;
    uint b = 0u;
    if (two_kinds != 0u) {
        b = there ? asuint(rays_b[at].x) : 0u;
        const uint from_b = begins(b, counter + 4u);
        if (there) begin_b[at] = asfloat(from_b).xxxx;
    }
#endif
    if ((a | b) == 0u) return;

    // The last two are no materials: the rays that hit nothing, and one more. Theirs are the last two calls.
    uint call;
    if (m == materials - 1u) {
        call = calls - 1u;
    } else if (m == materials - 2u) {
        call = calls - 2u;
    } else {
        const uint byte = m * 116u;
        call = records.Load(min(max(byte, byte + ((shifts >> 28u) & 12u)), MAX_BYTE)) >> 22u;
    }
    if (a != 0u) add(calls_a, list_a, call, (shifts >> 24u) & 12u, a, m);
    if (b != 0u) add(calls_b, list_b, call, (shifts >> 22u) & 12u, b, m);
}
