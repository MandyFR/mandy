// 792314eae4f7da77, mesh. Two palette rows, four UV sets and three tangent frames.
// The translation lists t255,space1 but never creates a handle for it.
#define RIGID_HELPERS_ONLY
#include "b7a81f5b96f4ca93.mesh.hlsl"

#ifndef LEONIDA_NATIVE_7923_DIRECT_TRIANGLES
#define LEONIDA_NATIVE_7923_DIRECT_TRIANGLES 1
#endif
#ifndef LEONIDA_NATIVE_7923_JOIN_TABLES
#define LEONIDA_NATIVE_7923_JOIN_TABLES 1
#endif
#ifndef LEONIDA_NATIVE_7923_SIGNED_UV
#define LEONIDA_NATIVE_7923_SIGNED_UV 1
#endif
#ifndef LEONIDA_NATIVE_7923_UNORM_ENDPOINTS
#define LEONIDA_NATIVE_7923_UNORM_ENDPOINTS 1
#endif

struct Vertex {
    precise float4 pos : SV_Position;
    float4 color : COLOR0;
    float4 mixMask : COLOR1;
    float4 tint : COLOR2;
    nointerpolation float4 layer : COLOR3;
    float4 uv : TEXCOORD0;
    float3 detail : TEXCOORD1;
    float scale : TEXCOORD9;
    nointerpolation float2 layerUV : TEXCOORD2;
    float3 world : TEXCOORD3;
    float3 normal : TEXCOORD4;
    float3 tangent : TEXCOORD5;
    float3 bitangent : TEXCOORD6;
    float3 tangent1 : TEXCOORD7;
    float3 bitangent1 : TEXCOORD8;
    float3 tangent2 : TEXCOORD22;
    float3 bitangent2 : TEXCOORD23;
    float4 prev : TEXCOORD19;
};

float2 readUV(uint stream, uint vertex, float scale) {
    const uint at = place(stream, vertex);
    [branch] if ((stream & 15) == 2) return vertices_.Load<float2>(at);
    const uint w = vertices_.Load(at);
    const int2 s = int2((int)(w << 16) >> 16, (int)w >> 16);
#if LEONIDA_NATIVE_7923_SIGNED_UV
    // Round-to-nearest is symmetric. The two products sum to exactly 1
    // at 32767, leaving just the negative endpoint to clamp.
    precise float2 f = float2(s);
    precise float2 uv = f * 3.05175781e-05 + f * 9.31350996e-10;
    return scale * max(uv, -1);
#else
    precise float2 uv = float2(snorm16(s.x), snorm16(s.y));
    return scale * uv;
#endif
}

float4 unpackColor(uint w) {
#if LEONIDA_NATIVE_7923_UNORM_ENDPOINTS
    return rgba(w);
#else
    return float4(unorm8(w & 255), unorm8(bits(w, 8, 8)), unorm8(bits(w, 16, 8)), unorm8(w >> 24));
#endif
}

float4 unpackFrame(uint w) {
#if LEONIDA_NATIVE_7923_UNORM_ENDPOINTS
    return secondFrame(w);
#else
    uint4 raw = (w >> uint4(0, 10, 20, 30)) & 1023;
    precise float4 f = float4(raw);
    precise float4 u = f * float4(0.0009765625.xxx, 0.33203125)
                    + f * float4(9.54606548e-07.xxx, 0.00130208337);
    return mad(select(raw == uint4(1023, 1023, 1023, 3), 1.0.xxxx, u), 2, -1);
#endif
}

uint3 triangleOf(Piece p, uint w) {
#if LEONIDA_NATIVE_7923_DIRECT_TRIANGLES
    // Seven bits per index and nv <= 128. One range test also handles
    // every invalid triangle that the translated export would zero.
    return p.indicesOf(w);
#else
    const uint packed = (w & 127) | ((w << 3) & 0x1fc00) | ((w << 6) & 0x7f00000);
    const uint3 indices = (packed >> uint3(0, 10, 20)) & 1023;
    const uint checked = max(indices.x, max(indices.y, indices.z)) >= p.nv ? 0x80000000u : packed;
    const uint3 t = (checked >> uint3(0, 10, 20)) & 1023;
    return (int)checked < 0 || any(t >= 128) || any(t >= p.nv) ? uint3(0, 0, 0) : t;
#endif
}

[numthreads(128, 1, 1)]
[outputtopology("triangle")]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID,
          out vertices Vertex verts[128], out indices uint3 tris[128]) {
    Vertex v = (Vertex)0;
    const uint zero = c[4].y;
    const uint2 draw = c[3 + zero].yz;
    const uint shift = (c[4 + zero].z >> 28) & 12;
    const uint2 head = promoted.Load2(shift);
    const uint index = pieceOf(draw.x, group.x, head.x);
    const Piece p = pieceAt(head, promoted.Load2(shift + 12 + (index << 4)), tid);

#if LEONIDA_NATIVE_7923_DIRECT_TRIANGLES
    SetMeshOutputCounts(p.nv, p.np);
    if (tid < p.np) tris[tid] = triangleOf(p, promoted.Load(shift + p.triAt));
    if (tid >= p.nv) return;
#else
    if (tid < p.nv) {
#endif
    const uint vtx = p.vertex(promoted.Load(min(shift + (p.vertexAt & 0x7ffffffc), LIMIT)));
    const uint4 h = vertices_.Load4(0), aux = vertices_.Load4(44);
    const uint4 lo = vertices_.Load4(96);
    const float4 scale = vertices_.Load<float4>(112);
    const uint3 a = (c[2 + zero].xyz >> 5) << 2;
    const uint4 meta = tables.Load4(a.x + 344);
    const uint instance = tables.Load(a.y + 4);
#if LEONIDA_NATIVE_7923_JOIN_TABLES
    const uint3 views = tables.Load3(a.y + 12);
#else
    const uint3 views = uint3(tables.Load(a.y + 12), tables.Load2(a.y + 16));
#endif
    const Buf props = buf(meta.w), world = buf(views.y), cam = cbv(views.z);
    const uint prop = props.L(min(buf(instance).L(20) * 48, LIMIT - props.base));
    const Palette lut = paletteOf(meta.x, draw.y + 4);
    const float fallback = row1(cbv(tables.Load(a.z)), 0);
    const float row = float(uint(rowOf(tables.Load(a.x + 292), prop, fallback)));

    const uint colorAt = place(h.y, vtx);
    float4 base;
    [branch] if ((h.y & 15) == 6) base = unpackColor(vertices_.Load(colorAt));
    else base = vertices_.Load<float4>(colorAt);
    const float4 mix = unpackColor(vertices_.Load(place(aux.y, vtx)));

    v.color = float4(lut.lookup(uint(row), base.b).rgb, base.a);
    v.tint = float4(lut.lookup(uint(1.0 + row), mix.a).rgb, base.a);
    v.mixMask = float4(mix.rg, base.rg);
    v.layer = unpackColor(vertices_.Load(place(aux.z, vtx)));
    v.uv = float4(readUV(h.w, vtx, scale.w), readUV(vertices_.Load(16), vtx, scale.w));
    v.detail = float3(readUV(aux.w, vtx, scale.w), mix.b);
    v.layerUV = readUV(vertices_.Load(60), vtx, scale.w);

    Rigid m;
    m.x = row3(world, 0);
    m.y = row3(world, 16);
    m.z = row3(world, 32);
    m.origin = row3(world, 48);
    const float3 local = localOf(h.x, vtx, lo, scale.xyz);
    v.world = m.origin + m.rotate(local);
    v.pos = project(cam, 352, v.world);
    v.scale = sqrt(mad(m.x.z, m.x.z, mad(m.x.y, m.x.y, m.x.x * m.x.x)));
    const float4 was = row4(world, 112) + mad(row4(world, 96), local.z,
                       mad(row4(world, 80), local.y, row4(world, 64) * local.x));
    v.prev = motion(project(cam, 416, was), views.x);

    const uint nw = vertices_.Load(place(h.z, vtx));
    float3 n, t;
    frameOf(nw, n, t);
    v.normal = unit(m.rotate(n));
    v.tangent = unit(m.rotate(t));
    v.bitangent = unit(crossed(v.tangent, v.normal, (nw & 0x40000000) ? -1 : 1));
    float4 t1 = unpackFrame(vertices_.Load(place(aux.x, vtx)));
    float4 t2 = unpackFrame(vertices_.Load(place(vertices_.Load(72), vtx)));
    v.tangent1 = unit(m.rotate(t1.xyz));
    v.bitangent1 = unit(crossed(v.tangent1, v.normal, t1.w));
    v.tangent2 = unit(m.rotate(t2.xyz));
    v.bitangent2 = unit(crossed(v.tangent2, v.normal, t2.w));
#if !LEONIDA_NATIVE_7923_DIRECT_TRIANGLES
    }
    SetMeshOutputCounts(p.nv, p.np);
    if (tid < p.np) tris[tid] = triangleOf(p, promoted.Load(shift + p.triAt));
    if (tid >= p.nv) return;
#endif
    verts[tid] = v;
}
