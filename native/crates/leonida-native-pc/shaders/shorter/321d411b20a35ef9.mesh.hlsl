
// Meshlet decoding, vegetation deformation and triangle export. Numbered values follow form 0.

cbuffer CB0 : register(b0, space0) { uint4 root[5]; };
SamplerState smp0 : register(s0, space0);
ByteAddressBuffer descriptors : register(t252, space1);
ByteAddressBuffer vertexData : register(t3, space1);
ByteAddressBuffer windData : register(t128, space1);
Texture1D<float4> tex3 : register(t3, space2);
Texture3D<float4> tex11 : register(t11, space2);
Texture3D<float4> tex5 : register(t5, space2);
Texture3D<float4> tex6 : register(t6, space2);
Texture3D<float4> tex9 : register(t9, space2);
Texture3D<float4> tex8 : register(t8, space2);
Texture2D<float4> tex10 : register(t10, space2);
Texture2D<float4> tex7 : register(t7, space2);
ByteAddressBuffer gusts : register(t1, space2);
Texture2D<float4> tex4 : register(t4, space2);
ByteAddressBuffer volumes : register(t0, space2);
Texture2D<float4> tex2 : register(t2, space2);

// Three bits select one of eight wind profiles. Pack the four curves by profile.
static const uint4 windProfiles[8] = {
    uint4(0x3e633333u, 0x3f41080bu, 0x3ee33333u, 0x4041080bu),
    uint4(0x3eaa4a8cu, 0x3ecc3fc4u, 0x3f2a4a8cu, 0x3fcc3fc4u),
    uint4(0x3ebfc7c5u, 0x3e0488c6u, 0x3f3fc7c5u, 0x3f0488c6u),
    uint4(0x3ebac92au, 0x3cc955b4u, 0x3f3ac92au, 0x3dc955b4u),
    uint4(0x3e99999au, 0x00000000u, 0x3f19999au, 0x00000000u),
    uint4(0x3e6147aeu, 0xbc23d70au, 0x3ee147aeu, 0xbd23d70au),
    uint4(0x3df5c28fu, 0xbca3d70au, 0x3e75c28fu, 0x3da3d70au),
    uint4(0x00000000u, 0x00000000u, 0x00000000u, 0x00000000u),
};

uint byteSize(ByteAddressBuffer data)
{
    uint bytes;
    data.GetDimensions(bytes);
    return bytes;
}

uint2 textureSize(Texture2D<float4> data)
{
    uint w, h, levels;
    data.GetDimensions(0, w, h, levels);
    return uint2(w, h);
}

// Both deformation evaluations use the same record layouts. The two lists
// are capped at 256 entries, so even 255 * 144 + 143 + 12 fits a raw offset.
// Keep ties in record order when choosing the largest signed gust vectors.
float3 applyGusts(float3 p, float3 prior, uint shifts, SamplerState state)
{
    uint base = (shifts & 3u) << 2u;
    float4 warp = windData.Load<float4>(base + 184u);
    float3 flow = windData.Load<float3>(base + 200u);
    float3 gains = windData.Load<float3>(base + 212u);
    float3 scale = gains * tex10.SampleLevel(state, flow.z * (p.xy - flow.xy), 0.0f).xyz;
    uint count = min(windData.Load(base + 284u), 256u);
    float3 peaks = 0.0f;
    float3 axis = 0.0f;
    if (count != 0u)
    {
        float3 field = tex7.SampleLevel(state, warp.z * (p.xy - warp.xy), 0.0f).xyz;
        float2 drift = warp.w * mad(field.xy, 2.0f, -1.0f);
        float len2 = mad(field.z, field.z, mad(field.x, field.x, field.y * field.y));
        float3 unit = select(field == 0.0f, 0.0f, rsqrt(len2) * field);
        unit = select(len2 > 0.001f, unit, float3(0, 0, 0));

        [loop] for (uint i = 0u; i < count; ++i)
        {
            uint at = ((shifts >> 26u) & 12u) + i * 60u;
            float4 origin = gusts.Load<float4>(at);
            float4 row0 = gusts.Load<float4>(at + 16u);
            float4 row1 = gusts.Load<float4>(at + 32u);
            float2 factors = gusts.Load<float2>(at + 52u);
            float3 d = p - origin.xyz;
            d.xy += drift;
            float u = mad(row1.w, d.z, mad(row1.y, d.x, row1.z * d.y));
            float v = mad(-row0.y, d.z, -mad(origin.w, d.x, row0.x * d.y));
            float3 gust = (factors.y * scale) * tex4.SampleLevel(state, factors.x * float2(u, v), 0.0f).xyz;
            peaks.xy = max(peaks.xy, gust.xy * unit.xy);
            peaks.z = max(peaks.z, select(gust.z == 0.0f, 0.0f, gust.z * unit.z));
            float3 candidate = float3(row0.zw, row1.x);
            axis = select(abs(candidate) > abs(axis), candidate, axis);
        }
    }
    return mad((peaks.y + peaks.x) + peaks.z, axis, prior);
}

float3 volumeWind(float3 p, float ground, uint count, uint shifts, SamplerState state)
{
    float3 sum = 0.0f;
    [loop] for (uint i = 0u; i < min(count, 256u); ++i)
    {
        uint at = ((shifts >> 28u) & 12u) + i * 144u;
        float4 info = volumes.Load<float4>(at + 128u);
        float3 origin = volumes.Load<float3>(at);
        float2 scale = volumes.Load<float2>(at + 24u);
        float2 uv = float2(scale.x * (p.x - origin.x), mad(-(p.y - origin.y), scale.y, 1.0f));
        Texture2D<float4> field = ResourceDescriptorHeap[min(asuint(info.w) & 0x07ffffffu, 606782u)];
        float3 raw = field.SampleLevel(state, uv, info.y * (p.z - origin.z)).xyz;
        float3 lo = volumes.Load<float3>(at + 64u);
        float3 inv = volumes.Load<float3>(at + 80u);
        float3 start = volumes.Load<float3>(at + 96u);
        float3 span = volumes.Load<float3>(at + 112u);
        float3 d = mad(saturate((raw - lo) * inv), span, start);
        uint mode = asuint(info.z);
        if (mode == 1u || mode == 2u)
        {
            float len2 = mad(d.x, d.x, d.y * d.y);
            if (mode == 2u) len2 = mad(d.z, d.z, len2);
            float invLen = select(0.0001f < len2, rsqrt(len2), 0.0f);
            d.xy = select(d.xy == 0.0f, 0.0f, invLen * d.xy);
            if (mode == 2u) d.z = select(d.z == 0.0f, 0.0f, invLen * d.z);
        }

        // Two vector reads cover all seven consecutive blend coefficients.
        float3 gain = volumes.Load<float3>(at + 36u);
        float4 height = volumes.Load<float4>(at + 48u);
        float above = saturate(((p.z - ground) - height.z) * height.w);
        float below = saturate((height.x + (ground - p.z)) * height.y);
        float weight = info.x * select(1.0f > above, 1.0f, 0.0f);
        float lateral = select(0.0f < above, gain.y * above, gain.x * below);
        sum.xy = mad(lateral * d.xy, weight, sum.xy);
        sum.z = mad((gain.z * d.z) * (1.0f - max(above, below)), weight, sum.z);
    }
    return sum;
}

// Reconstruct the height and slope from the same four gathered terrain samples.
// The two coordinates use the low 16 bits of each dimension minus one.
float3 terrainWind(float3 p, uint shifts, uint sceneTable, SamplerState state)
{
    uint view = descriptors.Load(sceneTable + 588u);
    Texture2D<float4> heights = ResourceDescriptorHeap[min(view & 0xfffffffu, 999999u)];
    uint2 size = ((textureSize(heights) - 1u) & 65535u) + 1u;
    uint base = (shifts & 3u) << 2u;
    float3 origin = windData.Load<float3>(base + 236u);
    float3 scale = windData.Load<float3>(base + 256u);
    float3 slope = windData.Load<float3>(base + 268u);
    float2 uv = float2(scale.y * (p.x - origin.x), mad(-(p.y - origin.y), scale.z, 1.0f));
    float4 h = heights.GatherRed(smp0, uv);
    float2 t = frac(mad(float2(size), uv, -0.5f));
    t = select(t >= 1.0f, 0.99999994f, t);

    float dx = h.z - h.w;
    float dy = h.x - h.w;
    float top = mad(dx, t.x, h.w);
    float bottom = mad(h.y - h.x, t.x, h.x);
    float ground = mad(scale.x, mad(bottom - top, t.y, top), origin.z);
    float sx = slope.x + slope.x;
    float sy = slope.y + slope.y;
    float nx = sy * mad(mad(slope.z, h.y, mad(-slope.z, dx, -(slope.z * h.x))), t.y, slope.z * dx);
    float ny = (slope.x * -2.0f) * mad(slope.z * ((h.y - h.z) - dy), t.x, slope.z * dy);
    float nz = -(sy * sx);
    float invLen = rsqrt(mad(nz, nz, mad(nx, nx, ny * ny)));
    float3 n = float3(nx, ny, nz);
    n = select(n == 0.0f, 0.0f, invLen * n);

    float4 flow = windData.Load<float4>(base + 160u);
    float2 range = windData.Load<float2>(base + 176u);
    float strength = mad(range.y - range.x, saturate(flow.w * p.z), range.x);
    float3 wind = volumeWind(p, ground, windData.Load(base), shifts, state) + flow.xyz * strength;
    float projection = -mad(n.z, wind.z, mad(n.x, wind.x, n.y * wind.y));
    float3 tangent = mad(n, projection, wind);
    float len2 = mad(tangent.z, tangent.z, mad(tangent.x, tangent.x, tangent.y * tangent.y));
    float3 unit = select(tangent == 0.0f, 0.0f, rsqrt(len2) * tangent);
    float speed = sqrt(mad(wind.z, wind.z, mad(wind.y, wind.y, wind.x * wind.x)));
    float3 gain = windData.Load<float3>(base + 224u);
    float weight = gain.z * saturate((gain.x + (ground - p.z)) * gain.y);
    return mad(weight, select(len2 > 0.001f, unit * speed, float3(0, 0, 0)) - wind, wind);
}

// Sample each height separately. Preserve the two rounding paths for texture
// coordinates and the fused edge tests at the boundaries of each volume.
float3 sampleWind(float3 p, float blendScale, uint flags, uint shifts, uint sceneTable,
                  SamplerState state, SamplerState gustSampler)
{
    uint base = (shifts & 3u) << 2u;
    bool alternate = (flags & 4u) != 0u;
    uint field = base + (alternate ? 488u : 296u);
    float3 origin = windData.Load<float3>(field);
    float3 scale = windData.Load<float3>(field + 36u);
    float factor = windData.Load<float>(field + 52u);
    float3 local = scale * (p - origin);
    float3 edge = abs(mad(local, factor, -0.5f));
    float3 wind = 0.0f;
    float blend = 0.0f;
    float weight = 0.0f;
    if (all(edge <= 0.5f))
    {
        float3 uvw = factor * local;
        float border = max(max(edge.x, edge.y), edge.z) - 0.5f;
        weight = saturate((alternate ? -10.0f : -5.0f) * border);
        if (alternate)
        {
            float4 sampleValue = tex11.SampleLevel(state, uvw, 0.0f);
            wind = sampleValue.xyz;
            blend = saturate(sampleValue.w * blendScale);
        }
        else
        {
            wind = tex5.SampleLevel(state, uvw, 0.0f).xyz;
            if ((flags & 2u) != 0u && blendScale > 0.0f)
            {
                float opacity = tex6.SampleLevel(state, uvw, 0.0f).x;
                float bias = windData.Load<float>(base + 96u);
                float limit = windData.Load<float>(base + 372u);
                float speed = sqrt(mad(wind.z, wind.z, mad(wind.x, wind.x, wind.y * wind.y)));
                float power = rcp(clamp(mad(-speed, rcp(limit), 2.0f - bias), 0.001f, 1.0f));
                float attenuation = log2(1.0f - opacity);
                float exponent = select(attenuation == 0.0f || power == 0.0f, 0.0f, attenuation * power);
                blend = saturate((1.0f - exp2(exponent)) * blendScale);
            }
        }
    }

    if (blend > 0.0f)
    {
        float gain = windData.Load<float>(base + 292u);
        origin = windData.Load<float3>(base + 584u);
        scale = windData.Load<float3>(base + 620u);
        factor = windData.Load<float>(base + 636u);
        float3 target = gain * tex9.SampleLevel(state, factor * (scale * (p - origin)), 0.0f).xyz;
        return mad(target - wind, blend, wind);
    }
    if (weight < 1.0f)
    {
        origin = windData.Load<float3>(base + 392u);
        scale = windData.Load<float3>(base + 428u);
        factor = windData.Load<float>(base + 444u);
        local = factor * (p - origin);
        edge = abs(mad(local, scale, -0.5f));
        if (all(edge <= 0.5f))
        {
            float3 other = tex8.SampleLevel(state, scale * local, 0.0f).xyz;
            float4 flow = windData.Load<float4>(base + 160u);
            float2 range = windData.Load<float2>(base + 176u);
            float gain = windData.Load<float>(base + 288u);
            float strength = mad(range.y - range.x, saturate(flow.w * p.z), range.x);
            float3 delta = mad(-strength, flow.xyz, other);
            wind = mad(mad(-delta, gain, mad(-strength, flow.xyz, wind)), weight,
                       mad(gain, delta, flow.xyz * strength));
            weight = saturate(-10.0f * (max(max(edge.x, edge.y), edge.z) - 0.5f));
        }
    }
    if (weight < 1.0f || !alternate)
        wind = applyGusts(p, wind, shifts, gustSampler);
    if (weight < 1.0f)
    {
        float3 ground = terrainWind(p, shifts, sceneTable, state);
        wind = mad(wind - ground, weight, ground);
    }
    return wind;
}

// Keep the two separately rounded terms in the packed attribute conversions.
float4 unpackWeights(uint packed)
{
    uint4 bytes = (packed >> uint4(0, 8, 16, 24)) & 255u;
    precise float4 weights = float4(bytes) * 0.00390625f + float4(bytes) * 1.5318628e-05f;
    return select(bytes == 255u, 1.0f, weights);
}

uint2 unpackUV(uint packed, float scale)
{
    int2 value = asint(uint2(packed << 16u, packed)) >> 16;
    float2 mag = float2(abs(value));
    precise float2 uv = mag * 3.0517578e-05f + mag * 9.31351e-10f;
    uv = select(abs(value) >= 32767, 1.0f, uv);
    return asuint(scale * select(value < 0, -uv, uv));
}

uint streamAddress(uint format, uint index)
{
    return mad((format >> 3u) & 60u, index, (format >> 7u) & 0x01fffffcu);
}

// Bone rows are stored in X, Y, Z order. The first influence starts the
// product, and each remaining nonzero influence contributes one FMad.
struct Bone
{
    float4 x, y, z;
};

Bone readBone(ByteAddressBuffer data, uint base, uint first, uint index)
{
    uint at = (first + (index & 4095u)) * 48u;
    uint limit = 0x7fffffc0u - base;
    Bone b;
    b.x = data.Load<float4>(base + min(at, limit));
    b.y = data.Load<float4>(base + min(at + 16u, limit));
    b.z = data.Load<float4>(base + min(at + 32u, limit));
    return b;
}

void addBone(inout Bone sum, Bone b, float weight)
{
    sum.x = mad(b.x, weight, sum.x);
    sum.y = mad(b.y, weight, sum.y);
    sum.z = mad(b.z, weight, sum.z);
}

float3 skinPosition(ByteAddressBuffer data, uint base, uint first, uint4 joints, float4 weights, float3 p)
{
    Bone b = readBone(data, base, first, joints.x);
    b.x *= weights.x;
    b.y *= weights.x;
    b.z *= weights.x;
    if (weights.y > 0.0f)
    {
        addBone(b, readBone(data, base, first, joints.y), weights.y);
        if (weights.z > 0.0f)
        {
            addBone(b, readBone(data, base, first, joints.z), weights.z);
            if (weights.w > 0.0f)
                addBone(b, readBone(data, base, first, joints.w), weights.w);
        }
    }
    float3 x = float3(b.x.x, b.y.x, b.z.x);
    float3 y = float3(b.x.y, b.y.y, b.z.y);
    float3 z = float3(b.x.z, b.y.z, b.z.z);
    return mad(z, p.z, mad(y, p.y, x * p.x)) + float3(b.x.w, b.y.w, b.z.w);
}

// A descriptor can point near the raw-view boundary. Only combine the
// four scalar reads when no component would be clamped or wrap around.
uint4 layerParams(ByteAddressBuffer data, uint base, uint record)
{
    uint limit = 0x7fffffc0u - base;
    uint at = record + 12u;
    if (at <= min(limit, ~base) && min(limit, ~base) - at >= 12u)
        return data.Load4(base + at);
    return uint4(data.Load(base + min(at, limit)), data.Load(base + min(at + 4u, limit)),
                 data.Load(base + min(at + 8u, limit)), data.Load(base + min(at + 12u, limit)));
}

struct Vertex
{
    float4 position : SV_Position;
    float3 tex0 : TEXCOORD0;
    float2 uv : TEXCOORD1;
};

[numthreads(128, 1, 1)]
[outputtopology("triangle")]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID,
          out vertices Vertex verts[128], out indices uint3 tris[128])
{
    uint4 rootData = root[4u];
    uint4 tables = root[(2u + rootData.y)];
    uint groupIndex = group.x & 0x1ffffffu;
    uint4 draw = root[(3u + rootData.y)];
    uint groupShift = draw.y >> 29u;
    uint meshTable = (tables.y >> 5u) << 2u;
    uint3 meshViews = descriptors.Load3((meshTable + 8u));
    bool v25 = asint(meshViews.z) < 0;
    ByteAddressBuffer meshData = ResourceDescriptorHeap[min(select(v25, 606783u, (meshViews.z & 0xfffffffu)), 999999u)];
    uint meshBase = select(v25, (meshViews.z << 4u), ((meshViews.z >> 26u) & 12u));
    uint2 meshHeader = meshData.Load2(meshBase);
    bool packedInstance = asint(meshViews.x) < 0;
    ByteAddressBuffer instanceData = ResourceDescriptorHeap[min(select(packedInstance, 606783u, (meshViews.x & 0xfffffffu)), 999999u)];
    uint instanceBase = select(packedInstance, (meshViews.x << 4u), ((meshViews.x >> 26u) & 12u));
    uint v49 = instanceData.Load((20u + instanceBase));
    bool singleGroup = groupShift == 0u;
    uint v55 = tables.x >> 5u;
    uint v58 = descriptors.Load(((v55 << 2u) + 356u));
    bool v60 = asint(v58) < 0;
    ByteAddressBuffer v66 = ResourceDescriptorHeap[min(select(v60, 606783u, (v58 & 0xfffffffu)), 999999u)];
    uint v69 = select(v60, (v58 << 4u), ((v58 >> 26u) & 12u));
    uint v73 = v66.Load((min(((v49 * 48u) + 36u), (0x7fffffc0u - v69)) + v69));
    SamplerState mapSampler = SamplerDescriptorHeap[65u];
    uint4 streamFlags = root[(4u + rootData.y)];
    SamplerState volumeSampler = SamplerDescriptorHeap[64u];
    SamplerState windSampler = SamplerDescriptorHeap[66u];
    SamplerState profileSampler = SamplerDescriptorHeap[67u];

    uint firstMeshlet, meshlet, vertexBatch, primitiveBatch;
    if (singleGroup)
    {
        firstMeshlet = groupIndex;
        meshlet = groupIndex;
        vertexBatch = 0u;
        primitiveBatch = 0u;
    }
    else
    {
        // Each seven-bit count encodes 1..128. Use integer quotients for both batches.
        uint v118 = groupIndex << groupShift;
        uint v135 = meshData.Load((12u + meshBase));
        uint vertexGroup = tid / ((v135 & 127u) + 1u);
        uint primitiveGroup = tid / (((v135 >> 7u) & 127u) + 1u);
        firstMeshlet = v118;
        meshlet = v118 + vertexGroup;
        vertexBatch = vertexGroup;
        primitiveBatch = primitiveGroup;
    }
    uint meshletCount = meshHeader.x & 0x1ffffu;
    uint v191 = v73 & 65535u;

    // Preserve the two unconditional corrections for the degenerate zero count.
    uint instanceIndex = meshletCount == 0u ? max(meshlet, 1u) + 1u : meshlet / max(meshletCount, 1u);
    uint localMeshlet = meshlet - instanceIndex * meshletCount;

    uint batchEnd;
    if (((draw.y & 0x8000000u) == 0u) || singleGroup)
    {
        batchEnd = 0u;
    }
    else
    {
        uint v223 = descriptors.Load(((v55 << 2u) + 344u));
        bool v225 = asint(v223) < 0;
        ByteAddressBuffer v231 = ResourceDescriptorHeap[min(select(v225, 606783u, (v223 & 0xfffffffu)), 999999u)];
        uint v236 = min((((draw.y << 2u) & 0x1ffffffcu) + select(v225, (v223 << 4u), ((v223 >> 26u) & 12u))), 0x7fffffc0u);
        uint v237 = v231.Load(v236);
        batchEnd = v237 >> 15u;
    }
    uint2 meshRecord = meshData.Load2((min((12u + (localMeshlet << 4u)), (0x7fffffc0u - meshBase)) + meshBase));
    uint triangleBase = ((meshHeader.x << 4u) & 0x1ffff0u) | 12u;
    uint v276 = 127u & meshRecord.x;
    uint vertexStart = ((meshRecord.x << 2u) & 0x10000u) | (65535u & meshRecord.y);
    uint verticesPerMeshlet = 1u + v276;
    uint trianglesPerMeshlet = 1u + ((meshRecord.x >> 7u) & 127u);
    uint indexBase = (vertexStart << 1u) + (triangleBase + (meshHeader.y << 2u));

    uint vertexBase, triangleCount, localTriangle, batchPrimitive, vertexCount;
    uint localVertex;
    if (singleGroup)
    {
        vertexBase = 0u;
        triangleCount = trianglesPerMeshlet;
        localTriangle = tid;
        batchPrimitive = v276;
        vertexCount = verticesPerMeshlet;
        localVertex = tid;
    }
    else
    {
        uint v288 = firstMeshlet + (1u << groupShift);
        uint v291 = select((v288 < batchEnd), v288, batchEnd) - firstMeshlet;
        uint v293 = trianglesPerMeshlet * primitiveBatch;
        vertexBase = verticesPerMeshlet * primitiveBatch;
        triangleCount = v291 * trianglesPerMeshlet;
        localTriangle = tid - v293;
        batchPrimitive = v293;
        vertexCount = v291 * verticesPerMeshlet;
        localVertex = tid - (verticesPerMeshlet * vertexBatch);
    }
    uint waveVertices = WaveReadLaneFirst(vertexCount);
    uint waveTriangles = WaveReadLaneFirst(triangleCount);

    Vertex vertex = (Vertex)0;
    vertex.uv = asfloat(uint2(primitiveBatch, vertexStart));
    uint fallbackTriangle = batchPrimitive;
    if (tid < vertexCount)
    {
        // Fetch and decode the active vertex stream.
        uint2 attributes = vertexData.Load2(0u);
        uint v312 = (localVertex << 1u) + indexBase;
        uint v333 = meshData.Load(min(((0x7ffffffcu & v312) + meshBase), 0x7fffffc0u));
        float4 bias = vertexData.Load<float4>(96u);
        float4 scale = vertexData.Load<float4>(112u);
        uint swizzle = asuint(bias.w);
        uint vertexIndex = select((1u == ((v312 >> 1u) & 1u)), (v333 >> 16u), (65535u & v333));
        uint2 positionBits = vertexData.Load2(streamAddress(attributes.x, vertexIndex));
        uint3 quantized = uint3(positionBits.x >> 8u, (positionBits.x & 255u) | ((positionBits.y << 8u) & 0xffff00u), positionBits.y >> 16u);
        float3 decoded = mad(float3(quantized), scale.xyz, bias.xyz);
        float3 local = swizzle == 0u ? decoded.zyx : (swizzle == 1u ? decoded.yzx : decoded.xyz);

        uint3 formats = vertexData.Load3(24u);
        uint packedWeights = vertexData.Load(streamAddress(formats.x, vertexIndex));
        float4 weights = unpackWeights(packedWeights);
        uint jointAddress = streamAddress(formats.z, vertexIndex);
        uint4 joints;
        if ((formats.z & 15u) == 5u)
            joints = (vertexData.Load(jointAddress) >> uint4(0, 8, 16, 24)) & 255u;
        else
            joints = vertexData.Load4(jointAddress);

        uint layerWord = vertexData.Load(streamAddress(attributes.y, vertexIndex));
        float layerValue = (attributes.y & 15u) == 6u ? unpackWeights(layerWord).x : asfloat(layerWord);
        uint uvFormat = vertexData.Load(12u);
        uint uvAddress = streamAddress(uvFormat, vertexIndex);
        uint2 uvBits;
        if ((uvFormat & 15u) == 2u)
            uvBits = vertexData.Load2(uvAddress);
        else
            uvBits = unpackUV(vertexData.Load(uvAddress), scale.w);

        uint2 v528 = descriptors.Load2((meshTable + 24u));
        bool v532 = asint(v528.y) < 0;
        uint v536 = select(v532, (v528.y << 4u), ((v528.y >> 26u) & 12u));
        ByteAddressBuffer v541 = ResourceDescriptorHeap[min(select(v532, 606783u, (v528.y & 0xfffffffu)), 999999u)];
        uint v543 = v541.Load((min((instanceIndex << 2u), (0x7fffffc0u - v536)) + v536));
        uint instance = 65535u & v543;
        uint v546 = instance << 6u;
        uint3 v548 = descriptors.Load3((meshTable + 4u));
        bool v552 = asint(v548.z) < 0;
        uint v556 = select(v552, (v548.z << 4u), ((v548.z >> 26u) & 12u));
        ByteAddressBuffer v560 = ResourceDescriptorHeap[min(select(v552, 606783u, (v548.z & 0xfffffffu)), 999999u)];
        float4 basisX = v560.Load<float4>(min((v546 + v556), 0x7fffffc0u));
        bool v571 = asint(v528.x) < 0;
        ByteAddressBuffer v579 = ResourceDescriptorHeap[min(select(v571, 606783u, (v528.x & 0xfffffffu)), 999999u)];
        uint v581 = v579.Load(min(((instance << 2u) + select(v571, (v528.x << 4u), ((v528.x >> 26u) & 12u))), 0x7fffffc0u));
        float4 basisY = v560.Load<float4>(min(((v546 + 16u) + v556), 0x7fffffc0u));
        bool v592 = asint(v548.x) < 0;
        ByteAddressBuffer v598 = ResourceDescriptorHeap[min(select(v592, 606783u, (v548.x & 0xfffffffu)), 999999u)];
        uint v603 = v598.Load((48u + select(v592, (v548.x << 4u), ((v548.x >> 26u) & 12u))));
        float v608 = trunc((0.03125f * basisX.w));
        uint firstBone = select((0xffffffffu == v581), v603, v581);
        float4 basisZ = v560.Load<float4>(min(((v546 + 32u) + v556), 0x7fffffc0u));
        uint v621 = v560.Load(min(((v546 + 60u) + v556), 0x7fffffc0u));
        uint v624 = descriptors.Load((meshTable + 48u));
        bool v626 = asint(v624) < 0;
        uint v630 = select(v626, (v624 << 4u), 0u);
        ByteAddressBuffer v633 = ResourceDescriptorHeap[min(select(v626, 606783u, (v624 & 0xfffffffu)), 999999u)];
        float4 v635 = v633.Load<float4>((v630 + 208u));
        uint v640 = asuint(v635.w);
        float v641 = trunc((0.03125f * basisY.w));
        uint sceneTable = v55 << 2u;
        uint v647 = descriptors.Load((sceneTable + 20u));
        bool v651 = asint(v647) < 0;
        uint boneBase = select(v651, (v647 << 4u), ((v647 >> 26u) & 12u));
        ByteAddressBuffer boneData = ResourceDescriptorHeap[min(select(v651, 606783u, (v647 & 0xfffffffu)), 999999u)];
        float v686 = float(asint(asuint(asint(v640) >> 16u)));
        float v687 = float(asint(asuint(asint(v640 << 16u) >> 16u)));
        float v692 = mad(32.0f, (v641 - v686), mad(-32.0f, v641, (basisY.w - v635.y)));
        float v693 = mad(32.0f, (v608 - v687), mad(-32.0f, v608, (basisX.w - v635.x)));
        uint v694 = (v621 >> 16u) & 255u;
        float v697 = basisZ.w - v635.z;
        uint v699 = asuint((0.003921569f * float((v621 >> 24u))));
        float3 skinned = skinPosition(boneData, boneBase, firstBone, joints, weights, local);
        uint v867 = instanceData.Load((36u + instanceBase));
        uint layerID = uint(mad(255.0f, layerValue, 0.5f));

        uint v936;
        if (v867 == 0u)
        {
            uint2 v902 = instanceData.Load2((40u + instanceBase));
            if ((1u & v902.x) == 1u)
            {
                v936 = v902.y;
            }
            else
            {
                uint v917 = 0x3c6ef35fu + (asuint(int((10.0f * basisY.w))) * 0x915f77f5u);
                uint v918 = 0x3c6ef35fu + (asuint(int((10.0f * basisZ.w))) * 0x915f77f5u);
                uint v921 = ((v917 * v918) + (asuint(int((10.0f * basisX.w))) * 0x915f77f5u)) + 0x3c6ef35fu;
                uint v923 = (v921 * v918) + v917;
                uint v927 = (v921 * v923) + v918;
                v936 = ((v921 >> 16u) ^ v921) + (((v923 >> 16u) ^ v923) * ((v927 >> 16u) ^ v927));
            }
        }
        else
        {
            v936 = v699;
        }
        uint v937 = v191 * 76u;
        uint v942 = descriptors.Load((meshTable + 44u));
        bool v944 = asint(v942) < 0;
        ByteAddressBuffer v951 = ResourceDescriptorHeap[min(select(v944, 606783u, (v942 & 0xfffffffu)), 999999u)];
        float v953 = v951.Load<float>((select(v944, (v942 << 4u), 0u) + 420u));
        uint v956 = descriptors.Load((sceneTable + 100u));
        bool v958 = asint(v956) < 0;
        ByteAddressBuffer v964 = ResourceDescriptorHeap[min(select(v958, 606783u, (v956 & 0xfffffffu)), 999999u)];
        uint v967 = select(v958, (v956 << 4u), ((v956 >> 26u) & 12u));
        float v970 = v964.Load<float>(min(((v937 + 52u) + v967), 0x7fffffc0u));
        uint v973 = descriptors.Load((sceneTable + 200u));
        bool v975 = asint(v973) < 0;
        ByteAddressBuffer v981 = ResourceDescriptorHeap[min(select(v975, 606783u, (v973 & 0xfffffffu)), 999999u)];
        float v986 = v981.Load<float>((2032u + select(v975, (v973 << 4u), ((v973 >> 26u) & 12u))));
        float v989 = v986 * v970;

        uint v1013;
        if (v953 < 0.0f)
        {
            v1013 = 0xffffffffu;
        }
        else
        {
            float v1006 = instanceData.Load<float>(instanceBase);
            v1013 = select((abs(v1006) > 0.0f), 0xffffffffu, 0u);
        }

        uint v1033;
        if (((v867 != 0u) && (abs((0.003921569f * float(v694))) > 0.0f)) || (0xffffffffu == v1013))
        {
            v1033 = 0xffffffffu;
        }
        else
        {
            uint v1026 = v964.Load(min(((v937 + 72u) + v967), 0x7fffffc0u));
            v1033 = select(((1u & v1026) == 1u), 0xffffffffu, 0u);
        }

        float v4517, v4518, v4519;
        if (0xffffffffu == v1033)
        {
            v4517 = 0.0f;
            v4518 = 0.0f;
            v4519 = 0.0f;
        }
        else
        {
            // Deform the vertex using the selected texture and wind fields.
            float3 v1037 = v633.Load<float3>((v630 + 192u));
            uint v1042 = descriptors.Load((sceneTable + 296u));
            bool v1044 = asint(v1042) < 0;
            ByteAddressBuffer v1050 = ResourceDescriptorHeap[min(select(v1044, 606783u, (v1042 & 0xfffffffu)), 999999u)];
            uint v1053 = select(v1044, (v1042 << 4u), ((v1042 >> 26u) & 12u));
            float2 v1054 = v1050.Load<float2>(v1053);
            float v1061 = 0.001953125f * ((v693 - v1037.x) - v1054.x);
            float v1062 = 0.001953125f * ((v692 - v1037.y) - v1054.y);

            float v1098;
            if ((0.0f <= v1062) && (0.0f <= v1061))
            {
                if ((2.0f > v1062) && (2.0f > v1061))
                {
                    float v1075 = frac(v1061);
                    float v1081 = frac(v1062);
                    float v1083 = select((v1081 >= 1.0f), 0.99999994f, v1081);
                    uint v1086 = min((8u + (((uint(v1062) << 1u) + uint(v1061)) << 2u)), (0x7fffffc0u - v1053));
                    uint v1088 = v1050.Load((v1086 + v1053));
                    Texture2D<float4> v1094 = ResourceDescriptorHeap[NonUniformResourceIndex(min((v1088 & 0x7ffffffu), 606782u))];
                    float4 v1095 = v1094.SampleLevel(mapSampler, float2(select((v1075 >= 1.0f), 0.99999994f, v1075), (1.0f - v1083)), 0.0f);
                    v1098 = v1095.y;
                }
                else
                {
                    v1098 = 0.0f;
                }
            }
            else
            {
                v1098 = 0.0f;
            }
            uint v1103 = descriptors.Load((meshTable + 20u));
            bool v1105 = asint(v1103) < 0;
            ByteAddressBuffer v1111 = ResourceDescriptorHeap[min(select(v1105, 606783u, (v1103 & 0xfffffffu)), 999999u)];
            float3 v1116 = v1111.Load<float3>((84u + select(v1105, (v1103 << 4u), ((v1103 >> 26u) & 12u))));
            float v1120 = v697 - v1116.z;
            float v1121 = v692 - v1116.y;
            float v1122 = v693 - v1116.x;

            float v1143;
            if (0.0f >= v989)
            {
                v1143 = 1.0f;
            }
            else
            {
                float v1128 = v964.Load<float>(min(((v937 + 60u) + v967), 0x7fffffc0u));
                float v1136 = ((-(sqrt(mad(v1120, v1120, mad(v1122, v1122, (v1121 * v1121)))) - v989)) * v1128) + 1.0f;
                float4 v1138 = tex3.SampleLevel(mapSampler, saturate(v1136), 0.0f);
                v1143 = 1.0f - v1138.z;
            }
            uint layerView = descriptors.Load(meshTable);
            bool packedLayers = asint(layerView) < 0;
            ByteAddressBuffer layers = ResourceDescriptorHeap[min(select(packedLayers, 606783u, (layerView & 0xfffffffu)), 999999u)];
            uint layerBytes = byteSize(layers);
            uint layerBase = select(packedLayers, layerView << 4u, (layerView >> 26u) & 12u);
            uint lastLayer = ((max(layerBytes, layerBase) - layerBase) / 80u) + 0xffffffffu;
            uint lastOffset = lastLayer * 80u;
            uint lastFlags = layers.Load((min(lastOffset, (0x7fffffc0u - layerBase)) + layerBase));
            uint v1186 = descriptors.Load(((tables.z >> 5u) << 2u));
            bool v1188 = asint(v1186) < 0;
            ByteAddressBuffer v1195 = ResourceDescriptorHeap[min(select(v1188, 606783u, (v1186 & 0xfffffffu)), 999999u)];
            float v1197 = v1195.Load<float>((select(v1188, (v1186 << 4u), 0u) + 72u));
            uint windOffset = (streamFlags.z & 3u) << 2u;
            float blendScale = windData.Load<float>(92u + windOffset) * v1197;
            float layerHeight = f16tof32(lastFlags >> 16u);
            uint windFlags = windData.Load(140u + windOffset);
            float3 translation = float3(v693, v692, v697);

            // Both heights use the same read-only instance flag. The v1013 test
            // above has already excluded instances with abs(flag) > 0.
            float3 lowerPoint = mad(layerHeight * 0.8f, basisZ.xyz, translation) - v1037;
            float3 lowerWind = sampleWind(lowerPoint, blendScale, windFlags, streamFlags.z,
                                          sceneTable, volumeSampler, windSampler);

            uint v2202 = mad((v936 & 0xffffffu), 0xc083c5u, 0x3c6ef35fu);
            uint v2206 = v2202 & 0xffffffu;
            uint v2208 = mad(0xc083c5u, v2206, 0x3c6ef35fu);
            uint v2213 = mad(0xc083c5u, (mad(v2206, 0xc083c5u, 0x4cdf5a75u) & 0xffffffu), 0x3c6ef35fu);
            float v2214 = mad(basisX.z, basisX.z, mad(basisX.x, basisX.x, (basisX.y * basisX.y)));
            float v2215 = mad(basisY.z, basisY.z, mad(basisY.x, basisY.x, (basisY.y * basisY.y)));
            float v2216 = mad(basisZ.z, basisZ.z, mad(basisZ.x, basisZ.x, (basisZ.y * basisZ.y)));
            uint v2218 = v2213 & 0xffffffu;
            uint v2219 = mad((v2208 & 0xffffffu), v2218, v2202);
            float v2221 = windData.Load<float>((280u + windOffset));
            uint recordOffset = layerID * 80u;
            uint layerLimit = 0x7fffffc0u - layerBase;
            float3 v2242 = layers.Load<float3>((min((recordOffset + 56u), layerLimit) + layerBase));
            float3 v2249 = layers.Load<float3>((min((recordOffset + 68u), layerLimit) + layerBase));
            uint layerFlags = layers.Load((min(recordOffset, layerLimit) + layerBase));
            uint v2259 = min((recordOffset + 44u), layerLimit) + layerBase;
            uint4 layerValues = layerParams(layers, layerBase, recordOffset);
            uint v2282 = min((recordOffset + 28u), layerLimit) + layerBase;
            uint v2285 = min((recordOffset + 32u), layerLimit) + layerBase;
            uint v2286 = v2219 & 0xffffffu;
            uint v2287 = mad(v2286, v2218, v2208);
            float v2289 = rsqrt(v2214);
            bool v2290 = 0.0f < v2214;
            bool v2291 = 0.0f < v2215;
            uint v2293 = mad(v2286, (v2287 & 0xffffffu), v2213);
            float v2295 = rsqrt(v2215);
            float v2297 = v2221 * lowerWind.x;
            uint v2299 = (v2287 >> 12u) ^ v2287;
            float v2300 = v2221 * lowerWind.z;
            float v2301 = rsqrt(v2216);
            bool v2302 = 0.0f < v2216;
            uint v2303 = (v2293 >> 12u) ^ v2293;
            float v2304 = v2221 * lowerWind.y;
            uint v2308 = v2303 & 0xffffffu;
            uint v2313 = mad(v2299, v2308, ((v2219 >> 12u) ^ v2219)) & 0xffffffu;
            float v2315 = mad(basisX.z, v2300, mad(basisX.y, v2304, (v2297 * basisX.x)));
            float v2316 = mad(basisY.z, v2300, mad(basisY.y, v2304, (v2297 * basisY.x)));
            float v2317 = mad(basisZ.z, v2300, mad(basisZ.y, v2304, (v2297 * basisZ.x)));
            uint v2318 = mad(v2313, v2308, v2299) & 0xffffffu;
            float v2320 = float(v2313);
            float v2322 = float(v2318);
            float v2325 = select((v2315 == 0.0f), 0.0f, (v2289 * v2315));
            float v2328 = select((v2316 == 0.0f), 0.0f, (v2295 * v2316));
            float v2336 = select((v2317 == 0.0f), 0.0f, (v2301 * v2317));
            uint layerCount = layerFlags & 255u;
            bool noLayers = layerCount == 0u;
            float v2339 = 1.0f - v1098;
            float v2340 = mad((local.x - v2242.x), v2249.x, ((local.y - v2242.y) * v2249.y));
            uint v2342 = asuint((5.9604645e-08f * float((0xffffffu & mad(v2313, v2318, v2303)))));
            float v2344 = saturate(mad((local.z - v2242.z), v2249.z, v2340));

            float v2828, v2829, v2830, v2831, v2832;
            float v2833, v2834, v2835, v2836, v2837;
            float v2838, v2839, v2840, v2841, v2842;
            float v2843;
            uint v2844;
            if (noLayers)
            {
                float v2810 = select(v2290, v2325, 0.0f);
                float v2812 = select(v2291, v2328, 0.0f);
                float v2814 = select(v2302, v2336, 0.0f);
                float v2815 = mad(v2814, v2814, mad(v2812, v2812, (v2810 * v2810)));
                float v2816 = rsqrt(v2815);
                v2828 = 0.0f;
                v2829 = 0.0f;
                v2830 = 0.0f;
                v2831 = sqrt(v2815);
                v2832 = select((v2814 == 0.0f), 0.0f, (v2814 * v2816));
                v2833 = select((v2812 == 0.0f), 0.0f, (v2812 * v2816));
                v2834 = select((v2810 == 0.0f), 0.0f, (v2810 * v2816));
                v2835 = 0.0f;
                v2836 = 1.0f;
                v2837 = 0.0f;
                v2838 = 1.0f;
                v2839 = 1.0f;
                v2840 = 0.0f;
                v2841 = 0.0f;
                v2842 = 0.0f;
                v2843 = 0.0f;
                v2844 = v2342;
            }
            else
            {
                float v2346 = select(v2290, v2325, 0.0f);
                float v2348 = f16tof32(layerValues.x);
                float v2349 = select(v2291, v2328, 0.0f);
                float v2351 = select(v2302, v2336, 0.0f);
                float v2352 = mad(v2351, v2351, mad(v2349, v2349, (v2346 * v2346)));
                float v2353 = rsqrt(v2352);
                uint2 v2372 = layers.Load2((min((recordOffset + 4u), (0x7fffffc0u - layerBase)) + layerBase));
                float v2375 = sqrt(v2352);
                float v2378 = select((v2351 == 0.0f), 0.0f, (v2351 * v2353));
                float v2381 = select((v2349 == 0.0f), 0.0f, (v2349 * v2353));
                float v2384 = select((v2346 == 0.0f), 0.0f, (v2346 * v2353));
                bool v2385 = 0.0001f < v2375;
                uint layerIndex = 0u;
                float v2389 = 0.0f;
                float v2390 = 0.0f;
                float v2391 = 0.0f;
                uint v2392 = v2372.x;
                float v2393 = 0.0f;
                float v2394 = 1.0f;
                float v2395 = 0.0f;
                float v2396 = 1.0f;
                float v2397 = 1.0f;
                float v2398 = 0.0f;
                float v2399 = 0.0f;
                float v2400 = 0.0f;
                float v2401 = 0.0f;
                uint v2402 = v2342;

                uint v2598;
                float v2739, v2742, v2748, v2776, v2785;
                float v2788, v2791, v2794, v2797, v2799;
                float v2800, v2801;
                [loop] while (true)
                {
                    // The nonzero byte count terminates this loop before iteration 256.
                    uint v2403 = 255u & v2392;
                    uint nextLayer = layerIndex + 1u;
                    uint v2405 = v2403 * 80u;
                    uint4 v2421 = layers.Load4((v2405 + layerBase));
                    float4 v2426 = layers.Load<float4>(((v2405 + 16u) + layerBase));
                    uint v2428 = asuint(v2426.x);
                    uint v2430 = asuint(v2426.y);
                    uint v2432 = asuint(v2426.z);
                    float3 v2436 = layers.Load<float3>(((v2405 + 32u) + layerBase));
                    float3 v2442 = layers.Load<float3>(((v2405 + 44u) + layerBase));

                    uint v2475;
                    float v2476;
                    if (nextLayer < layerCount)
                    {
                        uint v2452 = select((nextLayer == 4u), v2372.y, (v2392 >> 8u));
                        uint v2471 = layers.Load(((((255u & v2452) * 80u) + 12u) + layerBase));
                        v2475 = v2452;
                        v2476 = f16tof32(v2471);
                    }
                    else
                    {
                        v2475 = v2392;
                        v2476 = v2348;
                    }
                    float v2481 = f16tof32(v2428);
                    float v2483 = v2375 - v2481;
                    uint v2485 = mad(0xc083c5u, ((v2402 + v2403) & 0xffffffu), 0x3c6ef35fu);
                    uint v2493 = mad(0xc083c5u, (v2485 & 0xffffffu), 0x3c6ef35fu);
                    uint v2497 = mad(0xc083c5u, (v2493 & 0xffffffu), v2485);
                    float v2500 = select((v2483 == 0.0f), 0.0f, (v2483 * rcp((f16tof32((v2428 >> 16u)) - v2481))));
                    uint v2506 = mad(0xc083c5u, (v2497 & 0xffffffu), v2493);
                    float4 curve = asfloat(windProfiles[(v2421.x >> 8u) & 7u]);
                    uint v2513 = descriptors.Load((sceneTable + 220u));
                    bool v2515 = asint(v2513) < 0;
                    ByteAddressBuffer v2521 = ResourceDescriptorHeap[min(select(v2515, 606783u, (v2513 & 0xfffffffu)), 999999u)];
                    float v2526 = v2521.Load<float>((1544u + select(v2515, (v2513 << 4u), ((v2513 >> 26u) & 12u))));
                    uint v2533 = (v2506 >> 12u) ^ v2506;
                    float4 v2535 = tex3.SampleLevel(mapSampler, saturate(v2500), 0.0f);
                    uint v2539 = mad(0xc083c5u, (v2533 & 0xffffffu), ((v2497 >> 12u) ^ v2497));
                    uint v2545 = mad(0xc083c5u, (v2539 & 0xffffffu), v2533);
                    float v2550 = v2526 * 0.15915494f;
                    float v2554 = mad(v2436.z, v2399, mad(v2436.y, v2397, (v2436.x * v2401)));
                    float v2555 = (f16tof32(v2430) * 0.01f) * v2550;
                    float v2556 = (f16tof32((v2430 >> 16u)) * 0.01f) * v2550;
                    uint v2557 = ((v2539 >> 12u) ^ v2539) & 0xffffffu;
                    uint v2558 = mad(0xc083c5u, v2557, 0x3c6ef35fu);
                    float v2561 = v2476 * v2476;
                    uint v2563 = mad(0xc083c5u, (v2558 & 0xffffffu), 0x3c6ef35fu);
                    float v2568 = f16tof32(v2432);
                    float v2570 = mad(v2436.z, v2395, mad(v2436.y, v2398, (v2436.x * v2394)));
                    uint v2572 = mad(0xc083c5u, (v2563 & 0xffffffu), v2558);
                    float v2575 = mad(v2442.z, v2396, mad(v2442.y, v2400, (v2442.x * v2393)));
                    float v2576 = mad(v2442.z, v2399, mad(v2442.y, v2397, (v2442.x * v2401)));
                    uint v2578 = mad(0xc083c5u, (v2572 & 0xffffffu), v2563);
                    float v2580 = 5.9604645e-08f * (float(v2557) + v2320);
                    float v2581 = 5.9604645e-08f * (float(((0xffffffu & v2545) ^ (v2545 >> 12u))) + v2322);
                    float v2582 = mad(v2436.z, v2396, mad(v2436.y, v2400, (v2436.x * v2393)));
                    float v2585 = mad(v2442.z, v2395, mad(v2442.y, v2398, (v2442.x * v2394)));
                    uint v2588 = (v2578 >> 12u) ^ v2578;
                    uint v2592 = mad(0xc083c5u, (v2588 & 0xffffffu), ((v2572 >> 12u) ^ v2572));
                    uint v2594 = mad(0xc083c5u, (v2592 & 0xffffffu), v2588);
                    v2598 = (v2592 >> 12u) ^ v2592;
                    float v2603 = mad(1.1920929e-07f, float(((0xffffffu & v2594) ^ (v2594 >> 12u))), -1.0f);
                    float v2604 = mad(1.1920929e-07f, float((0xffffffu & v2598)), -1.0f);
                    float v2607 = rsqrt(mad(v2604, v2604, (v2603 * v2603)));
                    float v2610 = select((v2604 == 0.0f), 0.0f, (v2604 * v2607));
                    float v2613 = select((v2603 == 0.0f), 0.0f, (v2603 * v2607));
                    float4 v2618 = tex2.SampleLevel(profileSampler, float2(mad(v2555, v2610, v2580), mad(v2555, v2613, v2581)), 0.0f);
                    float4 v2621 = tex2.SampleLevel(profileSampler, float2(mad(v2556, v2610, v2580), mad(v2556, v2613, v2581)), 0.0f);
                    float v2639 = select(v2385, v2381, 0.0f);
                    float v2642 = select(v2385, v2384, 0.0f);
                    float v2645 = select(v2385, v2378, 0.0f);
                    float v2648 = (f16tof32((v2421.w >> 16u)) * v1143) * v2535.x;
                    float v2649 = mad(v2648, (f16tof32((v2432 >> 16u)) - v2568), v2568);
                    float v2650 = v2648 * v2426.w;
                    float v2663 = mad(v2561, curve.w, curve.z) * v2476;
                    float v2664 = mad(((v2621.x - v2618.x) * 2.0f), v2648, mad(v2618.x, 2.0f, -1.0f)) * v2649;
                    float v2665 = mad(((v2621.y - v2618.y) * 2.0f), v2648, mad(v2618.y, 2.0f, -1.0f)) * v2649;
                    float v2667 = v2561 * curve.x;
                    float v2670 = select((v2663 == 0.0f), 0.0f, (v2663 * rcp(max(0.0001f, f16tof32((v2421.x >> 16u))))));
                    float v2671 = mad(mad(v2582, v2645, mad(v2570, v2642, (v2554 * v2639))), v2650, v2664);
                    float v2672 = mad(mad(v2575, v2645, mad(v2585, v2642, (v2576 * v2639))), v2650, v2665);
                    float v2674 = mad(curve.y, (v2561 * v2561), v2667);
                    float v2676 = mad(v2585, v2582, (-(v2575 * v2570)));
                    float v2678 = mad(v2575, v2554, (-(v2576 * v2582)));
                    float v2679 = v2670 * v2671;
                    float v2680 = v2670 * v2672;
                    float v2681 = v2674 * v2671;
                    float v2683 = mad(v2576, v2570, (-(v2585 * v2554)));
                    float v2684 = v2674 * v2672;
                    float v2685 = -v2679;
                    float v2686 = mad(v2676, v2685, v2554);
                    float v2687 = mad(v2679, v2679, 1.0f);
                    float v2689 = mad(v2680, v2680, 1.0f);
                    float v2691 = mad(v2678, v2685, v2570);
                    float v2695 = rsqrt(v2687);
                    float v2697 = mad(v2683, v2685, v2582);
                    float v2699 = -v2680;
                    float v2700 = mad(v2676, v2699, v2576);
                    float v2703 = mad(v2678, v2699, v2585);
                    float v2704 = mad(v2683, v2699, v2575);
                    float v2707 = mad(v2680, v2585, mad(v2679, v2570, v2678));
                    float v2710 = mad(v2680, v2575, mad(v2679, v2582, v2683));
                    float v2711 = rsqrt(v2689);
                    float v2715 = mad(v2680, v2576, mad(v2679, v2554, v2676));
                    float v2725 = rsqrt(mad(v2697, v2697, mad(v2691, v2691, (v2686 * v2686))));
                    bool v2728 = 0.001f < abs(v2679);
                    bool v2733 = 0.001f < abs(v2680);
                    v2739 = select((v2686 == 0.0f), 0.0f, (v2725 * v2686));
                    v2742 = select((v2697 == 0.0f), 0.0f, (v2725 * v2697));
                    float v2743 = select(v2728, (select((v2681 == 0.0f), 0.0f, (v2681 * rcp(v2679))) * (-1.0f + sqrt(v2687))), 0.0f);
                    float v2745 = mad(v2743, v2676, (-(v2681 * v2554)));
                    v2748 = select((v2691 == 0.0f), 0.0f, (v2725 * v2691));
                    float v2750 = mad(v2743, v2678, (-(v2681 * v2570)));
                    float v2752 = mad(v2743, v2683, (-(v2681 * v2582)));
                    float v2753 = rsqrt(mad(v2704, v2704, mad(v2703, v2703, (v2700 * v2700))));
                    float v2754 = select(v2733, (select((v2684 == 0.0f), 0.0f, (v2684 * rcp(v2680))) * (-1.0f + sqrt(v2689))), 0.0f);
                    float v2764 = rsqrt(mad(v2710, v2710, mad(v2707, v2707, (v2715 * v2715))));
                    float v2771 = -mad(v2754, v2678, (-(v2684 * v2585)));
                    v2776 = select((v2703 == 0.0f), 0.0f, (v2753 * v2703));
                    float v2777 = -mad(v2754, v2676, (-(v2684 * v2576)));
                    float v2780 = -mad(v2754, v2683, (-(v2684 * v2575)));
                    v2785 = select((v2700 == 0.0f), 0.0f, (v2753 * v2700));
                    v2788 = select((v2704 == 0.0f), 0.0f, (v2753 * v2704));
                    v2791 = select((v2707 == 0.0f), 0.0f, (v2764 * v2707));
                    v2794 = select((v2715 == 0.0f), 0.0f, (v2764 * v2715));
                    v2797 = select((v2710 == 0.0f), 0.0f, (v2764 * v2710));
                    float v2798 = select((layerIndex == 0u), v2339, 1.0f);
                    v2799 = mad(mad(v2771, v2711, (-select((v2750 == 0.0f), 0.0f, (v2750 * v2695)))), v2798, v2391);
                    v2800 = mad(mad(v2777, v2711, (-select((v2745 == 0.0f), 0.0f, (v2745 * v2695)))), v2798, v2390);
                    v2801 = mad(mad(v2780, v2711, (-select((v2752 == 0.0f), 0.0f, (v2752 * v2695)))), v2798, v2389);
                    if (nextLayer == layerCount) break;
                    layerIndex = nextLayer;
                    v2389 = v2801;
                    v2390 = v2800;
                    v2391 = v2799;
                    v2392 = v2475;
                    v2393 = v2742;
                    v2394 = v2748;
                    v2395 = v2791;
                    v2396 = v2797;
                    v2397 = v2785;
                    v2398 = v2776;
                    v2399 = v2794;
                    v2400 = v2788;
                    v2401 = v2739;
                    v2402 = v2598;
                }
                v2828 = v2801;
                v2829 = v2800;
                v2830 = v2799;
                v2831 = v2375;
                v2832 = v2378;
                v2833 = v2381;
                v2834 = v2384;
                v2835 = v2742;
                v2836 = v2748;
                v2837 = v2791;
                v2838 = v2797;
                v2839 = v2785;
                v2840 = v2776;
                v2841 = v2794;
                v2842 = v2788;
                v2843 = v2739;
                v2844 = v2598;
            }
            float3 v2845 = layers.Load<float3>(v2259);
            float v2849 = layers.Load<float>(v2282);
            float3 v2851 = layers.Load<float3>(v2285);
            float v2856 = f16tof32(layerValues.y);
            float v2857 = v2831 - v2856;
            uint v2859 = mad(0xc083c5u, ((v2844 + layerID) & 0xffffffu), 0x3c6ef35fu);
            uint v2861 = mad(0xc083c5u, (v2859 & 0xffffffu), 0x3c6ef35fu);
            uint v2863 = mad(0xc083c5u, (v2861 & 0xffffffu), v2859);
            uint v2865 = mad(0xc083c5u, (v2863 & 0xffffffu), v2861);
            uint v2869 = (v2865 >> 12u) ^ v2865;
            uint v2871 = mad(0xc083c5u, (v2869 & 0xffffffu), ((v2863 >> 12u) ^ v2863));
            uint v2875 = mad(0xc083c5u, (v2871 & 0xffffffu), v2869);
            uint v2878 = ((v2871 >> 12u) ^ v2871) & 0xffffffu;
            uint v2879 = mad(0xc083c5u, v2878, 0x3c6ef35fu);
            uint v2881 = mad(0xc083c5u, (v2879 & 0xffffffu), 0x3c6ef35fu);
            uint v2883 = mad(0xc083c5u, (v2881 & 0xffffffu), v2879);
            uint v2885 = mad(0xc083c5u, (v2883 & 0xffffffu), v2881);
            uint v2889 = (v2885 >> 12u) ^ v2885;
            uint v2893 = descriptors.Load((sceneTable + 220u));
            bool v2895 = asint(v2893) < 0;
            ByteAddressBuffer v2901 = ResourceDescriptorHeap[min(select(v2895, 606783u, (v2893 & 0xfffffffu)), 999999u)];
            float v2906 = v2901.Load<float>((1544u + select(v2895, (v2893 << 4u), ((v2893 >> 26u) & 12u))));
            uint v2909 = mad(0xc083c5u, (v2889 & 0xffffffu), ((v2883 >> 12u) ^ v2883));
            uint v2910 = v2909 & 0xffffffu;
            uint v2911 = mad(0xc083c5u, v2910, v2889);
            float v2921 = mad(1.1920929e-07f, float((v2910 ^ (v2909 >> 12u))), -1.0f);
            float v2923 = v2906 * 0.15915494f;
            float v2924 = mad(1.1920929e-07f, float(((0xffffffu & v2911) ^ (v2911 >> 12u))), -1.0f);
            float v2936 = rsqrt(mad(v2921, v2921, (v2924 * v2924)));
            float v2941 = select((v2924 == 0.0f), 0.0f, (v2924 * v2936));
            float v2944 = select((v2921 == 0.0f), 0.0f, (v2921 * v2936));
            float v2947 = select((v2857 == 0.0f), 0.0f, (v2857 * rcp((f16tof32((layerValues.y >> 16u)) - v2856))));
            float4 v2949 = tex3.SampleLevel(mapSampler, saturate(v2947), 0.0f);
            float v2956 = (f16tof32(layerValues.z) * 0.01f) * v2923;
            float v2957 = (f16tof32((layerValues.z >> 16u)) * 0.01f) * v2923;
            float v2958 = 5.9604645e-08f * (float(v2878) + v2320);
            float v2959 = 5.9604645e-08f * (float(((0xffffffu & v2875) ^ (v2875 >> 12u))) + v2322);
            float v2960 = (f16tof32((layerValues.x >> 16u)) * v1143) * v2949.x;
            float4 v2965 = tex2.SampleLevel(profileSampler, float2(mad(v2956, v2944, v2958), mad(v2956, v2941, v2959)), 0.0f);
            float4 v2970 = tex2.SampleLevel(profileSampler, float2(mad(v2957, v2944, v2958), mad(v2957, v2941, v2959)), 0.0f);
            bool v2979 = 0.0001f < v2831;
            float v2989 = mad(v2851.z, v2838, mad(v2851.y, v2842, (v2835 * v2851.x)));
            float v2990 = mad(v2845.z, v2838, mad(v2845.y, v2842, (v2835 * v2845.x)));
            float v2991 = mad(v2851.z, v2837, mad(v2851.y, v2840, (v2836 * v2851.x)));
            float4 mainCurve = asfloat(windProfiles[(layerFlags >> 8u) & 7u]);
            float v2993 = mad(v2851.z, v2841, mad(v2851.y, v2839, (v2843 * v2851.x)));
            float v2996 = v2960 * v2849;
            float v2999 = select(v2979, v2833, 0.0f);
            float v3000 = mad(v2845.z, v2837, mad(v2845.y, v2840, (v2836 * v2845.x)));
            float v3001 = mad(v2845.z, v2841, mad(v2845.y, v2839, (v2843 * v2845.x)));
            float v3002 = select(v2979, v2832, 0.0f);
            float v3005 = mad(v2990, v2993, (-(v3001 * v2989)));
            float v3008 = mad(v3000, v2989, (-(v2990 * v2991)));
            float v3011 = mad(v3001, v2991, (-(v3000 * v2993)));
            float v3014 = f16tof32(layerValues.w);
            float v3016 = mad(v2960, (f16tof32((layerValues.w >> 16u)) - v3014), v3014);
            float v3017 = select(v2979, v2834, 0.0f);
            float v3024 = mad(v2989, v3002, mad(v2991, v3017, (v2993 * v2999)));
            float v3025 = mad(v2990, v3002, mad(v3000, v3017, (v3001 * v2999)));
            float v3026 = mad(v3024, v2996, (mad(((v2970.x - v2965.x) * 2.0f), v2960, mad(v2965.x, 2.0f, -1.0f)) * v3016));
            float v3027 = mad(v3025, v2996, (mad(((v2970.y - v2965.y) * 2.0f), v2960, mad(v2965.y, 2.0f, -1.0f)) * v3016));
            float v3043 = v2344 * v2344;
            float v3046 = v3043 * mainCurve.x;
            float v3048 = mad(mainCurve.y, (v3043 * v3043), v3046);
            float v3053 = v3048 * v3026;
            float v3054 = v3048 * v3027;
            float v3055 = mad(v3043, mainCurve.w, mainCurve.z) * v2344;
            float v3059 = select((v3055 == 0.0f), 0.0f, (v3055 * rcp(max(0.0001f, f16tof32((layerFlags >> 16u))))));
            float v3060 = v3059 * v3026;
            float v3061 = v3059 * v3027;
            float v3062 = mad(v3060, v3060, 1.0f);
            float v3063 = mad(v3061, v3061, 1.0f);
            float v3070 = rsqrt(v3062);
            float v3078 = rsqrt(v3063);
            float v3080 = -1.0f + sqrt(v3062);
            float v3083 = -1.0f + sqrt(v3063);
            float v3086 = select((0.001f < abs(v3060)), (select((v3053 == 0.0f), 0.0f, (v3053 * rcp(v3060))) * v3080), 0.0f);
            float v3088 = mad(v3086, v3005, (-(v3053 * v2991)));
            float v3091 = select((0.001f < abs(v3061)), (select((v3054 == 0.0f), 0.0f, (v3054 * rcp(v3061))) * v3083), 0.0f);
            float v3095 = mad(v3086, v3008, (-(v3053 * v2993)));
            float v3097 = mad(v3086, v3011, (-(v3053 * v2989)));
            float v3113 = -mad(v3091, v3008, (-(v3054 * v3001)));
            float v3116 = -mad(v3091, v3005, (-(v3054 * v3000)));
            float v3119 = -mad(v3091, v3011, (-(v3054 * v2990)));
            float v3122 = select(noLayers, v2339, 1.0f);
            float v3123 = mad(mad(v3113, v3078, (-select((v3095 == 0.0f), 0.0f, (v3095 * v3070)))), v3122, v2829);
            float v3124 = mad(mad(v3116, v3078, (-select((v3088 == 0.0f), 0.0f, (v3088 * v3070)))), v3122, v2830);
            float v3125 = mad(mad(v3119, v3078, (-select((v3097 == 0.0f), 0.0f, (v3097 * v3070)))), v3122, v2828);
            if (1.0f > v1143)
            {
                // Evaluate the second deformation path with its own field samples.
                float3 upperPoint = mad(layerHeight, basisZ.xyz, translation) - v1037;
                float3 upperWind = sampleWind(upperPoint, blendScale, windFlags, streamFlags.z,
                                              sceneTable, volumeSampler, windSampler);
                float v4122 = v2221 * upperWind.x;
                float v4123 = v2221 * upperWind.y;
                uint v4125 = mad(0xc083c5u, ((lastLayer + v2342) & 0xffffffu), 0x3c6ef35fu);
                float v4126 = v2221 * upperWind.z;
                uint v4129 = mad(0xc083c5u, (v4125 & 0xffffffu), 0x3c6ef35fu);
                uint v4132 = mad(0xc083c5u, (v4129 & 0xffffffu), v4125);
                float v4133 = mad(basisX.z, v4126, mad(basisX.y, v4123, (v4122 * basisX.x)));
                uint v4135 = mad(0xc083c5u, (v4132 & 0xffffffu), v4129);
                float v4139 = select((v4133 == 0.0f), 0.0f, (v2289 * v4133));
                uint v4142 = (v4135 >> 12u) ^ v4135;
                uint v4144 = mad(0xc083c5u, (v4142 & 0xffffffu), ((v4132 >> 12u) ^ v4132));
                uint v4147 = mad(0xc083c5u, (v4144 & 0xffffffu), v4142);
                uint v4149 = ((v4144 >> 12u) ^ v4144) & 0xffffffu;
                uint v4150 = mad(0xc083c5u, v4149, 0x3c6ef35fu);
                uint v4152 = mad(0xc083c5u, (v4150 & 0xffffffu), 0x3c6ef35fu);
                float v4154 = float(v4149);
                uint v4169 = 0x7fffffc0u - layerBase;
                uint4 finalValues = layerParams(layers, layerBase, lastOffset);
                uint v4189 = lastOffset + 28u;
                uint v4191 = min(v4189, v4169) + layerBase;
                uint v4193 = min(v4169, (~layerBase));

                float v4243, v4244, v4245, v4246, v4247;
                float v4248, v4249;
                if ((v4193 >= 27u) && (v4189 <= (v4193 - 27u)))
                {
                    float4 v4232 = layers.Load<float4>(v4191);
                    float3 v4238 = layers.Load<float3>((v4191 + 16u));
                    v4243 = v4232.x;
                    v4244 = v4232.y;
                    v4245 = v4232.z;
                    v4246 = v4232.w;
                    v4247 = v4238.x;
                    v4248 = v4238.y;
                    v4249 = v4238.z;
                }
                else
                {
                    float v4199 = layers.Load<float>(v4191);
                    float v4204 = layers.Load<float>((min((v4189 + 4u), v4169) + layerBase));
                    float v4209 = layers.Load<float>((min((v4189 + 8u), v4169) + layerBase));
                    float v4214 = layers.Load<float>((min((v4189 + 12u), v4169) + layerBase));
                    float v4219 = layers.Load<float>((min((v4189 + 16u), v4169) + layerBase));
                    float v4224 = layers.Load<float>((min((v4189 + 20u), v4169) + layerBase));
                    float v4229 = layers.Load<float>((min((v4189 + 24u), v4169) + layerBase));
                    v4243 = v4199;
                    v4244 = v4204;
                    v4245 = v4209;
                    v4246 = v4214;
                    v4247 = v4219;
                    v4248 = v4224;
                    v4249 = v4229;
                }
                uint v4251 = mad(0xc083c5u, (v4152 & 0xffffffu), v4150);
                uint v4254 = mad(0xc083c5u, (v4251 & 0xffffffu), v4152);
                uint v4260 = (v4254 >> 12u) ^ v4254;
                uint v4264 = mad(0xc083c5u, (v4260 & 0xffffffu), ((v4251 >> 12u) ^ v4251));
                float v4265 = mad(basisY.z, v4126, mad(basisY.y, v4123, (v4122 * basisY.x)));
                float v4266 = mad(basisZ.z, v4126, mad(basisZ.y, v4123, (v4122 * basisZ.x)));
                uint v4267 = v4264 & 0xffffffu;
                uint v4268 = mad(0xc083c5u, v4267, v4260);
                float v4278 = f16tof32(finalValues.y);
                float2 v4286 = layers.Load<float2>((min((lastOffset + 56u), v4169) + layerBase));
                float v4292 = layers.Load<float>((min((lastOffset + 64u), v4169) + layerBase));
                float v4294 = select(v2290, v4139, 0.0f);
                float v4299 = select(v2291, select((v4265 == 0.0f), 0.0f, (v2295 * v4265)), 0.0f);
                float2 v4304 = layers.Load<float2>((min((lastOffset + 68u), v4169) + layerBase));
                float v4310 = layers.Load<float>((min((lastOffset + 76u), v4169) + layerBase));
                float v4312 = mad(1.1920929e-07f, float(((0xffffffu & v4268) ^ (v4268 >> 12u))), -1.0f);
                float v4315 = select(v2302, select((v4266 == 0.0f), 0.0f, (v2301 * v4266)), 0.0f);
                float v4316 = mad(v4315, v4315, mad(v4299, v4299, (v4294 * v4294)));
                float v4317 = mad(1.1920929e-07f, float((v4267 ^ (v4264 >> 12u))), -1.0f);
                float v4320 = sqrt(v4316);
                float v4329 = rsqrt(mad(v4317, v4317, (v4312 * v4312)));
                float v4331 = v4320 - v4278;
                float v4336 = rsqrt(v4316);
                float v4340 = select((v4331 == 0.0f), 0.0f, (v4331 * rcp((f16tof32((finalValues.y >> 16u)) - v4278))));
                float v4342 = (f16tof32((finalValues.z >> 16u)) * 0.01f) * v2923;
                float v4343 = (f16tof32(finalValues.z) * 0.01f) * v2923;
                float v4344 = 5.9604645e-08f * (float(((0xffffffu & v4147) ^ (v4147 >> 12u))) + v2322);
                float v4347 = select((v4312 == 0.0f), 0.0f, (v4312 * v4329));
                float v4348 = 5.9604645e-08f * (v4154 + v2320);
                float v4351 = select((v4317 == 0.0f), 0.0f, (v4317 * v4329));
                float v4353 = saturate(mad((local.z - v4292), v4310, mad(v4304.x, (local.x - v4286.x), (v4304.y * (local.y - v4286.y)))));
                float v4356 = f16tof32((finalValues.x >> 16u)) * saturate(v4340);
                float4 v4361 = tex2.SampleLevel(profileSampler, float2(mad(v4343, v4351, v4348), mad(v4343, v4347, v4344)), 0.0f);
                float4 v4366 = tex2.SampleLevel(profileSampler, float2(mad(v4342, v4351, v4348), mad(v4342, v4347, v4344)), 0.0f);
                bool v4370 = 0.0001f < v4320;
                float4 endCurve = asfloat(windProfiles[(lastFlags >> 8u) & 7u]);
                float v4400 = f16tof32(finalValues.w);
                float v4403 = v4353 * v4353;
                float v4405 = select(v4370, select((v4299 == 0.0f), 0.0f, (v4299 * v4336)), 0.0f);
                float v4410 = mad(v4356, (f16tof32((finalValues.w >> 16u)) - v4400), v4400);
                float v4411 = select(v4370, select((v4294 == 0.0f), 0.0f, (v4294 * v4336)), 0.0f);
                float v4415 = v4243 * v4356;
                float v4421 = select(v4370, select((v4315 == 0.0f), 0.0f, (v4315 * v4336)), 0.0f);
                float v4422 = mad(v4246, v4421, mad(v4244, v4411, (v4245 * v4405)));
                float v4425 = mad(v4403, endCurve.w, endCurve.z) * v4353;
                float v4426 = mad(((v4366.y - v4361.y) * 2.0f), v4356, mad(v4361.y, 2.0f, -1.0f)) * v4410;
                float v4427 = mad(v4422, v4415, (mad(((v4366.x - v4361.x) * 2.0f), v4356, mad(v4361.x, 2.0f, -1.0f)) * v4410));
                float v4429 = endCurve.x * v4403;
                float v4432 = select((v4425 == 0.0f), 0.0f, (v4425 * rcp(max(0.0001f, layerHeight))));
                float v4433 = mad(mad(v4249, v4421, mad(v4247, v4411, (v4248 * v4405))), v4415, v4426);
                float v4436 = mad(endCurve.y, (v4403 * v4403), v4429);
                float v4438 = v4432 * v4427;
                float v4439 = v4432 * v4433;
                float v4441 = v4436 * v4427;
                float v4442 = v4436 * v4433;
                float v4443 = mad(v4438, v4438, 1.0f);
                float v4445 = mad(v4439, v4439, 1.0f);
                float v4449 = mad(v4249, v4245, (-(v4248 * v4246)));
                float v4451 = mad(v4247, v4246, (-(v4249 * v4244)));
                float v4454 = mad(v4248, v4244, (-(v4247 * v4245)));
                float v4464 = -1.0f + sqrt(v4443);
                float v4467 = rsqrt(v4443);
                bool v4473 = 0.001f < abs(v4439);
                float v4475 = rsqrt(v4445);
                float v4477 = select((0.001f < abs(v4438)), (select((v4441 == 0.0f), 0.0f, (v4441 * rcp(v4438))) * v4464), 0.0f);
                float v4479 = mad(v4477, v4454, (-(v4246 * v4441)));
                float v4481 = mad(v4477, v4449, (-(v4244 * v4441)));
                float v4483 = mad(v4477, v4451, (-(v4245 * v4441)));
                float v4487 = select(v4473, (select((v4442 == 0.0f), 0.0f, (v4442 * rcp(v4439))) * (-1.0f + sqrt(v4445))), 0.0f);
                float v4500 = -mad(v4487, v4454, (-(v4249 * v4442)));
                float v4502 = mad(v4500, v4475, (-select((v4479 == 0.0f), 0.0f, (v4479 * v4467))));
                float v4503 = -mad(v4487, v4451, (-(v4248 * v4442)));
                float v4505 = mad(v4503, v4475, (-select((v4483 == 0.0f), 0.0f, (v4483 * v4467))));
                float v4506 = -mad(v4487, v4449, (-(v4247 * v4442)));
                float v4508 = mad(v4506, v4475, (-select((v4481 == 0.0f), 0.0f, (v4481 * v4467))));
                v4517 = mad((v3125 - v4502), v1143, v4502);
                v4518 = mad((v3123 - v4505), v1143, v4505);
                v4519 = mad((v3124 - v4508), v1143, v4508);
            }
            else
            {
                v4517 = v3125;
                v4518 = v3123;
                v4519 = v3124;
            }
        }
        float v4521 = skinned.y + v4518;
        float v4522 = skinned.z + v4517;
        uint4 auxViews = descriptors.Load4((meshTable + 32u));
        bool v4531 = asint(auxViews.x) < 0;
        ByteAddressBuffer v4539 = ResourceDescriptorHeap[min(select(v4531, 606783u, (auxViews.x & 0xfffffffu)), 999999u)];
        uint v4540 = v4539.Load((((instance >> 5u) << 2u) + select(v4531, (auxViews.x << 4u), ((auxViews.x >> 26u) & 12u))));
        float v4542 = skinned.x + v4519;
        bool v4544 = asint(auxViews.w) < 0;
        uint projectionBase = select(v4544, (auxViews.w << 4u), 0u);
        ByteAddressBuffer projection = ResourceDescriptorHeap[min(select(v4544, 606783u, (auxViews.w & 0xfffffffu)), 999999u)];
        float3 origin = projection.Load<float3>((projectionBase + 400u));
        float4 clipX = projection.Load<float4>((projectionBase + 464u));
        float4 clipY = projection.Load<float4>((projectionBase + 480u));
        float4 clipZ = projection.Load<float4>((projectionBase + 496u));
        float4 clipW = projection.Load<float4>((projectionBase + 512u));
        float v4587 = mad(v4522, basisZ.x, mad(v4521, basisY.x, (v4542 * basisX.x))) + v693;
        float v4588 = mad(v4522, basisZ.y, mad(v4521, basisY.y, (v4542 * basisX.y))) + v692;
        float v4593 = trunc((0.03125f * origin.x));
        float v4601 = trunc((0.03125f * origin.y));
        float relativeX = mad(-32.0f, (v4593 - v687), mad(32.0f, v4593, ((v635.x + v4587) - origin.x)));
        float relativeY = mad(-32.0f, (v4601 - v686), mad(32.0f, v4601, ((v635.y + v4588) - origin.y)));
        float relativeZ = (mad(v4522, basisZ.z, mad(v4521, basisY.z, (v4542 * basisX.z))) + v697) - (origin.z - v635.z);
        uint hideVertex = v4540 & (1u << (v543 & 31u));
        fallbackTriangle = hideVertex;
        vertex.uv = asfloat(uvBits);
        vertex.tex0 = float3(relativeX, relativeY, relativeZ);
        float4 clip = clipW + mad(clipZ, relativeZ, mad(clipY, relativeY, clipX * relativeX));
        vertex.position = hideVertex != 0u ? float4(0, 0, 0, 1) : clip;
    }

    uint packedTriangle;
    if (tid < triangleCount)
    {
        // Read three packed seven-bit indices and add the batch vertex offset.
        uint v4667 = min((((localTriangle + (((meshRecord.x << 1u) & 0x10000u) | (meshRecord.y >> 16u))) << 2u) + triangleBase), (0x7fffffc0u - meshBase));
        uint v4672 = meshData.Load((v4667 + meshBase));
        uint v4682 = ((127u & v4672) + vertexBase) | ((((v4672 >> 7u) & 127u) + vertexBase) << 10u);
        packedTriangle = v4682 | ((((v4672 >> 14u) & 127u) + vertexBase) << 20u);
    }
    else
    {
        packedTriangle = fallbackTriangle;
    }

    // The count test already bounds both outputs to 128. A malformed batch
    // emits one degenerate primitive, as in the original count fallback.
    bool invalid = (waveVertices - 1u >= 128u) || (waveTriangles - 1u >= 128u);
    uint numVertices = invalid ? 1u : waveVertices;
    uint numTriangles = invalid ? 1u : waveTriangles;
    SetMeshOutputCounts(numVertices, numTriangles);
    if (tid < numTriangles)
    {
        uint3 indices = (packedTriangle >> uint3(0, 10, 20)) & 1023u;
        bool reject = invalid || asint(packedTriangle) < 0 || any(indices >= numVertices);
        tris[tid] = reject ? uint3(0, 0, 0) : indices;
    }
    if (!invalid && tid < numVertices)
        verts[tid] = vertex;
}
