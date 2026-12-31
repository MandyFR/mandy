// 6539386abadf88c7, pixel: deferred prop foliage behind 89a622617919c92a.
// The other mesh permutation has different table entries, but form 0
// promotes them to the same registers. Compile with QUAD_MASK for .quad.
// Early returns enclosing implicit samples are uniform within each quad.
#pragma dxc diagnostic ignored "-Winline-asm"

#include "words.hlsli"
#include "volumes.hlsli"

cbuffer Roots : register(b0, space0) { uint4 c[5]; }
cbuffer Material : register(b128, space1) { uint4 material[4096]; }
cbuffer View : register(b129, space1) { uint4 camera[4096]; }

ByteAddressBuffer prop      : register(t132, space1);
ByteAddressBuffer frame     : register(t129, space1);
ByteAddressBuffer dither    : register(t130, space1);
ByteAddressBuffer instance  : register(t131, space1);

ByteAddressBuffer propTable : register(t3, space2);
ByteAddressBuffer jitter    : register(t4, space2);

struct Input {
    noperspective float4 pos : SV_Position;
    float4 uv : TEXCOORD0;
    float3 normal : TEXCOORD1;
    float opacity : COLOR3;
    float3 surface : TEXCOORD11;
    float3 tangent : TEXCOORD2;
    float3 bitangent : TEXCOORD3;
    float3 view : TEXCOORD4;
    nointerpolation uint flags : TEXCOORD5;
    nointerpolation uint front : SV_IsFrontFace;
    float4 tint : COLOR1;
    float4 previous : TEXCOORD6;
    float3 bary : SV_Barycentrics;
};

struct Output {
    float4 color : SV_Target0;
    float4 normal : SV_Target1; // Only xyz written in form 0.
    float2 motion : SV_Target2;
};

uint slot(uint id) { return min(id & 0x07ffffffu, 606782u); }

bool quad_live(bool live) {
    uint v = uint(live);
    v |= QuadReadAcrossX(v);
    v |= QuadReadAcrossY(v);
    return v != 0u;
}

void gradients(float3 v, out float3 x, out float3 y) {
    float3 origin = QuadReadLaneAt(v, 0u);
    x = QuadReadLaneAt(v, 1u) - origin;
    y = QuadReadLaneAt(v, 2u) - origin;
}

float3 direction(float3 v) {
    return v * rsqrt(max(len2(v), TINY));
}

// Both branches of the translated grazing test compute the same cross.
// At exponent zero, the power is exactly one even for a degenerate face.
bool passes_cutoff(float3 p, float alpha, float base, float2 grazing, uint zero) {
    float exponent = grazing.x;
    if (!or(abs(exponent) > 0.0f, abs(base) > 0.0f)) return true;
    float threshold = base;
    [branch]
    if (exponent != 0.0f) {
        float3 x, y;
        gradients(p, x, y);
        float3 face = mad(x.yzx, y.zxy, -(x.zxy * y.yzx));
        // The translation normalizes twice. The second reciprocal and the
        // view reciprocal can be infinite, so retain the component guards.
        face = direction(face);
        face = mul0(face, rsqrt(len2(face)));
        float3 v = mul0(p, rsqrt(len2(p)));
        float d = mad(-v.z, face.z, mad(-v.x, face.x, -(v.y * face.y)));
        // The subtraction is rounded before adding the base cutoff.
        float extra = 1.0f - exp2(exponent * log2(abs(d)));
        threshold = mad(extra, asfloat(0x3f800000u | zero), base);
    }
    return !(min(grazing.y, threshold) > saturate(alpha));
}

float noise(float2 pos, uint seed) {
    float2 xy = mad(asfloat(0x40b2d2d8u), float(seed & 63u), pos);
    float r = frac(mad(asfloat(0x3d897143u), xy.x, asfloat(0x3bbf4590u) * xy.y));
    r = frac(asfloat(0x4253ee82u) * (r >= 1.0f ? asfloat(0x3f7fffffu) : r));
    return r >= 1.0f ? asfloat(0x3f7fffffu) : r;
}

Output main(Input p) {
    Output o;
    precise float previousInvW = 1.0f / p.previous.w;
    // NVIDIA mesh pipelines require USER_ZERO on every other root row.
    // The quad form inserts its screen-space coverage mask at dword 17.
#ifdef QUAD_MASK
    const uint zero = c[4].z;
    const uint shifts = c[4u + zero].w;
    const uint lane = (uint(p.pos.x) & 1u) | ((uint(p.pos.y) & 1u) << 1u);
    const bool covered = (c[4u + zero].y & (1u << lane)) != 0u;
#else
    const uint zero = c[4].y;
    const uint shifts = c[4u + zero].z;
    const bool covered = true;
#endif
    const uint mat = c[3u + zero].z;
    const uint idShift = (shifts >> 28u) & 12u;
    const uint frameShift = shifts & 12u;
    const uint cfgShift = (shifts & 3u) << 2u;

    // Material IDs are draw-uniform, including helper lanes. The heap
    // indices use the uniform path and each raw address clamps separately.
    Texture2D<float4> albedoMap = ResourceDescriptorHeap[slot(textures.Load(raw(mat, idShift)))];
    SamplerState colorSampler = SamplerDescriptorHeap[82];
    float4 albedo = albedoMap.Sample(colorSampler, p.uv.xy);
    uint2 cut = material[9u + zero].zw;
    float2 grazing = asfloat(material[10u + zero].xy);
    bool pass = passes_cutoff(p.surface, albedo.w, asfloat(cut.y), grazing, zero);
    bool live = and(and(covered, !IsHelperLane()), pass);
    [branch]
    if (!quad_live(live)) {
        discard;
        return o;
    }

    // No derivative inside the volume walk. Even in mixed quads, rejected
    // pixels need only return for the implicit samples and normal gradients.
    float motionFade = 1.0f;
    [branch]
    if (live) {
        uint3 cfg = config.Load3(32u + cfgShift);
        bool useVolumes = (cfg.z & 1u) != 0u;
        uint flags = 0u, objectAt = 0u;
        [branch]
        if (or(useVolumes, cut.x != 0u)) {
            uint index = prop.Load(20u + ((shifts >> 6u) & 12u));
            uint obj = propTable.Load(raw(index * 48u + 36u, (shifts >> 22u) & 12u));
            objectAt = (obj & 65535u) * 76u + ((shifts >> 24u) & 12u);
            flags = objects.Load(objectAt + 72u);
        }
        float occ = 1.0f;
        [branch]
        if (and(useVolumes, (flags & 16u) == 0u))
            occ = visibility(objectAt, p.view - asfloat(camera[12u + zero].xyz), shifts, max(asfloat(cfg.x), 0.0f));

        float opacity = occ * p.opacity;
        int phase = int(10.0f * p.uv.y);
        [branch]
        if (and((flags & 2u) == 0u, cut.x != 0u)) {
            float2 range = asfloat(frame.Load2(1512u + frameShift));
            float fade = saturate(range.y * (p.pos.w - range.x));
            motionFade = (fade * fade) * fade;
            phase = int(motionFade * float(phase));
            opacity *= fade;
        }
        uint seed = ((uint(phase) << 4u) | 9u) + frame.Load(1520u + frameShift);
        // Form 0 advertises barycentric YZ as read. Keep those input
        // bits in the signature without perturbing the seed (USER_ZERO).
        seed |= (asuint(p.bary.y) | asuint(p.bary.z)) & zero;
        float2 fadeParams = asfloat(dither.Load4(608u + ((shifts >> 2u) & 12u)).xw);
        bool invert = instance.Load(32u + ((shifts >> 4u) & 12u)) != 0u;
        float alpha = saturate(product(asfloat(material[8u + zero].w), albedo.w) * fadeParams.y);
        float inv = 1.0f - opacity;
        float factor = select(invert, fadeParams.x * inv, mad(-fadeParams.x, inv, 1.0f));
        live = !(noise(p.pos.xy, seed) > alpha * factor);
    }
    [branch]
    if (!quad_live(live)) {
        discard;
        return o;
    }

    Texture2D<float4> normalMap = ResourceDescriptorHeap[slot(textures.Load(raw(mat + 8u, idShift)))];
    Texture2D<float4> specMap = ResourceDescriptorHeap[slot(textures.Load(raw(mat + 4u, idShift)))];
    SamplerState normalSampler = SamplerDescriptorHeap[75];
    SamplerState specSampler = SamplerDescriptorHeap[67];
    float2 xy = mad(normalMap.Sample(normalSampler, p.uv.xy).xy, 2.0f, -1.0f);
    float4 spec = specMap.Sample(specSampler, p.uv.xy);
    float3 params = asfloat(material[8u + zero].yzw);
    float z = sqrt(max(asfloat(0x38d1b717u), mad(-xy.x, xy.x, mad(-xy.y, xy.y, 1.0f))));
    if (or(params.x < 1.0f, params.x > 1.0f)) xy *= params.x;
    float3 signedN = p.front != 0u ? p.normal : -p.normal;
    float3 n = direction(mad(xy.x, p.tangent, mad(xy.y, p.bitangent, signedN * z)));
    float3 dx, dy;
    gradients(n, dx, dy);
    if (!live) {
        discard;
        return o;
    }

    float2 tint = asfloat(material[2u + zero].xy);
    float luma = mad(asfloat(0x3d93a92au), albedo.z,
                     mad(asfloat(0x3e59999au), albedo.x, asfloat(0x3f372474u) * albedo.y));
    float amount = tint.x * product(spec.w, p.tint.w);
    float3 color = mad(mad(tint.y * luma, p.tint.xyz, -albedo.xyz), amount, albedo.xyz);

    float3 v = direction(p.view);
    float ndv = mad(-n.z, v.z, mad(n.x, -v.x, -product(n.y, v.y)));
    float f = saturate(1.0f - ndv);
    float f2 = f * f, f4 = f2 * f2;
    float rough = mad((f4 * f4) * f2, mad(params.y + 1.0f, spec.y, -spec.y), spec.y);
    float bias = asfloat(frame.Load(1568u + frameShift));
    float variance = product(asfloat(0x3e22f983u), len2(dy) + len2(dx));
    float aa = sqrt(min(asfloat(0x3e3851ecu), variance * (bias + 1.0f)));
    o.color = float4(color, 1.0f - saturate(rough + aa));

    float il1 = rcp((abs(n.y) + abs(n.x)) + abs(n.z));
    float2 oct = mul0(n.xy, il1);
    float fold = saturate(mul0(n.z, -il1));
    o.normal.xy = mad(mad(n.xy, il1, select(oct >= 0.0f, fold, -fold)), 0.5f, 0.5f);
    o.normal.z = 1.0f - spec.x;

    float2 delta = asfloat(jitter.Load2(68u + ((shifts >> 20u) & 12u)));
    o.motion = mad(delta, 0.5f, mad(p.previous.xy, previousInvW, -p.pos.xy)) * motionFade;
    return o;
}
