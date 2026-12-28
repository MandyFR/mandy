// LEONIDA_NATIVE_C962201C. One meshlet per group, paired with e5e9af2bbd2c006a.
// Emit each triangle once, directly from its three 7-bit indices. The index
// work is independent of the vertex and the two UV rows share a lookup.
#include "words.hlsli"

cbuffer Roots : register(b0) { uint4 ud[5]; }
ByteAddressBuffer tables : register(t252, space1);
ByteAddressBuffer streams : register(t3, space1);
ByteAddressBuffer mesh : register(t0, space2);

struct Vertex
{
    float4 position : SV_Position;
    float4 colour : COLOR0;
    float4 tint : COLOR1;
    float2 uv : TEXCOORD0;
    float scale : TEXCOORD9;
    float3 normal : TEXCOORD1;
    float4 tangent : TEXCOORD4;
    float3 world : TEXCOORD3;
};

uint streamAt(uint header, uint index)
{
    return ((header >> 3) & 60u) * index + ((header >> 7) & 33554428u);
}

// The signed short conversion uses two rounded products, including at the fold.
float decodeShort(int value)
{
    precise float f = float(abs(value));
    precise float decoded = f * 3.05175781e-5f + f * 9.31350996e-10f;
    return value <= -32767 ? -1.0f : value >= 32767 ? 1.0f : value < 0 ? -decoded : decoded;
}

float3 unfold(float2 xy)
{
    float z = (1.0f - abs(xy.x)) - abs(xy.y);
    return float3(folded(xy, z), z);
}

void frame(uint word, out float3 n, out float3 t)
{
    if ((word & 0x80000000u) == 0)
    {
        n = unfold(mad(0.00784313772f, float2(word & 255, bits(word, 8, 8)), -1.0f));
        t = unfold(mad(0.0157480314f, float2(bits(word, 16, 7), bits(word, 23, 7)), -1.0f));
        n *= rsqrt(max(len2(n), TINY));
        t *= rsqrt(max(len2(t), TINY));
        return;
    }

    float3 axis = unfold(mad(0.00195503421f, float2(word & 1023, bits(word, 10, 10)), -1.0f));
    float inv = rsqrt(len2(axis));
    n = mul0(axis, inv);
    float signZ = n.z >= 0.0f ? 1.0f : -1.0f;
    float angle = mad(float(bits(word, 20, 10)), 0.00614192151f, -3.14159274f);
    float turns = mad(angle, 0.159154937f, -trunc(0.159154937f * angle));
    float phase = (turns - round(turns)) * 6.28318548f;
    float sn = sin(phase), cs = cos(phase);
    float q = 1.0f / mad(inv, axis.z, signZ);
    float sx = signZ * n.x, yq = mul0(n.y, q), xyq = mad(yq, n.x, -0.0f);
    t = float3(mad(mad(mul0(n.x, q), sx, -1.0f), cs, -(xyq * sn)),
               mad(signZ * xyq, cs, -(mad(yq, n.y, -signZ) * sn)),
               mad(sx, cs, -(n.y * sn)));
}

float3 uvRow(Buf rows, uint offset)
{
    // Each dword saturates independently near the end of a raw view.
    uint limit = 0x7fffffc0u - rows.base;
    return asfloat(uint3(rows.L(min(offset, limit)), rows.L(min(offset + 4, limit)), rows.L(min(offset + 8, limit))));
}

[numthreads(128, 1, 1)]
[outputtopology("triangle")]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID,
          out vertices Vertex verts[128], out indices uint3 tris[128])
{
    uint zero = ud[4].y;
    uint3 slots = (ud[2 + zero].xyz >> 5) << 2;
    uint2 material = ud[3 + zero].yz;
    uint base = (ud[4 + zero].z >> 28) & 12;
    uint2 header = mesh.Load2(base);
    uint gid = group.x & 0x1ffffffu;
    uint piece;
    if ((material.x & 0x10000000u) != 0)
    {
        Buffer<float4> list = ResourceDescriptorHeap[material.x & 1023u];
        piece = WaveReadLaneFirst(asuint(list[((material.x >> 6) & 2097136u) + gid].x)) & 65535u;
    }
    else piece = gid < (header.x & 131071u) ? gid : 0;

    uint2 desc = mesh.Load2(base + (piece << 4) + 12);
    uint nv = (desc.x & 127u) + 1, np = bits(desc.x, 7, 7) + 1;
    uint indicesAt = ((header.x << 4) & 2097136u) | 12u;
    SetMeshOutputCounts(nv, np);
    if (tid < np)
    {
        uint first = ((desc.x << 1) & 65536u) | (desc.y >> 16);
        uint tri = mesh.Load(base + indicesAt + 4 * (first + tid));
        uint3 ids = uint3(tri, tri >> 7, tri >> 14) & 127u;
        tris[tid] = all(ids < nv) ? ids : uint3(0, 0, 0);
    }
    if (tid >= nv) return;

    uint firstVertex = ((desc.x << 2) & 65536u) | (desc.y & 65535u);
    uint at = 2 * (firstVertex + tid) + indicesAt + 4 * header.y;
    uint packed = mesh.Load(min((at & 0x7ffffffcu) + base, 0x7fffffc0u));
    uint index = (at & 2) != 0 ? packed >> 16 : packed & 65535u;

    uint4 h = streams.Load4(0);
    float4 origin = streams.Load<float4>(96), scale = streams.Load<float4>(112);
    uint4 entries = tables.Load4(slots.x + 344);
    uint2 matrices = tables.Load2(slots.y + 16);
    Buf world = buf(matrices.x), camera = cbv(matrices.y);
    Buf list = buf(entries.x), props = buf(entries.w), shades = buf(tables.Load(slots.x + 292));
    uint prop = buf(tables.Load(slots.y + 4)).L(20) * 48u;
    uint2 data = props.L2(min(prop, 0x7fffffc0u - props.base));
    uint textureId = list.L(min(material.y + 20, 0x7fffffc0u - list.base));
    float3 params = asfloat(cbv(tables.Load(slots.z)).L3(0));
    float4 m0 = asfloat(world.L4(0)), m1 = asfloat(world.L4(16));
    float4 m2 = asfloat(world.L4(32)), m3 = asfloat(world.L4(48));
    float4 c0 = asfloat(camera.L4(352)), c1 = asfloat(camera.L4(368));
    float4 c2 = asfloat(camera.L4(384)), c3 = asfloat(camera.L4(400));

    uint2 pw = streams.Load2(streamAt(h.x, index));
    float3 pos = mad(float3(pw.x >> 8, (pw.x & 255u) | ((pw.y << 8) & 0xffff00u), pw.y >> 16),
                     scale.xyz, origin.xyz);
    uint order = asuint(origin.w);
    pos = order == 0 ? pos.zyx : order == 1 ? pos.yzx : pos.xyz;
    float4 p = mad(m2, pos.z, mad(m1, pos.y, m0 * pos.x)) + m3;
    Vertex v;
    v.position = mad(c3, p.w, mad(c2, p.z, mad(c1, p.y, c0 * p.x)));
    v.world = p.xyz;
    v.scale = sqrt(mad(m0.z, m0.z, mad(m0.y, m0.y, m0.x * m0.x)));

    uint colourAt = streamAt(h.y, index);
    if ((h.y & 15) == 6)
    {
        uint rgba = streams.Load(colourAt);
        v.colour = float4(unorm8(rgba & 255), unorm8(bits(rgba, 8, 8)), unorm8(bits(rgba, 16, 8)), unorm8(rgba >> 24));
    }
    else v.colour = streams.Load<float4>(colourAt);

    Texture1D<float4> palette = ResourceDescriptorHeap[min(textureId & 0x07ffffffu, 606782u)];
    uint width, levels;
    palette.GetDimensions(0, width, levels);
    width = ((width - 1) & 65535u) + 1;
    uint shift = width & 7u, rows = width >> (8 - shift);
    float shade = asfloat(shades.L(min(shades.base + ((data.x & 65535) << 3), 0x7fffffc0u) - shades.base));
    uint row = uint(float(int(uint(shade < 0.0f ? params.x : shade))));
    uint column = uint(mad(255.0f, v.colour.b, 0.5f));
    v.tint = palette.Load(int2((row >= rows ? rows - 1 : row) * (256u >> shift) + column, 0));

    uint uvAt = streamAt(h.w, index);
    float2 uv;
    if ((h.w & 15u) == 2) uv = streams.Load<float2>(uvAt);
    else
    {
        uint word = streams.Load(uvAt);
        uv = scale.w * float2(decodeShort(int(word << 16) >> 16), decodeShort(int(word) >> 16));
    }
    float3 u = float3(1, 0, 0), w = float3(0, 1, 0);
    if (!(params.z < 0.0f))
    {
        Buf transforms = buf(tables.Load(slots.x + 192));
        uint offset = (data.y >> 16) * 96u + uint(params.z) * 12u;
        u = uvRow(transforms, offset);
        w = uvRow(transforms, offset + 48);
    }
    v.uv = mad(float2(u.x, w.x), uv.x, mad(float2(u.y, w.y), uv.y, float2(u.z, w.z)));

    uint nw = streams.Load(streamAt(h.z, index));
    float3 n, t;
    frame(nw, n, t);
    if (len2(n) < 0.1f) n = float3(0, 0, 1);
    n = mad(m2.xyz, n.z, mad(m1.xyz, n.y, m0.xyz * n.x));
    t = mad(m2.xyz, t.z, mad(m1.xyz, t.y, m0.xyz * t.x));
    v.normal = halves(n * rsqrt(len2(n)));
    v.tangent = float4(halves(t), (nw & 0x40000000u) != 0 ? -1.0f : 1.0f);
    verts[tid] = v;
}
