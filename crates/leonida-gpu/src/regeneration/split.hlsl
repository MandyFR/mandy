// The picture taken apart for AMD's denoiser: signed linear depth, motion with its change of depth, normals as it
// packs them, and the light of the surfaces without their colours. From another port of the title (GPL-3.0-or-later).
#define ROOT "RootConstants(num32BitConstants=9, b0), DescriptorTable(SRV(t0, numDescriptors=8), UAV(u0, numDescriptors=5))"

cbuffer Frame : register(b0)
{
    uint2 size;
    float proj_a;          // clip z = proj_a * view z + proj_b, clip w = -view z
    float proj_b;
    float2 motion_scale;   // the title's motion vectors to shares of the picture
    float2 jitter_delta;   // pixels
    uint reuse;            // the frame before is this one's history
};
Texture2D<float4> hdr : register(t0);
Texture2D<float> depth : register(t1);
Texture2D<float2> motion : register(t2);
Texture2D<float4> diffuse : register(t3);
Texture2D<float4> specular : register(t4);
Texture2D<float4> normal_roughness : register(t5);
Texture2D<float> depth_before : register(t6);
Texture2D<float4> albedo_target : register(t7);  // the title's own: what kind of surface it is, in its alpha
RWTexture2D<float> o_depth : register(u0);
RWTexture2D<float4> o_velocity : register(u1);
RWTexture2D<float4> o_diffuse : register(u2);
RWTexture2D<float4> o_specular : register(u3);
RWTexture2D<float4> o_normal : register(u4);

// As AMD's guide packs a normal, but for the axes: its sign(0) is 0, which folds them onto another one.
float2 octahedral(float3 n)
{
    float whole = abs(n.x) + abs(n.y) + abs(n.z);
    n = whole > 0.0 ? n / whole : float3(0.0, 0.0, 1.0);
    float2 k = float2(n.x >= 0.0 ? 1.0 : -1.0, n.y >= 0.0 ? 1.0 : -1.0);
    float2 e = n.z < 0.0 ? (1.0 - abs(n.yx)) * k : n.xy;
    return e * 0.5 + 0.5;
}

[RootSignature(ROOT)]
[numthreads(8, 8, 1)]
void split(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= size))
        return;
    int2 p = int2(id.xy);
    float z = -proj_b / (depth[p] + proj_a);
    float2 v = motion[p] * motion_scale;
    // (Depth 0 is the sky: outside the bounds, where the denoiser changes nothing.)
    bool valid = depth[p] > 0.0 && z < 0.0 && z > -1e7 && all(abs(v) <= 1.0);
    float2 q = p + v * size + jitter_delta;
    float dz = 0.0;
    bool follows = false;
    if (valid && reuse != 0 && all(q >= 0.0) && all(q < float2(size) - 0.5))
    {
        float before = depth_before[int2(floor(q + 0.5))];
        follows = abs(before - z) < 0.02 * abs(z);
        if (follows)
            dz = before - z;
    }
    o_depth[p] = valid ? z : 0.0;
    o_velocity[p] = float4(valid ? v : float2(0.0, 0.0), dz, follows ? 1.0 : 0.0);

    float4 n = normal_roughness[p];
    uint model = uint(albedo_target[p].a * 255.0 + 0.5) & 31u;
    uint material = (model == 21u || model == 22u) ? 1u : (n.w < 0.2 ? 2u : 0u);
    o_normal[p] = float4(octahedral(n.xyz), n.w, material / 3.0);

    float3 d = saturate(diffuse[p].rgb);
    float3 s = saturate(specular[p].rgb);
    float3 c = hdr[p].rgb;
    float3 light = valid && all(c >= 0.0) && all(c < 65504.0) ? c / max(d * d + s * s, 0.0025) : float3(0.0, 0.0, 0.0);
    o_diffuse[p] = float4(min(d * light, 65504.0), 0.0);
    o_specular[p] = float4(min(s * light, 65504.0), 0.0);
}
