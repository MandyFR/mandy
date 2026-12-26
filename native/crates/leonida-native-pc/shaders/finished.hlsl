// What the window shows while a filter of the player's is on (src/render/screen.rs): as `texel` of screen.hlsl, with the usual engine's filters on the
// picture, under the interface.
//
//   dxc -T ps_6_6 -E finished_texel -I <where the build puts filters.hlsl> -Fo screen_finished.dxil finished.hlsl
//
// `filters.hlsl` is made of that engine's own source by build.rs (`crates/leonida-gpu`, color.rs and finish.rs): its `finished` is what does it. That
// was written for a pass of that engine; what it names there stands here.
#include "screen.hlsl"

cbuffer Grade : register(b2) {
    float3 grade_gains;
    float grade_saturation;
    float3 grade_tint;
    float grade_tint_strength;
    float3 grade_luma;
    float grade_contrast;
    float grade_separation;
};

struct Corner {
    float4 at : SV_Position;
    float2 uv : TEXCOORD0;
};

#define paper_white_nits white
#define pq_to_linear nits_of
#define linear_to_pq pq
// 1: the colours are those of a screen in HDR.
static uint flags;
static float exposure_mul;
// The pixel itself, which is read as it is shown without a filter.
static float2 centre_uv;
static float4 centre;

struct Plane {
    float4 SampleLevel(SamplerState by_which, float2 uv, float level) {
        if (all(uv == centre_uv))
            return centre;
        Texture2D<float4> picture = ResourceDescriptorHeap[under];
        float4 c = float4(picture.SampleLevel(by_which, uv, level).rgb, 1.0);
        return what & UNDER_IS_PLAIN ? brought(c, white) : c;
    }
};
static Plane plane;

#include "filters.hlsl"

float4 finished_texel(float4 pixel : SV_Position) : SV_Target {
    float2 at = pixel.xy - origin;
    if (any(at < 0.0) || any(at >= size))
        return float4(0.0, 0.0, 0.0, 1.0);
    flags = white > 0.0 ? 1 : 0;
    // (How warm this engine's own setting has it is in `grade_gains`.)
    exposure_mul = times;
    Corner c;
    c.at = pixel;
    c.uv = at / size;
    centre_uv = c.uv;
    centre = picture_at(at);
    return with_interface(lifted(finished(c).rgb), at);
}
