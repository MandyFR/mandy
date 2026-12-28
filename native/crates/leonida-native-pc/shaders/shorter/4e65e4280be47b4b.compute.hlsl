// 4e65e4280be47b4b, compute: checkerboard depth reduction and coverage.
#include "words.hlsli"

cbuffer Roots : register(b0, space0) { uint4 c[2]; }
cbuffer Frame : register(b128, space1) { float4 frame[4096]; }
cbuffer View : register(b129, space1) { float4 view[4096]; }
ByteAddressBuffer camera : register(t128, space1);
SamplerState nearest : register(s0, space0);
Texture2D<float4> layerR : register(t0, space2);
Texture2D<float4> layerG : register(t1, space2);
Texture2D<float4> depth : register(t2, space2);
Texture2D<float4> coverage : register(t3, space2);
RWTexture2D<float4> layerOut : register(u0, space2);
RWTexture2D<float4> coverageOut : register(u1, space2);
RWTexture2D<float4> depthOut : register(u2, space2);

float max4(float4 v) { return max(max(max(v.x, v.y), v.z), v.w); }
float checker(float4 v, uint parity) {
    return select((parity & 1) == 0, min(min(min(v.x, v.y), v.z), v.w), max4(v));
}

// Empty gathers are NaN sentinels. FMax ignores them unless both operands are empty.
float present(float4 taps) {
    const float m = max4(taps);
    return abs(m) > 0 ? m : asfloat(0xffffffffu);
}

float skyDistance(uint shift, float2 uv) {
    const float3 x = camera.Load<float3>(shift + 16);
    const float3 y = camera.Load<float3>(shift + 28);
    const float3 z = camera.Load<float3>(shift + 40);
    const float2 screen = mad(uv, float2(2, -2), float2(-1, 1));
    const float3 ray = mad(float3(x.x, y.x, z.x), screen.x,
                           mad(screen.y, float3(x.y, y.y, z.y), float3(x.z, y.z, z.z)));
    const float radius = frame[145].w, height = view[12].z;
    precise float offset = ((radius + 1) + max(height, 0)) - height;
    const float a = len2(ray);
    const float b = mad(offset, ray.z, offset * ray.z);
    const float cc = mad(offset, offset, -(radius * radius));
    const float disc = mad(b, b, (-4 * a) * cc);
    const float diameter = radius + radius;
    if (or(disc < 0, a == 0)) return diameter;
    const float root = sqrt(disc);
    // Keep the doubled denominator rounded before the reciprocal.
    const float2 hits = mul0(float2(-b - root, root - b), rcp(mad(2, a, -0.0)));
    return select(all(hits < 0), diameter, min(min(diameter, hits.x), hits.y));
}

[numthreads(8, 8, 1)]
void main(uint3 tid : SV_DispatchThreadID) {
    const uint2 p = tid.xy;
    const uint shift = (c[1].z & 3) << 2;
    const float2 projection = camera.Load<float2>(shift + 8);
    const float2 size = camera.Load<float2>(shift + 68) * 0.5;
    precise float2 uv = frame[27].xy * ((float2)p + 0.5);
    precise float2 center = round(size * uv);
    // A rounded integer +/- 0.5 cannot be zero. Keep the round trip for parity at the edges.
    precise float2 inv = rcp(size), lo = (center - 0.5) * inv, hi = (center + 0.5) * inv;
    const uint2 l = (uint2)(lo * size), h = (uint2)(hi * size);
    const float2 tr = float2(hi.x, lo.y), bl = float2(lo.x, hi.y);
    float4 d;
    d.x = checker(depth.GatherRed(nearest, lo), l.x ^ l.y);
    d.y = checker(depth.GatherRed(nearest, tr), h.x ^ l.y);
    d.z = checker(depth.GatherRed(nearest, bl), l.x ^ h.y);
    d.w = checker(depth.GatherRed(nearest, hi), h.x ^ h.y);
    const float z = checker(d, p.x ^ p.y);
    float distance;
    [branch] if (z == 0) distance = skyDistance(shift, uv);
    else distance = mul0(projection.x, rcp((projection.y + 1) - z));

    float layer = 0;
    [branch] if (frame[26].z != 0) {
        const float4 g = float4(present(layerG.GatherGreen(nearest, lo)), present(layerG.GatherGreen(nearest, tr)),
                                present(layerG.GatherGreen(nearest, bl)), present(layerG.GatherGreen(nearest, hi)));
        const float4 r = float4(present(layerR.GatherRed(nearest, lo)), present(layerR.GatherRed(nearest, tr)),
                                present(layerR.GatherRed(nearest, bl)), present(layerR.GatherRed(nearest, hi)));
        layer = frame[26].z * rcp((frame[26].w + 1) - max(max4(g), max4(r)));
    }
    const float red = max4(coverage.GatherRed(nearest, uv));
    const float green = max4(coverage.GatherGreen(nearest, uv));
    const float blue = max4(coverage.GatherBlue(nearest, uv));
    depthOut[p] = float4(distance, 0, 0, 0);
    layerOut[p] = float4(layer, 0, 0, 0);
    coverageOut[p] = float4(max(max(red, green), blue), 0, 0, 0);
}
