// The calls the card is to make of what rays have hit ask for no more groups than a card does in time (src/render/hits.rs).
//
//   dxc -T cs_6_0 -E main -Fo hits.dxil hits.hlsl
//
// A call is 32 bytes: its groups along x, y and z, and what is not looked at here. One that asks for no more than it may is not written, so what the engine's
// program made of an honest frame stays to the bit.
#define RS "RootConstants(num32BitConstants=9, b0), UAV(u0), UAV(u1), UAV(u2)"
cbuffer Constants : register(b0) {
    // How many calls there are, no more than MOST_CALLS.
    uint count;
    // The most groups along x and y, of one call, and of all of them together.
    uint most_x;
    uint most_y;
    uint most_each;
    uint most_all;
    // Where the engine has them, to be told again.
    uint2 where;
    // Where hits_counted.hlsl has noted what was hit (NOBODY: nobody knows), and how many rays fill a group.
    uint note;
    uint rays_of_a_group;
};
RWByteAddressBuffer calls : register(u0);
// How often there were too many, and of the first time: which call, what it asked for, what it got, and all groups that were asked for, as far as they were
// added up. The processor reads it. Nothing is written there as long as all is well.
RWByteAddressBuffer said : register(u1);
// The materials with rays and the most rays of one, for each table that is held.
RWByteAddressBuffer notes : register(u2);

static const uint MOST_CALLS = 1024;
static const uint THREADS = 256;
static const uint EACH = 32;
static const uint NOBODY = 0xffffffffu;

// What all calls take once each is held to its own limits (below 2^20 for one, so 32 bits hold the sum), and the materials they are for: a number that
// is too large for a count of materials stands for itself with what 32 bits hold for all of them.
groupshared uint all;
groupshared uint called;
static const uint TOO_MANY = 0x1ffffu;
// The first call that asked for more than it may, and which takes the most: that above, and the first of those that take as much.
groupshared uint first;
groupshared uint largest;
// The most each may take, if all together ask for too much. Else nothing is taken from them for that.
groupshared uint share;

// The most a call may ask for along x and y: by what was hit, where that is known, and never more than by time.
static uint limit_x;
static uint limit_y;

bool works(uint3 g) {
    return g.x != 0 && g.y != 0 && g.z != 0;
}

// (Its groups are no more than 32 bits hold: y is no more than what is left of the most for x, and z is one.)
uint3 held(uint3 g, uint each) {
    if (limit_x == 0 || limit_y == 0) {
        return uint3(0, 0, 1);
    }
    g.x = min(g.x, min(limit_x, each));
    g.y = min(g.y, min(limit_y, max(each / g.x, 1u)));
    g.z = 1;
    return g;
}

[RootSignature(RS)]
[numthreads(THREADS, 1, 1)]
void main(uint t : SV_GroupIndex) {
    uint n;
    uint2 hit = 0;
    if (t == 0) {
        all = 0;
        called = 0;
        first = count;
        largest = 0;
    }
    GroupMemoryBarrierWithGroupSync();
    limit_x = most_x;
    limit_y = most_y;
    // The engine's program goes through the same counts: for each that is not nought its call is for one material more, and for as many groups as those rays
    // fill, if no other of that call fills more. So no call of its can be over these two, whichever call a material belongs to.
    if (note != NOBODY) {
        hit = notes.Load2(note);
        uint fill = max(rays_of_a_group, 1u);
        limit_x = min(limit_x, hit.y / fill + (hit.y % fill != 0 ? 1 : 0));
        limit_y = min(limit_y, hit.x);
    }
    uint taken = 0;
    uint asked = 0;
    uint cut = count;
    uint top = 0;
    for (n = t; n < count; n += THREADS) {
        uint3 g = calls.Load3(EACH * n);
        asked += min(g.y, TOO_MANY);
        if (works(g)) {
            uint3 h = held(g, most_each);
            taken += h.x * h.y;
            cut = any(h != g) ? min(cut, n) : cut;
            top = max(top, h.x * h.y * MOST_CALLS + (MOST_CALLS - 1 - n));
        }
    }
    taken = WaveActiveSum(taken);
    asked = WaveActiveSum(asked);
    cut = WaveActiveMin(cut);
    top = WaveActiveMax(top);
    if (WaveIsFirstLane()) {
        InterlockedAdd(all, taken);
        InterlockedAdd(called, asked);
        InterlockedMin(first, cut);
        InterlockedMax(largest, top);
    }
    GroupMemoryBarrierWithGroupSync();
    if (t == 0) {
        // (All calls together are for every material that was hit, once.)
        if (note != NOBODY && called != hit.x) {
            uint others;
            said.InterlockedAdd(48, 1, others);
        }
        bool over = all > most_all;
        share = over ? most_all / count : 0;
        // (All of them together are too many, though none is by itself: the largest stands for them.)
        if (first == count && over) {
            first = MOST_CALLS - 1 - largest % MOST_CALLS;
        }
        if (first != count) {
            uint before;
            said.InterlockedAdd(0, 1, before);
            if (before == 0) {
                uint3 g = calls.Load3(EACH * first);
                uint3 h = held(g, over ? min(most_each, share) : most_each);
                said.Store4(4, uint4(first, g));
                said.Store4(20, uint4(h, count));
                said.Store3(36, uint3(all, where));
                said.Store3(52, uint3(note != NOBODY ? 1 : 0, hit));
            }
        }
    }
    // (Of all memory: the first thread has read a call for the log, and that is one the others may write now.)
    AllMemoryBarrierWithGroupSync();
    if (first == count) {
        return;
    }
    for (n = t; n < count; n += THREADS) {
        uint3 g = calls.Load3(EACH * n);
        if (works(g)) {
            uint3 h = held(g, share != 0 ? min(most_each, share) : most_each);
            if (any(h != g)) {
                calls.Store3(EACH * n, h);
            }
        }
    }
}
