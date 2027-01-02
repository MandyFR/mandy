// Points that flash in what shines, brought down to what was there and is around before an upscaler gets the picture (src/render/sparkles.rs).
//
//   dxc -T cs_6_0 -E main -Fo sparkles.dxil sparkles.hlsl
//
// The bound by the point's own past is the usual engine's (crates/leonida-gpu, firefly/temporal.rs); what is meant for a picture that moves, and that only
// surfaces with traced reflections are looked at, is of here. Every other point goes through to the bit.
cbuffer Constants : register(b0) {
    uint2 render;
    // Of how things moved, to points of the picture. (Where a point was is where it is and that.)
    float2 scale;
    // So many times as bright as what it is held against a point may be.
    float above;
    // How much of the past stays in it with each picture.
    float stays;
    float by_exposure;
    // 1: `before` has the picture before. 2: what is near has the larger depth.
    uint marks;
    // The roughest surface the engine traces reflections for.
    float roughest;
    // The same for points that are too dark: so many times what it is held against. 0: they stay.
    float below;
};
Texture2D<float4> given : register(t0);
Texture2D<float4> depth : register(t1);
Texture2D<float4> moved : register(t2);
// The way surfaces face, and how rough they are, as the engine's reflections go by it: wet ones are smoother.
Texture2D<float4> surface : register(t3);
RWTexture2D<float4> ours : register(u0);
RWTexture2D<uint> before : register(u1);
RWTexture2D<uint> after : register(u2);

// How far a depth may be from the one before, of the nearer one. What comes nearer was farther away: on a road in front of a car by more than a tenth in
// each picture, and all of the road was refused. So that much more for as many points as it moved.
static const float NEAR_ENOUGH = 0.1;
static const float COMES_NEARER = 0.4;
static const float FAST = 8.0;
// A point that was held so many pictures in a row is a light that stays.
static const uint LIGHT = 4;
// A darker point than this part of its bound is black: what colour it has is noise.
static const float BLACK = 1e-3;

float brightness(float3 c) {
    return max(dot(c, float3(0.2126, 0.7152, 0.0722)), 0.0) * by_exposure;
}

// By the bits: the compiler takes a comparison of a number with itself for true.
bool sound(float4 c) {
    return all((asuint(c) & 0x7f800000u) != 0x7f800000u);
}

// The past of a point in one word: its brightness (15 bits), how often it was held in a row (3, in two places) and which way (1), its depth (13).
float light_of(uint h) { return f16tof32(h & 0x7fffu); }
float depth_of(uint h) { return f16tof32(((h >> 17) & 0x1fffu) << 1); }
uint held_of(uint h) { return ((h >> 15) & 1u) | ((h >> 30) << 1); }
bool raised_of(uint h) { return ((h >> 16) & 1u) != 0u; }
uint packed(float light, uint near, uint held, bool raised) {
    return (f32tof16(light) & 0x7fffu) | ((held & 1u) << 15) | ((raised ? 1u : 0u) << 16) | ((near & 0x3ffeu) << 16) | ((held >> 1) << 30);
}

bool same(float now, float then, float nearer) {
    return abs(now - then) <= (then < now ? nearer : NEAR_ENOUGH) * max(now, then);
}

int2 inside(int2 p) {
    return clamp(p, 0, int2(render) - 1);
}

float beside(int2 p) {
    float4 c = given.Load(int3(inside(p), 0));
    return sound(c) ? brightness(c.rgb) : 0.0;
}

float near(int2 p) {
    float d = depth.Load(int3(inside(p), 0)).x;
    return (marks & 2u) != 0u ? d : 1.0 - d;
}

// The surface goes on evenly to all sides: no edge, and nothing so small as a lamp far away.
bool even(int2 p, float z) {
    float across = near(p + int2(1, 0)) + near(p - int2(1, 0)) - 2.0 * z;
    float down = near(p + int2(0, 1)) + near(p - int2(0, 1)) - 2.0 * z;
    return max(abs(across), abs(down)) < 0.02 * z;
}

// Whether all eight beside it are beyond `bound` too: then the light is another there. `light`: what they have together.
bool all_beyond(int2 p, float bound, bool over, out float3 light) {
    bool all_are = true;
    light = 0.0;
    [unroll] for (int y = -1; y <= 1; y++) {
        [unroll] for (int x = -1; x <= 1; x++) {
            if (x != 0 || y != 0) {
                float4 c = given.Load(int3(inside(p + int2(x, y)), 0));
                float3 rgb = sound(c) ? max(c.rgb, 0.0) : 0.0;
                float l = brightness(rgb);
                light += rgb;
                all_are = all_are && (over ? l > bound : l < bound);
            }
        }
    }
    return all_are;
}

// The second brightest of eight points round it, at a distance a ray's own spot does not reach (two by two points, and a faint rim).
float around(int2 p) {
    static const int2 RING[8] = {int2(3, 0), int2(-3, 0), int2(0, 3), int2(0, -3), int2(2, 2), int2(-2, 2), int2(2, -2), int2(-2, -2)};
    float most = 0.0, second = 0.0;
    [unroll] for (uint i = 0; i < 8; i++) {
        float l = beside(p + RING[i]);
        second = max(second, min(most, l));
        most = max(most, l);
    }
    return second;
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= render)) return;
    int2 p = int2(id.xy);
    float4 c = given.Load(int3(p, 0));
    uint kept_near = f32tof16(saturate(near(p))) & 0x3ffeu;
    float z = f16tof32(kept_near);
    bool is_sound = sound(c);
    float l = is_sound ? brightness(c.rgb) : 0.0;
    float stands = l;
    uint held = 0u;
    bool raised = false;
    // (The engine writes nothing of the sky there: what an earlier frame left is not its.)
    [branch] if (is_sound && z > 0.0 && surface.Load(int3(p, 0)).a <= roughest) {
        float2 way = moved.Load(int3(p, 0)).xy * scale;
        float2 at = float2(p) + 0.5 + way;
        bool known = false, was_raised = false;
        float here = 0.0, most = 0.0, least = 65504.0;
        uint was = 0u;
        [branch] if ((marks & 1u) != 0u && sound(way.xyxy) && all(at >= 0.0) && all(at < float2(render))) {
            int2 q = int2(at);
            uint h = before[q];
            float nearer = NEAR_ENOUGH + COMES_NEARER * saturate(length(way) / FAST);
            known = same(z, depth_of(h), nearer);
            [branch] if (known) {
                was = held_of(h);
                was_raised = raised_of(h);
                // Between its four nearest: taken from one alone, the past of what moves by less than half a point never moves.
                float2 mean = 0.0;
                [unroll] for (int y = -1; y <= 1; y++) {
                    [unroll] for (int x = -1; x <= 1; x++) {
                        int2 r = q + int2(x, y);
                        uint t = before[inside(r)];
                        float then = light_of(t);
                        most = max(most, then);
                        least = min(least, then);
                        float2 part = saturate(1.0 - abs(float2(r) + 0.5 - at));
                        mean += (same(z, depth_of(t), nearer) ? part.x * part.y : 0.0) * float2(then, 1.0);
                    }
                }
                here = mean.y > 1e-3 ? mean.x / mean.y : light_of(h);
            }
        }
        float bound = above * most;
        float floor_ = below * least;
        [branch] if (!known || l > bound) {
            // Without a past, and where all of it is another light, what is round it says what is too bright.
            float3 light;
            bool alone = known && !all_beyond(p, bound, true, light);
            [branch] if (!alone) {
                bound = max(bound, above * around(p));
            }
            uint run = was_raised ? 0u : was;
            // (In the dark nothing says what is too bright.)
            [branch] if (bound > 0.0 && l > bound && run < LIGHT && even(p, z)) {
                c.rgb *= bound / l;
                l = bound;
                held = run + 1u;
            }
        } else if (l < floor_ && l > floor_ * BLACK) {
            uint run = was_raised ? was : 0u;
            float3 light;
            [branch] if (run < LIGHT && !all_beyond(p, floor_, false, light) && even(p, z)) {
                // (Not made brighter: a point without the lamps' light has the sky's alone, and would be a blue one.)
                c.rgb += light * ((floor_ - l) / max(brightness(light), 1e-12));
                l = floor_;
                held = run + 1u;
                raised = true;
            }
        }
        stands = known ? lerp(l, here, stays) : l;
    }
    ours[p] = c;
    // (Held inside what fits: an endless past would never bound again.)
    after[p] = packed(min(stands, 65000.0), kept_near, held, raised);
}
