// panes.hlsl - the panes of glass in front of the scene as the title's rays met them, kept for the guides (glass.hlsl):
// the title's word of the surface (its normal in 24 bits, five of its roughness above) and how far the pane's ray went.
// Behind common.hlsl.

cbuffer Set : register(b0)
{
    uint2 size;
    uint screen_at;
};
Texture2D<uint2> t_pane : register(t0);
Texture2D<float> t_depth : register(t1);  // the scene's: the larger is the nearer
Texture2D<float4> t_went : register(t2);
RWTexture2D<uint> o_pane : register(u0);
RWTexture2D<float> o_went : register(u1);

[RootSignature(ROOT)]
[numthreads(8, 8, 1)]
void panes(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= size) || !of_the_scene(size, screen_at))
        return;
    uint2 pane = t_pane[id.xy];
    float depth = asfloat(pane.y);
    bool there = (pane.x & 0xffffffu) != 0u && depth > 0.0 && depth <= 1.0 && depth >= t_depth[id.xy] * 0.999;
    o_pane[id.xy] = there ? pane.x : 0u;
    o_went[id.xy] = there ? ray_went(t_went[id.xy].x) : 0.0;
}
