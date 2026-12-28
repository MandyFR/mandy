// bfad8c6743ac5977, compute. Sort 8x8 tiles by the material features they
// use, one list per feature set and per 4x8 half.
// WaveSize 32 is form 0's own.
//
// Form 0 goes through group memory once for each vote, each half and the
// election of a thread. Both halves fit in one word, so a single OR replaces
// all of them. Nothing depends on which thread appends the tile.

cbuffer Roots : register(b0, space0) { uint4 roots[2]; }
cbuffer Frame : register(b128, space1) { uint4 frame[4096]; }
Texture2D<uint4> visibility : register(t2, space2);
ByteAddressBuffer instances : register(t0, space2);
ByteAddressBuffer materials : register(t1, space2);
RWByteAddressBuffer lists : register(u0, space2);

// Bits 0..3 for the left half, 8..11 for the right.
groupshared uint groupFeatures;

uint placed(uint address, uint shift)
{
    return min(address, 0x7fffffc0u - shift) + shift;
}

// Take `count` places in the list of a feature set and return the address of
// the first. Eight counters come first, then `stride` places for each set.
uint claim(uint features, uint count, uint stride, uint shift)
{
    uint set = features >> 1;
    uint slot;
    lists.InterlockedAdd(set * 4u + shift, count, slot);
    return placed((8u + stride * set + slot) * 4u, shift);
}

[WaveSize(32)]
[numthreads(64, 1, 1)]
void main(uint3 group : SV_GroupID, uint index : SV_GroupIndex)
{
    groupFeatures = 0u;

    uint shifts = roots[1].z;
    uint3 view = frame[0].xyz;
    uint2 local = uint2(index & 7u, index >> 3);
    uint2 pixel = group.xy * 8u + local;

    uint features = 0u;
    if (all(pixel < view.xy)) {
        uint2 id = visibility.Load(int3(pixel, 0)).xy;
        if ((id.x | id.y) != 0u) {
            uint instance = (((id.x >> 27) | (id.y << 5)) & 8191u) * 336u + ((shifts >> 28) & 12u);
            uint material = instances.Load(instance + 88u);
            uint tint = instances.Load(instance + 140u);
            uint extra = instances.Load(instance + 312u);
            uint layer = materials.Load(placed(material * 176u + 4u, (shifts >> 26) & 12u));

            features = 1u;
            features |= (extra & 0xffffu) != 0u ? 2u : 0u;
            features |= layer != 0u ? 4u : 0u;
            features |= (tint & 0xff00u) != 0u ? 8u : 0u;
            features <<= (local.x & 4u) * 2u;
        }
    }
    uint waveFeatures = WaveActiveBitOr(features);

    GroupMemoryBarrierWithGroupSync();
    if (WaveIsFirstLane())
        InterlockedOr(groupFeatures, waveFeatures);
    GroupMemoryBarrierWithGroupSync();

    if (index == 0u) {
        uint found = groupFeatures;
        uint left = found & 15u;
        uint right = found >> 8;
        uint tile = (group.x << 3) | (group.y << 19);
        uint shift = (shifts >> 24) & 12u;
        if (left == right) {
            // One add for both. Every tile of the dispatch meets at these
            // eight counters, so half the adds is most of the gain.
            if (left != 0u)
                lists.Store2(claim(left, 2u, view.z, shift), uint2(tile, tile | 4u));
        } else {
            if (left != 0u)
                lists.Store(claim(left, 1u, view.z, shift), tile);
            if (right != 0u)
                lists.Store(claim(right, 1u, view.z, shift), tile | 4u);
        }
    }
}
