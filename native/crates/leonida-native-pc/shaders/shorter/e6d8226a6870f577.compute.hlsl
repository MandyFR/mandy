// 2x2 luminance-weighted downsample. The dispatch ID already includes the 8x8 tile offset.
// LEONIDA_NATIVE_E6D8226A selects this swap independently of the other bloom stages.
cbuffer UserData : register(b0) { uint4 ud[2]; }
ByteAddressBuffer exposure : register(t128, space1);
ByteAddressBuffer view : register(t129, space1);
Texture2D<float4> scene : register(t0, space2);
Texture2D<float4> strength : register(t1, space2);
RWTexture2D<float4> result : register(u0, space2);

float weight(float3 c, float amount)
{
    // Keep the exposure multiply before the green coefficient.
    float rg = mad(0.2125f, c.r, mad(0.7154f, c.g, -0.0f));
    return 1.0f / mad(mad(0.0721f, c.b, rg), amount, 1.0f);
}

float3 scale(float3 c, float w)
{
    // The source's legacy product checks only the colour operand.
    return select(c == 0.0f, 0.0f, c * w);
}

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint shifts = ud[1].z;
    float2 gain = exposure.Load<float2>((shifts & 3u) << 2);
    uint2 edge = uint2(view.Load<float2>(68u + (shifts & 12u)) - 1.0f);
    float amount = strength.Load(0).x;
    uint2 lo = min(edge, id.xy * 2);
    uint2 hi = min(edge, id.xy * 2 + 1);
    float3 a = gain.x * scene.Load(int3(lo, 0)).rgb;
    float3 b = gain.x * scene.Load(int3(hi.x, lo.y, 0)).rgb;
    float3 c = gain.x * scene.Load(int3(lo.x, hi.y, 0)).rgb;
    float3 d = gain.x * scene.Load(int3(hi, 0)).rgb;
    float wa = weight(a, amount), wb = weight(b, amount);
    float wc = weight(c, amount), wd = weight(d, amount);
    float3 sum = mad(b, wb, scale(a, wa));
    sum = mad(c, wc, sum);
    sum = mad(d, wd, sum);
    // Preserve the left fold through both adds. DXC may rebalance a plain sum.
    float total = mad(-wd, -1.0f, mad(-wc, -1.0f, wb + wa));
    float3 colour = select(total > 0.0f, scale(sum, 1.0f / total), sum);
    float3 out_colour = gain.y * colour;
    out_colour = all(isfinite(out_colour)) ? clamp(out_colour, 0.0f, 65504.0f) : 0.0f;
    result[id.xy] = float4(out_colour, 0.0f);
}
