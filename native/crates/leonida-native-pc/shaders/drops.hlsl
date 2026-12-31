// Drops of rain go as what is around them does, before DLSS gets how the points of the picture moved (src/render/drops.rs).
//
//   dxc -T cs_6_0 -E main -Fo drops.dxil drops.hlsl
//
// The engine draws each drop with the way it fell, from a few points to hundreds of them in a frame, on lone points of a picture that may stand still. DLSS's
// models J and K then look for each of them where it says it was, and leave small crosses, dark and light, on whatever is behind.
// So a point that goes as next to nothing around it does gets the way most of those went. How far away it is does not help: a drop has a depth of its own, as
// a cable has. But a cable goes on: a line through the point comes out of the ring around it on both sides, whichever way it lies. A long drop does as well,
// only it lies along the way it fell, and it ends.
cbuffer Constants : register(b0) {
    // The part of the textures that is the picture, and all of them.
    uint2 render;
    uint2 size;
    // What a way is times to be in points of the picture.
    float2 in_points;
};
Texture2D<float2> ways : register(t0);
RWTexture2D<float2> to : register(u0);

static const int2 AROUND[8] = {int2(-1, -1), int2(0, -1), int2(1, -1), int2(-1, 0), int2(1, 0), int2(-1, 1), int2(0, 1), int2(1, 1)};
// A way that is nearer than this to that of the others, in points, makes no cross. What goes no farther than this itself is no drop.
static const float LEAST = 2.0;
// The ring: the points at so many from the middle, 0 to 39 around it. The one across from `i` is `i + 20`.
static const int RING = 5;
static const uint HALF = 20;
// With so many of the ring going its way a point is part of something large.
static const uint LARGE = 10;
// A drop is over so far from its middle.
static const float FAR = 24.0;

// Whether two points go the same way: to half a point, or a tenth of it.
bool alike(float2 a, float2 b) {
    a *= in_points;
    b *= in_points;
    return length(a - b) < 0.5 + 0.1 * max(length(a), length(b));
}

bool inside(int2 at) {
    return all(at >= 0) && all(at < int2(render));
}

int2 ring(uint i) {
    int along = int(i % 10) - RING;
    switch (i / 10) {
        case 0: return int2(along, -RING);
        case 1: return int2(RING, along);
        case 2: return int2(-along, RING);
        default: return int2(-RING, -along);
    }
}

// A way there and the same way back are one: twice its angle. (To take the middle of how a line lies.)
float2 twice(float2 a) {
    return float2(a.x * a.x - a.y * a.y, 2.0 * a.x * a.y);
}

// Those of one half of the ring that have one of `other` across from them, to three places. (`own`: all of the half's, for the ends of it.)
uint across(uint own, uint other) {
    uint near = (other << 3) | ((own & 7) << 23);
    uint found = 0;
    [unroll] for (uint i = 0; i < 7; i++) found |= near >> i;
    return found;
}

// Whether the point is on something that goes on, and is no drop. `off`: its way less that of what is around it, in points.
bool goes_on(int2 at, float2 own, float2 off) {
    // Of each half of the ring: those that go its way, and those and the ones outside of the picture, of which nobody knows.
    uint2 same = 0, may = 0;
    float2 lies = 0.0;
    [loop] for (uint i = 0; i < 2 * HALF; i++) {
        int2 step = ring(i);
        uint half_of = i / HALF, bit = 1u << (i % HALF);
        if (!inside(at + step)) {
            may[half_of] |= bit;
        } else if (alike(ways.Load(int3(at + step, 0)), own)) {
            may[half_of] |= bit;
            same[half_of] |= bit;
            lies += twice(float2(step));
        }
    }
    if (countbits(same.x) + countbits(same.y) >= LARGE) return true;
    if (((same.x & across(may.x, may.y)) | (same.y & across(may.y, may.x))) == 0) return false;
    // A line. It is a long drop if it lies along the way it fell and is over soon on one side at least.
    // (0.92: within twelve degrees.)
    lies /= length(lies);
    if (!(dot(lies, twice(normalize(off))) > 0.92)) return true;
    float2 along = float2(sqrt(max(0.5 + 0.5 * lies.x, 0.0)), (lies.y < 0.0 ? -1.0 : 1.0) * sqrt(max(0.5 - 0.5 * lies.x, 0.0)));
    uint sides = 0;
    // (How it lies is known to a point or two in five, so it is looked for well to both sides: in a column of points, or a row where it is steep. The thinnest
    // of lines has a point in each; it would slip through a slanted one, corner to corner.)
    bool steep = abs(along.y) > abs(along.x);
    int2 there = int2(round(along * FAR));
    int reach = int(8.0 / max(abs(along.x), abs(along.y)) + 0.5);
    [loop] for (int n = -reach; n <= reach && sides != 3; n++) {
        int2 aside = steep ? int2(n, 0) : int2(0, n);
        int2 a = at + there + aside;
        int2 b = at - there + aside;
        sides |= !inside(a) || alike(ways.Load(int3(a, 0)), own) ? 1 : 0;
        sides |= !inside(b) || alike(ways.Load(int3(b, 0)), own) ? 2 : 0;
    }
    return sides == 3;
}

float2 way(int2 at) {
    float2 own = ways.Load(int3(at, 0));
    // (Asked this way round, a number that is none keeps the point as it is, here and below.)
    [branch] if (!(length(own * in_points) >= LEAST)) return own;
    // (Nearly all are done here: above, left, right and below go the same way.)
    bool calm = true;
    [unroll] for (uint side = 0; side < 4; side++) {
        int2 beside = at + 2 * AROUND[uint4(1, 3, 4, 6)[side]];
        calm = calm && inside(beside) && alike(ways.Load(int3(beside, 0)), own);
    }
    [branch] if (calm) return own;
    // The ways of the others, and which of them are in the picture (one, or nothing).
    float2 there[16];
    float is[16];
    float n = 0.0, same = 0.0;
    [unroll] for (uint i = 0; i < 8; i++) {
        int2 beside = at + 2 * AROUND[i];
        is[i] = inside(beside) ? 1.0 : 0.0;
        there[i] = inside(beside) ? ways.Load(int3(beside, 0)) : 0.0;
        n += is[i];
        same += alike(there[i], own) ? is[i] : 0.0;
    }
    // (Most of the others are here and below: what is behind a drop, and the edges of things.)
    [branch] if (same * 4.0 >= n * 3.0) return own;
    [unroll] for (uint j = 8; j < 16; j++) {
        int2 beside = at + RING * AROUND[j - 8];
        is[j] = inside(beside) ? 1.0 : 0.0;
        there[j] = inside(beside) ? ways.Load(int3(beside, 0)) : 0.0;
        n += is[j];
        same += alike(there[j], own) ? is[j] : 0.0;
    }
    [branch] if (same * 2.0 >= n) return own;
    // The one that the others are nearest to. (Each two of them once.)
    float sums[16] = {0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0};
    [unroll] for (uint a = 0; a < 16; a++) {
        [unroll] for (uint b = a + 1; b < 16; b++) {
            float apart = length((there[a] - there[b]) * in_points);
            sums[a] += is[b] * apart;
            sums[b] += is[a] * apart;
        }
    }
    float2 best = own;
    float least = 1e30;
    [unroll] for (uint c = 0; c < 16; c++) {
        bool nearer = is[c] != 0.0 && sums[c] < least;
        least = nearer ? sums[c] : least;
        best = nearer ? there[c] : best;
    }
    float2 off = (own - best) * in_points;
    if (!(length(off) >= LEAST)) return own;
    return goes_on(at, own, off) ? own : best;
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    to[id.xy] = inside(int2(id.xy)) ? way(int2(id.xy)) : ways.Load(int3(id.xy, 0));
}
