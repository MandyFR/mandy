// How many materials rays have hit, and the most rays of one: what the calls of hits.hlsl may ask for at the most (src/render/hits.rs).
//
//   dxc -T cs_6_0 -E main -Fo hits_counted.dxil hits_counted.hlsl
//
// It runs beside the engine's program that makes the calls of the same counts: both only read them.
#define RS "RootConstants(num32BitConstants=2, b0), SRV(t0), UAV(u0)"
cbuffer Constants : register(b0) {
    // How many materials rays were counted of, and where the two numbers go.
    uint materials;
    uint note;
};
ByteAddressBuffer rays : register(t0);
RWByteAddressBuffer notes : register(u0);

// As many threads as a group may have, and four counts a read: no thread goes back to memory more than a few times. (With 64 threads and a count a read
// each did so 257 times, one behind the other, and the card stood there for it ten times a frame.)
static const uint THREADS = 1024;

groupshared uint hit;
groupshared uint most;

// Four counts from `n` on, those behind the last one nought. Nothing is read behind it: the buffer has no end the card looks at.
uint4 four(uint n) {
    if (n + 4 <= materials) {
        return rays.Load4(4 * n);
    }
    uint4 of = 0;
    of.x = rays.Load(4 * n);
    if (n + 1 < materials) {
        of.y = rays.Load(4 * n + 4);
    }
    if (n + 2 < materials) {
        of.z = rays.Load(4 * n + 8);
    }
    return of;
}

[RootSignature(RS)]
[numthreads(THREADS, 1, 1)]
void main(uint t : SV_GroupIndex) {
    if (t == 0) {
        hit = 0;
        most = 0;
    }
    GroupMemoryBarrierWithGroupSync();
    uint mine = 0;
    uint longest = 0;
    for (uint n = 4 * t; n < materials; n += 4 * THREADS) {
        uint4 of = four(n);
        mine += dot(uint4(of != 0), 1);
        longest = max(longest, max(max(of.x, of.y), max(of.z, of.w)));
    }
    mine = WaveActiveSum(mine);
    longest = WaveActiveMax(longest);
    if (WaveIsFirstLane()) {
        InterlockedAdd(hit, mine);
        InterlockedMax(most, longest);
    }
    GroupMemoryBarrierWithGroupSync();
    if (t == 0) {
        notes.Store2(note, uint2(hit, most));
    }
}
