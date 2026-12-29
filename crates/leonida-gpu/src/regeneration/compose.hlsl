// What the denoiser changed, brought back into the title's picture: only the brightness, only where the neighbours
// say that a pixel stands out, and never by more than they say. From another port of the title (GPL-3.0-or-later).
#define ROOT "RootConstants(num32BitConstants=2, b0), DescriptorTable(SRV(t0, numDescriptors=10), UAV(u0, numDescriptors=1))"

cbuffer Frame : register(b0) { uint2 size; };
Texture2D<float4> hdr : register(t0);
Texture2D<float4> diffuse : register(t1);
Texture2D<float4> specular : register(t2);
Texture2D<float4> normal : register(t3);
Texture2D<float> depth : register(t4);
Texture2D<float4> velocity : register(t5);
Texture2D<float4> raw_diffuse : register(t6);
Texture2D<float4> raw_specular : register(t7);
Texture2D<float4> clean_diffuse : register(t8);
Texture2D<float4> clean_specular : register(t9);
RWTexture2D<float4> result : register(u0);

float luma(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }

float gain(int2 p, float3 c)
{
    float y = luma(c);
    float4 v = velocity[p];
    if (!(v.w > 0.0 && all(abs(v.xy * size) <= 16.0) && y > 0.001 && y < 65504.0) || any(c < 0.0) || any(p < 1) || any(p >= int2(size) - 1))
        return 1.0;
    float4 n = normal[p];
    float z = depth[p];
    float mean = 0.0, lo = 65504.0, hi = 0.0;
    const int2 around[4] = { int2(-1, 0), int2(1, 0), int2(0, -1), int2(0, 1) };
    [unroll] for (int i = 0; i < 4; ++i)
    {
        int2 t = p + around[i];
        float3 beside = hdr[t].rgb;
        float value = luma(beside);
        if (!(value > 0.0 && abs(depth[t] - z) < 0.01 * abs(z)) || any(abs(normal[t] - n) > 0.04)
            || any(abs(diffuse[t].rgb - diffuse[p].rgb) > 0.035) || any(abs(specular[t].rgb - specular[p].rgb) > 0.035)
            || any(abs(beside * y - c * value) > 0.08 * y * value))
            return 1.0;
        mean += 0.25 * value;
        lo = min(lo, value);
        hi = max(hi, value);
    }
    float residual = mean - y;
    if (hi - lo > 0.15 * mean || abs(residual) > 0.30 * mean || abs(residual) < max(hi - lo, 0.02 * mean))
        return 1.0;
    float3 delta = saturate(diffuse[p].rgb) * (clean_diffuse[p].rgb - raw_diffuse[p].rgb)
                 + saturate(specular[p].rgb) * (clean_specular[p].rgb - raw_specular[p].rgb);
    float correction = luma(delta);
    if (!(correction * residual > 0.0 && abs(correction) < 0.5 * mean))
        return 1.0;
    return 1.0 + sign(correction) * min(abs(correction), 0.65 * abs(residual)) / y;
}

[RootSignature(ROOT)]
[numthreads(8, 8, 1)]
void compose(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= size))
        return;
    float4 c = hdr[id.xy];
    float k = gain(int2(id.xy), c.rgb);
    if (k != 1.0)
        c.rgb = min(c.rgb * k, 65504.0);
    result[id.xy] = c;
}
