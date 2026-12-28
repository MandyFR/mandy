// e535cfd7baac93b8, compute: dilate a mask and update the reprojected history.
cbuffer Params : register(b128, space1) { float4 k[4096]; }
SamplerState nearest : register(s0, space0);
SamplerState flagsSampler : register(s1, space0);
Texture2D<float4> mask : register(t0, space2);
Texture2D<float4> flags : register(t1, space2);
Texture2D<float4> motion : register(t2, space2);
Texture2D<float4> coverage : register(t3, space2);
Texture2D<float4> history : register(t4, space2);
RWTexture2D<float4> masksOut : register(u0, space2);
RWTexture2D<float4> historyOut : register(u1, space2);

// One writer per word. Round through half once on the way in, before the nine readers.
groupshared float tile[100];
void stage(uint i, uint2 origin) {
    const uint y = (i * 103) >> 10; // floor(i / 10) for 0..99
    const uint2 p = origin + uint2(i - 10 * y, y) - 1;
    tile[i] = f16tof32(f32tof16(mask.Load(int3(p, 0)).x));
}

// Count bits 5 and 6 in separate four-bit fields. The weights in quarters total 14.
uint counters(float a) {
    const uint b = (uint)(255 * a);
    return (b & 32) | ((b & 64) << 3);
}

[WaveSize(32)]
[numthreads(64, 1, 1)]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID) {
    const uint2 origin = group.xy * 8, local = uint2(tid & 7, tid >> 3);
    const uint2 p = origin + local;
    stage(tid, origin);
    if (tid < 36) stage(tid + 64, origin);

    const float2 stepUV = k[0].zw, uv = stepUV * ((float2)p + 0.5);
    const float2 v = motion.Load(int3(p, 0)).xy;
    const float4 c = coverage.GatherRed(nearest, uv);
    const float4 a = flags.GatherAlpha(flagsSampler, mad(-0.5, stepUV, uv));
    const float3 b = flags.GatherAlpha(flagsSampler, mad(stepUV, 0.5, uv)).xyz;
    const float2 prev = mad(stepUV * v, any(abs(v) > 0.01) ? 1.0 : 0.0, uv);
    const float h = history.SampleLevel(nearest, prev, 0).x + 0.333333343;

    GroupMemoryBarrierWithGroupSync();
    const uint i = local.x + 10 * local.y;
    float m = -3.40282347e+38;
    [unroll] for (uint row = 0; row < 3; ++row) {
        m = max(m, tile[i + row * 10]);
        m = max(m, tile[i + row * 10 + 1]);
        m = max(m, tile[i + row * 10 + 2]);
    }
    const float cover = max(max(max(c.x, c.y), c.z), c.w);
    const float keep = 1 - m, value = h * keep;
    const float delta = mad(-h, keep, min(k[10].w, value));
    historyOut[p] = mad(delta, cover, value);

    const uint sides = counters(a.x) + counters(a.z) + counters(b.x) + counters(b.z);
    const uint sum = 4 * counters(a.y) + 2 * sides + counters(b.y) + counters(a.w);
    const uint enabled = asuint(k[5].w);
    const float2 weights = float2((sum >> 5) & 15, sum >> 9) * 0.0714285746;
    masksOut[p] = float4((enabled & 1) ? weights.x : 0, m, cover, (enabled & 2) ? weights.y : 0);
}
