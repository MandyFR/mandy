// 565cc0b38920b229, compute: repack selected G-buffer pixels and apply the projected mask.
#include "words.hlsli"

cbuffer Roots : register(b0, space0) { uint4 c[3]; }
cbuffer View : register(b128, space1) { float4 view[4096]; }
ByteAddressBuffer material : register(t128, space1);
ByteAddressBuffer camera : register(t129, space1);
SamplerState maskSampler : register(s0, space0);
Texture2D<float4> mask : register(t0, space2);
Texture2D<float4> depth : register(t1, space2);
Texture2D<uint4> tags : register(t2, space2);
RWTexture2D<float4> color : register(u0, space2);
RWTexture2D<float4> normal : register(u1, space2);
RWTexture2D<float4> surface : register(u2, space2);
RWTexture2D<float4> gloss : register(u3, space2);

// Decode and re-encode in FP32. Cancelling the two normalizations changes 12-bit boundaries.
float3 packedNormal(float2 encoded) {
    const float2 e = mad(encoded, 2, -1);
    const float z = (1 - abs(e.x)) - abs(e.y);
    const float3 v = float3(folded(e, z), z);
    const float3 n = v * rsqrt(max(len2(v), TINY));
    const float inv = rcp((abs(n.y) + abs(n.x)) + abs(n.z));
    const float t = saturate(mul0(n.z, -inv));
    const float2 oct = mad(n.xy, inv, select(mul0(n.xy, inv) >= 0, t, -t));
    const uint2 q = (uint2)mad(2047.5, oct, 2047.5);
    const uint pair = q.x | (q.y << 12);
    return (float3)(uint3(pair, pair >> 8, pair >> 16) & 255) * 0.00392156886;
}

[numthreads(8, 8, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    const uint2 p = tid.xy;
    [branch] if ((tags.Load(int3(p, 0)).y & 23) != 3) return;

    const uint shifts = c[2].z, cam = shifts & 12, mat = (shifts & 3) << 2;
    const float4 a = camera.Load<float4>(cam + 8), b = camera.Load<float4>(cam + 24);
    const float2 invSize = camera.Load<float2>(cam + 76);
    const float strength = material.Load<float>(mat + 352);
    const float base = f16tof32(material.Load(mat + 504) >> 16);
    const uint4 params = material.Load4(mat + 536);
    const float low = f16tof32(params.w), high = f16tof32(params.w >> 16);
    const float3 oldNormal = normal[p].xyz;
    const float4 oldColor = color[p];

    precise float distance = 0;
    [branch] if (a.x != 0) distance = a.x * rcp((a.y + 1) - depth.Load(int3(p, 0)).x);
    const float2 screen = mad(((float2)p + 0.5) * float2(2, -2), invSize, float2(-1, 1));
    const float2 ray = mad(float2(a.z, b.y), screen.x, mad(float2(a.w, b.z), screen.y, b.xw));
    const float2 uv = mad(asfloat(params.x), mad(ray, distance, -view[12].xy), 0.5);
    const float m = mask.SampleLevel(maskSampler, uv, 0).x;
    const float bounded = max(min(m, low), min(max(m, low), high));
    const float scale = 0.503921568 - base;
    const float fade = saturate(mad(-10, scale * bounded, 1));
    const float amount = clamp(mad(scale, bounded, -(strength * fade)), -1, 1);

    const float roughness = sqrt(1 - sqrt(1 - asfloat(c[1].z)));
    color[p] = float4(oldColor.rgb, oldNormal.z > 0 ? 0.0196078438 : 0);
    normal[p] = float4(oldColor.a, packedNormal(oldNormal.xy));
    gloss[p] = float4(roughness.xxx, oldNormal.z);
    surface[p] = float4(0.5, amount, 1, 1);
}
