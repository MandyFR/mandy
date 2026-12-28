// 422b8982321f5205, compute: four successive levels of minimum depth.
cbuffer Roots : register(b0, space0) { float4 c[3]; }
SamplerState nearest : register(s0, space0);
Texture2D<float4> depth : register(t0, space2);
RWTexture2D<float4> level1 : register(u1, space2);
RWTexture2D<float4> level2 : register(u3, space2);
RWTexture2D<float4> level3 : register(u0, space2);
RWTexture2D<float4> level4 : register(u2, space2);
groupshared float bottom;

float sampleDepth(float x, float y) {
    return depth.SampleLevel(nearest, float2(x, y), 0).x;
}

[WaveSize(32)]
[numthreads(64, 1, 1)]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID) {
    // Exactly two waves. The one containing thread zero takes the first four rows.
    const uint lane = WaveGetLaneIndex();
    const bool top = WaveActiveAnyTrue(tid == 0);
    const uint2 p = group.xy * 8 + uint2(lane & 7, (lane >> 3) + (top ? 0 : 4));
    const float2 uv = c[1].zw * (float2)p;
    const float4 x = mad(float4(0.5, 1.5, 2.5, 3.5), c[2].x, uv.x);
    const float3 y = mad(float3(0.5, 1.5, 2.5), c[2].y, uv.y);

    // The third row alone has a fourth tap. Keep the original reduction order.
    float d = sampleDepth(x.x, y.x);
    d = min(d, sampleDepth(x.y, y.x));
    d = min(d, sampleDepth(x.z, y.x));
    d = min(d, sampleDepth(x.x, y.y));
    d = min(d, sampleDepth(x.y, y.y));
    d = min(d, sampleDepth(x.z, y.y));
    d = min(d, sampleDepth(x.x, y.z));
    d = min(d, sampleDepth(x.y, y.z));
    d = min(d, sampleDepth(x.z, y.z));
    d = min(d, sampleDepth(x.w, y.z));
    level1[p] = d;

    d = min(d, WaveReadLaneAt(d, lane ^ 8));
    d = min(d, QuadReadAcrossX(d));
    if ((lane & 9) == 0) level2[p >> 1] = d;
    d = min(d, WaveReadLaneAt(d, lane ^ 16));
    d = min(d, QuadReadAcrossY(d));
    if ((lane & 27) == 0) level3[p >> 2] = d;
    d = min(d, WaveReadLaneAt(d, lane ^ 4));

    if (!top && lane == 0) bottom = d;
    GroupMemoryBarrierWithGroupSync();
    if (top && lane == 0) level4[group.xy] = min(bottom, d);
}
