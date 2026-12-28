// 6800ca4531a415e8, pixel. Average four alpha taps in the compressed range.
cbuffer Roots : register(b0) { uint4 root[3]; }
cbuffer Filter : register(b128, space1) { float4 params[4096]; }
SamplerState filterSampler : register(s0);
Texture2D<float4> source : register(t0, space2);

#ifndef QUAD_MASK
[earlydepthstencil]
#endif
float4 main(float4 position : SV_Position, float2 uv : TEXCOORD0) : SV_Target0
{
#ifdef QUAD_MASK
    const uint zero = root[2].z;
    const uint lane = (uint(position.x) & 1u) | ((uint(position.y) & 1u) << 1);
    clip(select((root[2 + zero].y & (1u << lane)) == 0, -1.0f, 1.0f));
#else
    const uint zero = root[2].y;
#endif

    const float2 stepUV = params[3 + zero].zw;
    const float2 lo = mad(-0.5, stepUV, uv);
    const float2 hi = mad( 0.5, stepUV, uv);
    const float4 a = float4(source.SampleLevel(filterSampler, lo, 0).a,
                            source.SampleLevel(filterSampler, float2(hi.x, lo.y), 0).a,
                            source.SampleLevel(filterSampler, float2(lo.x, hi.y), 0).a,
                            source.SampleLevel(filterSampler, hi, 0).a);

    // Keep the original accumulation order, zero guards and final inverse.
    precise float4 weight = rcp(1.0 + a);
    precise float sum = a.x == 0 ? 0 : a.x * weight.x;
    sum = mad(a.y, weight.y, sum);
    sum = mad(a.z, weight.z, sum);
    sum = mad(a.w, weight.w, sum);
    precise float mean = sum * 0.25;
    precise float result = select(mean == 0, 0.0, mean * rcp(mad(-0.25, sum, 1.0)));
    return result.xxxx;
}
