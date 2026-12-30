// Broken points (not a number, or endless) taken out of the picture and of how things moved, before an upscaler gets them (src/render/clean.rs).
// The rule is the usual engine's (crates/leonida-gpu, upscaler_clean.rs).
//
//   dxc -T cs_6_0 -E main -Fo clean.dxil clean.hlsl
//
// An upscaler spreads such a point over those around it and keeps it: black or grey squares that stay for some frames. Every sound one goes through to the
// bit, one below nought too.
cbuffer Constants : register(b0) {
    uint2 size;
    // The part of it that is the picture.
    uint2 render;
    uint is_colour;
};
Texture2D<float4> given : register(t0);
RWTexture2D<float4> clean : register(u0);

// (By the bits: the compiler takes a comparison of a number with itself for true.)
bool4 sound(float4 v) {
    return (asuint(v) & 0x7f800000u) != 0x7f800000u;
}

// What stands in for a broken colour: the mean of the sound ones around it, one point away, else two, else four; black where all are broken. The brightest of
// three or more is left out, so that a lone spark beside it is not made wider.
float3 around(int2 at) {
    float4 sum = 0.0;
    [loop] for (int reach = 1; reach <= 4 && sum.w == 0.0; reach *= 2) {
        float3 top = 0.0;
        [loop] for (uint i = 0; i < 9; i++) {
            int2 beside = at + reach * (int2(i % 3, i / 3) - 1);
            if (all(beside >= 0) && all(beside < int2(render))) {
                float3 v = given.Load(int3(beside, 0)).rgb;
                if (all(sound(float4(v, 0.0)))) {
                    v = max(v, 0.0);
                    bool brighter = dot(v, 1.0) > dot(top, 1.0);
                    sum += float4(brighter ? top : v, 1.0);
                    top = brighter ? v : top;
                }
            }
        }
        sum += sum.w > 2.0 ? float4(0.0, 0.0, 0.0, -1.0) : float4(top, 0.0);
    }
    return sum.rgb / max(sum.w, 1.0);
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    if (any(id.xy >= size)) return;
    float4 v = given.Load(int3(id.xy, 0));
    bool4 ok = sound(v);
    [branch] if (!all(ok)) {
        [branch] if (is_colour != 0 && !all(ok.rgb)) {
            v = float4(around(int2(id.xy)), ok.a ? v.a : 0.0);
        } else {
            v = float4(ok.r ? v.r : 0.0, ok.g ? v.g : 0.0, ok.b ? v.b : 0.0, ok.a ? v.a : 0.0);
        }
    }
    clean[id.xy] = v;
}
