// Broken points (not a number, or endless) taken out of the picture and of how things moved, before an upscaler gets them (src/render/clean.rs).
// The rule began as the usual engine's (crates/leonida-gpu, upscaler_clean.rs); this one looks further for a sound point, and tells endless light apart.
//
//   dxc -T cs_6_0 -E main -Fo clean.dxil clean.hlsl
//
// An upscaler spreads such a point over those around it and keeps it: black or grey squares that stay for some frames. Every sound one goes through to the
// bit, one below nought too.
cbuffer Constants : register(b0) {
    uint2 size;
    // The part of it that is drawn.
    uint2 render;
    // COLOUR, SHOWN.
    uint kind;
    // Which of the run's pictures it is, from 1 on.
    uint picture;
};
Texture2D<float4> given : register(t0);
RWTexture2D<float4> clean : register(u0);
// What was broken since the start, for the log. (Nothing here is touched where nothing is.)
RWStructuredBuffer<uint> found : register(u0, space1);
// Of the picture's points: how many are no number, how many endless; of both, how many have no sound one within 4 points, and how many none within 16.
static const uint NONE = 0;
static const uint ENDLESS = 1;
static const uint FAR = 2;
static const uint BLACK = 3;
// In how many pictures there were any. How many of the movement's.
static const uint PICTURES = 4;
static const uint MOVED = 5;
// The last picture that had any, and where one of them was: across in the lower half, down in the upper.
static const uint LAST = 6;
static const uint WHERE = 7;

static const uint COLOUR = 1;
// Broken points of the picture in colours of their own, to be seen: no number magenta, endless cyan.
static const uint SHOWN = 2;

#include "broken.hlsli"

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float4 v = given.Load(int3(id.xy, 0));
    bool4 ok = sound(v);
    [branch] if (!all(ok)) {
        [branch] if ((kind & COLOUR) != 0 && !all(ok.rgb)) {
            bool endless = endless_light(v.rgb);
            int away;
            float3 instead = around(given, int2(render), int2(id.xy), endless, away);
            if ((kind & SHOWN) != 0) {
                // (Twice as bright as what is around, by day and by night.)
                float bright = min(2.0 * max(instead.r, max(instead.g, instead.b)) + 0.25, 60000.0);
                instead = bright * (endless ? float3(0.0, 1.0, 1.0) : float3(1.0, 0.0, 1.0));
            }
            v = float4(instead, ok.a ? v.a : 0.0);
            // (What lies beyond what is drawn is old, and nobody sees it.)
            if (all(id.xy < render)) {
                // (One of a wave adds for all: in a large patch each point would wait for every other.)
                uint4 here = uint4(WaveActiveCountBits(!endless), WaveActiveCountBits(endless), WaveActiveCountBits(away > 4), WaveActiveCountBits(away > 16));
                if (WaveIsFirstLane()) {
                    InterlockedAdd(found[NONE], here.x);
                    InterlockedAdd(found[ENDLESS], here.y);
                    InterlockedAdd(found[FAR], here.z);
                    InterlockedAdd(found[BLACK], here.w);
                    uint last;
                    InterlockedExchange(found[LAST], picture, last);
                    if (last != picture) {
                        InterlockedAdd(found[PICTURES], 1);
                        found[WHERE] = id.x | id.y << 16;
                    }
                }
            }
        } else {
            v = float4(ok.r ? v.r : 0.0, ok.g ? v.g : 0.0, ok.b ? v.b : 0.0, ok.a ? v.a : 0.0);
            if ((kind & COLOUR) == 0 && all(id.xy < render)) {
                uint here = WaveActiveCountBits(true);
                if (WaveIsFirstLane()) InterlockedAdd(found[MOVED], here);
            }
        }
    }
    clean[id.xy] = v;
}
