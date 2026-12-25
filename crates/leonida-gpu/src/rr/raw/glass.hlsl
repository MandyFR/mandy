// glass.hlsl - the panes kept by panes.hlsl over the guides of Ray Reconstruction, which hold what stands behind them:
// it takes a reflection on a window for noise on the seat behind. Behind common.hlsl and the decode pass's constants
// and functions (crate::rr::decode::shared).

Texture2D<uint> t_pane : register(t0);
Texture2D<float> t_went : register(t1);
Texture2D<float2> t_vectors : register(t2);
RWTexture2D<float4> o_albedo : register(u0);
RWTexture2D<float4> o_normal_roughness : register(u1);
RWTexture2D<float4> o_specular : register(u2);
RWTexture2D<float> o_hit : register(u3);
RWTexture2D<float2> o_vectors : register(u4);

[RootSignature(ROOT)]
[numthreads(8, 8, 1)]
void glass(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= size))
        return;
    uint pane = t_pane[id.xy];
    if ((pane & 0xffffffu) == 0u)
        return;
    float3 normal = unpack_normal(float3(pane & 0xffu, (pane >> 8) & 0xffu, (pane >> 16) & 0xffu) / 255.0);
    float roughness = float((pane >> 24) & 31u) / 31.0;
    float2 ndc = ((float2(id.xy) + 0.5) / float2(size) * 2.0 - 1.0) * float2(1.0, -1.0);
    float3 to_eye = normalize(back.xyz - ndc.x / right_sx.w * right_sx.xyz - ndc.y / up_sy.w * up_sy.xyz);
    float3 specular = saturate(environment_brdf(float3(0.04, 0.04, 0.04), roughness, saturate(abs(dot(normal, to_eye)))));
    // The more of the picture is the reflection, the less of the colour behind is asked for in it.
    float shows = saturate(max(specular.r, max(specular.g, specular.b)) * 2.5 + 0.35 * (1.0 - roughness));
    float4 behind = o_albedo[id.xy];
    o_albedo[id.xy] = float4(behind.rgb * (1.0 - shows), behind.a);
    o_normal_roughness[id.xy] = float4(normal, roughness);
    o_specular[id.xy] = float4(specular, 1.0);
    o_hit[id.xy] = t_went[id.xy];
    // (The motion of an image is made of the guides: of the surface behind the pane by now.)
    o_vectors[id.xy] = t_vectors[id.xy];
}
