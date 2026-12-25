// rays.hlsl - how far the rays of a layer of the title's reflections went, for the hit distance of Ray Reconstruction:
// a texel for every pixel, zero where no ray was sent. Behind common.hlsl.

cbuffer Set : register(b0)
{
    uint2 size;  // of the frame Ray Reconstruction is given
    uint screen_at;
};
Texture2D<float4> t_went : register(t0);
RWTexture2D<float> o_went : register(u0);

[RootSignature(ROOT)]
[numthreads(8, 8, 1)]
void rays(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= size) || !of_the_scene(size, screen_at))
        return;
    o_went[id.xy] = ray_went(t_went[id.xy].x);
}
