// Two panes of glass as good as in one place get the same direction (src/render/smooth/panes.rs). (Origin: NOTICE.md.)
//
// The engine draws them as a chessboard, or the one in one point of four. In both, the points to both sides of one, above and below it or at two corners
// are the other pane's. Over bent glass they turn to the one side and to the other, and over one pane they are all the same.
cbuffer Constants : register(b0) {
    uint2 size;
    // Which look this is.
    uint number;
};
// The way the pane faces in 24 bits, how rough it is and marks above that; its depth. 0: no glass.
Texture2D<uint2> layer : register(t0);

static const uint WAY = 0xffffff;
// How far apart two directions are, squared: more than the steps they are kept in, and 2 degrees at the most.
static const float LEAST = 0.000001;
static const float MOST = 0.0012;
// The same for the depths, as a part of them.
static const float BEHIND = 0.01;

float3 direction(uint p) {
    float2 e = float2((float)(p & 0xfff), (float)((p >> 12) & 0xfff)) / 2047.5 - 1.0;
    float3 n = float3(e, 1.0 - abs(e.x) - abs(e.y));
    float t = saturate(-n.z);
    n.x -= n.x >= 0.0 ? t : -t;
    n.y -= n.y >= 0.0 ? t : -t;
    return normalize(n);
}

float apart(float3 a, float3 b) {
    float3 d = a - b;
    return dot(d, d);
}

// The way the other pane faces, in xyz the direction, and in w whether there is one; `way`: its bits.
float4 other(int2 at, uint2 own, out uint way) {
    static const int2 STEPS[4] = { int2(1, 0), int2(0, 1), int2(1, 1), int2(1, -1) };
    way = 0;
    float3 n = direction(own.x);
    float z = asfloat(own.y);
    for (int i = 0; i < 4; ++i) {
        int2 from = at - STEPS[i];
        int2 to = at + STEPS[i];
        if (any(min(from, to) < 0) || any(max(from, to) >= int2(size))) {
            continue;
        }
        uint2 a = layer[from];
        uint2 b = layer[to];
        if ((a.x & WAY) == 0u || (b.x & WAY) == 0u || abs(asfloat(a.y) - z) > BEHIND * z || abs(asfloat(b.y) - z) > BEHIND * z) {
            continue;
        }
        float3 theirs = direction(a.x);
        float turned = apart(theirs, n);
        if (turned < LEAST || turned > MOST || apart(theirs, direction(b.x)) > 0.1 * turned) {
            continue;
        }
        way = a.x & WAY;
        return float4(theirs, 1.0);
    }
    return 0.0;
}

#ifdef LOOK
RWTexture2D<uint> found : register(u0);

// One point of each eight by eight: any point inside such glass tells, whichever pane's it is.
[numthreads(8, 8, 1)]
void main(uint2 id : SV_DispatchThreadID) {
    uint2 at = id * 8 + 4;
    if (any(at >= size)) {
        return;
    }
    uint2 own = layer[at];
    uint way;
    if ((own.x & WAY) != 0u && other(int2(at), own, way).w != 0.0) {
        found[uint2(0, 0)] = number;
    }
}
#else
RWTexture2D<uint2> evened : register(u0);

[numthreads(8, 8, 1)]
void main(uint2 id : SV_DispatchThreadID) {
    if (any(id >= size)) {
        return;
    }
    uint2 own = layer[id];
    if ((own.x & WAY) != 0u) {
        uint way;
        float4 theirs = other(int2(id), own, way);
        // The one of the two that all points agree on.
        if (theirs.w != 0.0 && dot(theirs.xyz - direction(own.x), float3(0.53, 0.61, 0.59)) > 0.0) {
            own.x = (own.x & ~WAY) | way;
        }
    }
    evened[id] = own;
}
#endif
