// 68029c67dca01425, compute. Fog opacity at each pixel, either from the
// jittered volume or, for masked pixels, from a uniform density.
// No WaveSize, as in form 0. Keep the explicit MADs, form 0 has them.

cbuffer Roots : register(b0, space0) { uint4 roots[2]; }
cbuffer Frame : register(b128, space1) { uint4 frame[4096]; }
SamplerState volumeFilter : register(s0, space0);
ByteAddressBuffer viewWords : register(t128, space1);
ByteAddressBuffer projection : register(t129, space1);
ByteAddressBuffer slices : register(t130, space1);
Texture2D<float4> depthTex : register(t2, space2);
Texture2D<uint4> maskTex : register(t3, space2);
Texture2D<float4> maskedDepthTex : register(t4, space2);
Buffer<float4> density : register(t0, space2);
Texture3D<float4> volume : register(t1, space2);
RWTexture2D<float4> target : register(u0, space2);

static const uint LOW24 = 0xffffffu;

uint scramble(uint v)
{
    return mad(12616645u, v & LOW24, 1013904223u);
}

// Two values in -0.5..0.5 from three 24-bit words.
float2 jitter(uint2 cell, uint seed)
{
    uint x = scramble(cell.x);
    uint y = scramble(cell.y);
    uint z = scramble(seed);
    x = mad(y & LOW24, z & LOW24, x);
    y = mad(x & LOW24, z & LOW24, y);
    z = mad(x & LOW24, y & LOW24, z);
    x ^= x >> 12;
    y ^= y >> 12;
    z ^= z >> 12;
    // Only the low 24 bits of these two are used. They do not depend on the
    // high bits of a factor, so one mask on each result is enough.
    x = mad(y, z, x) & LOW24;
    y = mad(x, z, y) & LOW24;
    return mad(asfloat(0x33800000u), float2(uint2(x, y)), -0.5);
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint2 pixel = id.xy;
    uint shifts = roots[1].z;
    uint viewShift = (shifts & 3u) * 4u;
    uint projShift = shifts & 12u;

    // Issue every constant read before the first texture result is needed.
    // Reads left inside the volume path wait there on their own.
    uint2 maskLast = viewWords.Load2(900u + viewShift) - 1u;
    uint seed = viewWords.Load(1520u + viewShift);
    float2 slice = asfloat(slices.Load2(592u + ((shifts >> 2) & 12u)));
    float2 nearFar = asfloat(projection.Load2(8u + projShift));
    float4 screen = asfloat(projection.Load4(68u + projShift));

    // One mask texel holds a column of 16 pixels.
    uint maskBits = maskTex.Load(int3(min(maskLast, uint2(pixel.x, pixel.y >> 4)), 0)).x;
    bool masked = ((maskBits >> (pixel.y & 15u)) & 1u) != 0u;
    float depth = depthTex.Load(int3(pixel, 0)).x;

    // The jitter needs no texture, so it fills the wait for the depth.
    float2 uv = screen.zw * (float2(pixel) + 0.5);
    float2 wobble = jitter(uint2(screen.xy * uv), seed);

    float farBias = nearFar.y + 1.0;
    // Form 0 skips the depth when the near term is zero. A branch for that
    // costs every perspective view 3 to 4 percent, so select the zero below.
    float distance = nearFar.x * (1.0 / (farBias - depth));
    [branch]
    if (masked) {
        float other = maskedDepthTex.Load(int3(pixel, 0)).x;
        distance = min(distance, nearFar.x * (1.0 / (farBias - other)));
    }
    distance = nearFar.x == 0.0 ? 0.0 : distance;

    float opacity;
    [branch]
    if (masked && (frame[115].w & 1u) != 0u) {
        float3 c = density[0].xyz;
        float amount = asfloat(0xbfb8aa3bu) * distance * asfloat(frame[121].z) * max(max(c.x, c.y), c.z);
        opacity = 1.0 - exp2(amount);
    } else {
        // 0 * inf is NaN here and saturate makes it 0, so a zero distance
        // needs no test of its own.
        float relative = saturate(distance * (1.0 / asfloat(frame[65].w)));
        float w = slice.x * log2(mad(slice.y, relative, 1.0));
        w = slice.x == 0.0 ? 0.0 : w;

        float2 cellSize = 1.0 / float2(frame[181].xy) * 4.0;
        opacity = volume.SampleLevel(volumeFilter, float3(mad(wobble, cellSize, uv), w), 0.0).x;
    }
    target[pixel] = opacity.xxxx;
}
