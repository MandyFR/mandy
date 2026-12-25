// light.hlsl - the samples of the water's or the glass's reflections over what the title gathered of them, for the
// pixels a ray was sent for. Behind common.hlsl.

cbuffer Set : register(b0)
{
    uint2 size;
    uint screen_at;
    uint outputs;
};
Texture2D<float4> t_samples : register(t0);
Texture2D<uint> t_words : register(t1);  // the title's word for each pixel's ray, all ones where there is none
RWTexture2D<uint> o_packed : register(u0);
RWTexture2D<float4> o_plain : register(u1);

[RootSignature(ROOT)]
[numthreads(8, 8, 1)]
void light(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= size) || !of_the_scene(size, screen_at))
        return;
    if (t_words[id.xy] == 0xffffffffu)
        return;
    float3 sent = t_samples[id.xy].rgb;
    // What is no number goes, and a bright sky stays: it is brighter than any lamp.
    if (!all(sent > -65000.0 && sent <= 65504.0))
        sent = 0.0;
    if (keeps_it_packed())
    {
        if (outputs & PACKED)
            o_packed[id.xy] = packed_light(sent);
    }
    else if (outputs & PLAIN)
        o_plain[id.xy] = float4(max(sent, 0.0), 0.0);
}
