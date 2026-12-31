// The calls the card is to make of what rays have hit ask for no more groups than a card does in time (src/render/hits.rs).
//
//   dxc -T cs_6_0 -E main -Fo hits.dxil hits.hlsl
//
// A call is 32 bytes: its groups along x, y and z, and what is not looked at here. One that asks for no more than it may is not written, so what the engine's
// program made of an honest frame stays to the bit.
#define RS "RootConstants(num32BitConstants=7, b0), UAV(u0), UAV(u1)"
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
};
RWByteAddressBuffer calls : register(u0);
// How often there were too many, and of the first time: which call, what it asked for, what it got, and all groups that were asked for, as far as they were
// added up. The processor reads it. Nothing is written there as long as all is well.
RWByteAddressBuffer said : register(u1);

static const uint MOST_CALLS = 1024;
static const uint THREADS = 64;
static const uint EACH = 32;

// What each call takes once it is held to its own limits, and whether that is less than it asked for.
groupshared uint takes[MOST_CALLS];
groupshared uint cut[MOST_CALLS];
// The most each may take, if all together ask for too much. Else nothing is taken from them for that.
groupshared uint share;
groupshared uint first;

bool works(uint3 g) {
    return g.x != 0 && g.y != 0 && g.z != 0;
}

// (Its groups are no more than 32 bits hold: y is no more than what is left of the most for x, and z is one.)
uint3 held(uint3 g, uint each) {
    g.x = min(g.x, min(most_x, each));
    g.y = min(g.y, min(most_y, max(each / g.x, 1u)));
    g.z = 1;
    return g;
}

[RootSignature(RS)]
[numthreads(THREADS, 1, 1)]
void main(uint t : SV_GroupIndex) {
    uint n;
    for (n = t; n < count; n += THREADS) {
        uint3 g = calls.Load3(EACH * n);
        takes[n] = 0;
        cut[n] = 0;
        if (works(g)) {
            uint3 h = held(g, most_each);
            takes[n] = h.x * h.y;
            cut[n] = any(h != g) ? 1 : 0;
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (t == 0) {
        uint all = 0;
        uint largest = 0;
        first = count;
        for (n = 0; n < count; n++) {
            // (It stops at the top and does not begin anew.)
            all = all > 0xffffffffu - takes[n] ? 0xffffffffu : all + takes[n];
            if (first == count && cut[n] != 0) {
                first = n;
            }
            if (takes[n] > takes[largest]) {
                largest = n;
            }
        }
        bool over = all > most_all;
        share = over ? most_all / count : 0;
        // (All of them together are too many, though none is by itself: the largest stands for them.)
        if (first == count && over) {
            first = largest;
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
            }
        }
    }
    GroupMemoryBarrierWithGroupSync();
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
