// 5c6224a6bc3a4066, compute. The maximum of each 16x16 block of t0.x, written
// to all four channels of one u0 texel.
// WaveSize 32 is form 0's own.
//
// Form 0 reduces an 8x8 block per 64 threads, elects a thread for each, then
// folds the four results across a quad. All of that is one maximum over the
// group, so each wave folds its texels and adds one word to group memory.

cbuffer Roots : register(b0, space0) { uint4 roots[2]; }
Texture2D<float4> source : register(t0, space2);
RWTexture2D<float4> target : register(u0, space2);

groupshared uint groupMax;

// Unsigned order that matches float order. NaN goes below everything, as
// FMax passes over it. The zero that group memory starts with unpacks to NaN,
// which is also what form 0 gives when every texel is NaN.
uint pack(float v)
{
    uint u = asuint(v);
    if ((u & 0x7fffffffu) > 0x7f800000u)
        return 0u;
    return u ^ (uint(int(u) >> 31) | 0x80000000u);
}

float unpack(uint key)
{
    return asfloat(key ^ (uint(int(~key) >> 31) | 0x80000000u));
}

[WaveSize(32)]
[numthreads(256, 1, 1)]
void main(uint3 group : SV_GroupID, uint index : SV_GroupIndex)
{
    groupMax = 0u;

    // Consecutive threads cover an 8x4 rectangle.
    uint2 local = uint2((index & 7u) | ((index >> 4) & 8u), (index >> 3) & 15u);
    float waveMax = WaveActiveMax(source.Load(int3(group.xy * 16u + local, 0)).x);

    GroupMemoryBarrierWithGroupSync();
    if (WaveIsFirstLane())
        InterlockedMax(groupMax, pack(waveMax));
    GroupMemoryBarrierWithGroupSync();

    if (index == 0u) {
        // Form 0 declares b0 without reading it. The shift is always zero
        // and only keeps that row in the binding table.
        uint2 texel = group.xy + (roots[0].x & (WaveGetLaneCount() >> 8));
        target[texel] = unpack(groupMax).xxxx;
    }
}
