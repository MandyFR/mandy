// fd46520032208bed, compute: the grid of the local exposure. A group for each tile of 64 x 64 pixels: the logarithm of every pixel's brightness goes into
// a histogram of 32 bins (two neighbours, by weight), and the tile's column of the grid gets the weighted sum and the weight.
//
// The game has 64 threads with 64 pixels and 32 counters of their own each. What is not done as in the pack's translation:
// - the two ramps of colour (two texels, 24 blends) and the logarithms of the limits, there for every pixel: here what holds for all of the picture is
//   worked out once, the upright ramp once a row and the level one once a column;
// - a thread fetches its eight pixels of a row together;
// - its counters lie so that no two threads share a bank of the group's memory (bin * 65 ^ thread), neither while they count nor when they add up.
// The arithmetic and the order of the sums are the game's.

cbuffer UserData : register(b0, space0) { uint4 ud[2]; };
cbuffer CbGrade  : register(b128, space1) { float4 cb[16]; };   // table 1 entry 4

ByteAddressBuffer   exposureBuf : register(t128, space1);       // table 0 entry 4
Texture2D<float4>   rampTex     : register(t0, space2);         // table 1 entry 0: ramp scales, brightness limits
Texture2D<float4>   sceneTex    : register(t1, space2);         // table 1 entry 1
Texture2D<float4>   blendTex    : register(t2, space2);         // table 1 entry 2
RWTexture3D<float4> gridOut     : register(u0, space2);         // table 1 entry 3
SamplerState        s0          : register(s0, space0);

#define BINS 32
#define THREADS 64
groupshared uint counters[BINS * THREADS];

uint slotOf(uint bin, uint thread) { return (bin * 65) ^ thread; }

static const float EPS = asfloat(0x322bcc77);   // 1e-8

// A product the compiler does not take apart and multiply in another order
float  mul0(float a, float b)   { return mad(a, b, 0.0f); }
float3 mul0(float3 a, float3 b) { return mad(a, b, 0.0f); }

// Weight of the blended picture before its limits, 0 to 1 over the shape's soft edge
float shapeWeight(float dx, float dy)
{
    const float a = mad(cb[3].w, dy, cb[3].z * dx) * cb[1].w;
    const float b = mad(cb[3].y, dy, cb[3].x * dx) * cb[1].z;
    const float q = max(0.0f, cb[4].w * mad(b, b, mad(a, a, -cb[4].x)));
    // The title takes two powers and uses one; the one that counts is taken here
    const bool  inside = 1.0f > q;
    const float p = exp2(select(inside, -10.0f * q, 10.0f * (q - 2.0f)));
    const float r = select(inside, 1.0f - p, asfloat(0x3f7f8034) + select(0.0f < q - 1.0f, p, 0.0f));
    return cb[2].w * r;
}

[numthreads(THREADS, 1, 1)]
void main(uint3 gid : SV_GroupID, uint thread : SV_GroupIndex)
{
    uint i, k;
    [unroll] for (i = 0; i < BINS; ++i) counters[slotOf(i, thread)] = 0;

    // Ends and middles of the two ramps
    const float3 scaleV = rampTex.Load(int3(2, 0, 0)).xyz;
    const float3 scaleH = rampTex.Load(int3(3, 0, 0)).xyz;
    const float2 limits = rampTex.Load(int3(4, 0, 0)).yz;
    const float  least  = cb[14].x;
    const float3 topV = max(least, mad(cb[8].zzz, scaleV.xxx, cb[5].xyz));
    const float3 endV = max(least, mad(cb[9].xxx, scaleV.zzz, cb[7].xyz));
    const float3 midV = max(least, mad(cb[8].www, scaleV.yyy, cb[6].xyz));
    const float3 topH = max(least, mad(cb[12].www, scaleH.xxx, cb[9].yzw));
    const float3 endH = max(least, mad(cb[13].yyy, scaleH.zzz, cb[11].yzw));
    const float3 midH = max(least, mad(cb[13].xxx, scaleH.yyy, cb[10].yzw));
    const float3 bendV = mad(cb[13].zzz, mad(endV + topV, 0.5f, -midV), midV);
    const float3 bendH = mad(cb[13].www, mad(endH + topH, 0.5f, -midH), midH);
    const float3 upV = bendV - topV, downV = endV - bendV;
    const float3 upH = bendH - topH, downH = endH - bendH;

    const float logMin   = log2(EPS + limits.x);
    const float logMax   = log2(EPS + limits.y);
    const float perRange = 1.0f / max(EPS, logMax - logMin);
    const float exposure = asfloat(exposureBuf.Load((ud[1].z & 3) << 2));

    const bool  blends = asuint(cb[0].x) != 0;
    const bool  shaped = asuint(cb[2].w) != 0;
    const uint2 size   = asuint(cb[15].zw);
    const uint2 first  = uint2(gid.x * 64 + (thread & 7), gid.y * 64 + (thread >> 3));

    // The horizontal ramp at this thread's eight columns
    float  u[8];
    float3 rampH[8];
    [unroll] for (k = 0; k < 8; ++k)
    {
        const float fx = 0.5f + (float)(first.x + k * 8);
        const float near = saturate(mad(cb[15].x, fx, -cb[11].x));
        u[k] = mul0(cb[15].x, fx);
        const float  t1 = saturate(saturate(cb[12].y * near) - cb[12].x);
        const float  t0 = saturate(cb[10].x + saturate(cb[12].z * u[k]));
        const float3 lo = mad(upH, t0, topH);
        const float3 hi = mad(downH, t1, bendH);
        rampH[k] = mad(hi - lo, u[k], lo);
    }

    for (uint row = 0; row < 64; row += 8)
    {
        const uint y = first.y + row;
        if (size.y > y)
        {
            const float  fy = 0.5f + (float)y;
            const float  v  = mul0(cb[15].y, fy);
            const float  dy = mad(cb[15].y, fy, -cb[1].y);
            const float  t1 = saturate(saturate(cb[8].x * saturate(mad(cb[15].y, fy, -cb[6].w))) - cb[7].w);
            const float  t0 = saturate(cb[5].w + saturate(cb[8].y * v));
            const float3 lo = mad(upV, t0, topV);
            const float3 hi = mad(downV, t1, bendV);
            const float3 rampV = mad(hi - lo, v, lo);

            float3 colour[8];
            [unroll] for (k = 0; k < 8; ++k)
                colour[k] = sceneTex.SampleLevel(s0, float2(u[k], v), 0.0f).rgb;
            [unroll] for (k = 0; k < 8; ++k)
                colour[k] = mul0(rampV, colour[k]) * rampH[k];
            [branch] if (blends)
            {
                float3 other[8];
                float  shape[8] = { 0, 0, 0, 0, 0, 0, 0, 0 };
                [unroll] for (k = 0; k < 8; ++k)
                    other[k] = blendTex.SampleLevel(s0, float2(u[k], v), 0.0f).rgb;
                [branch] if (shaped)
                {
                    [unroll] for (k = 0; k < 8; ++k)
                        shape[k] = saturate(shapeWeight(u[k] - cb[1].x, dy));
                }
                [unroll] for (k = 0; k < 8; ++k)
                    colour[k] = mad(other[k] - colour[k], saturate(mad(shape[k], cb[0].y, cb[0].x)), colour[k]);
            }

            [unroll] for (k = 0; k < 8; ++k)
            {
                const float3 lit = mul0(exposure, colour[k]);
                const float lum = mad(asfloat(0x3d93a92a), lit.b, mad(asfloat(0x3e59999a), lit.r, asfloat(0x3f372474) * lit.g));
                const float place = perRange * (log2(EPS + min(max(limits.x, lum), limits.y)) - logMin);
                const float at = 31.0f * saturate(place);
                const float next = frac(at), here = 1.0f - next;
                const float sum = 512.0f * place;
                // Bin 31 has no neighbour; its next is 0 then, and goes to bin 31 too: a slot past it is
                // another thread's, which may still be clearing it.
                const uint bin = (uint)at;
                if (size.x > first.x + k * 8)
                {
                    InterlockedAdd(counters[slotOf(bin, thread)], ((uint)(sum * here) << 16) | (uint)(512.0f * here));
                    InterlockedAdd(counters[slotOf(min(bin + 1, BINS - 1), thread)], ((uint)(sum * next) << 16) | (uint)(512.0f * next));
                }
            }
        }
    }

    GroupMemoryBarrierWithGroupSync();
    if (thread >= BINS)
        return;

    // Bin `thread` of all 64 histograms, in the title's order (the sums are floats)
    const float range = 1.0f / perRange;
    float weighted = 0.0f, weight = 0.0f;
    for (i = 0; i < THREADS; i += 8)
    {
        uint part[8];
        [unroll] for (k = 0; k < 8; ++k)
            part[k] = counters[slotOf(thread, i + k)];
        [unroll] for (k = 0; k < 8; ++k)
        {
            const float n = (1.0f / 512.0f) * (float)(part[k] & 0xffff);
            const float s = (1.0f / 512.0f) * (float)(part[k] >> 16);
            const float low = select(n == 0.0f, 0.0f, n * logMin);
            weighted = mad(mad(low, perRange, s), range, weighted);
            weight += n;
        }
    }
    gridOut[uint3(gid.xy, thread)] = float4(weighted, weight, weighted, weighted);
}
