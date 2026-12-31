// ea2eadde55090b27, mesh. Two rows of a colour palette and two normalized tangent frames.
#define RIGID_HELPERS_ONLY
#include "b7a81f5b96f4ca93.mesh.hlsl"

struct Out {
    precise float4 pos : SV_Position;
    float4 c0 : COLOR0;
    float4 c1 : COLOR1;
    float4 c2 : COLOR2;
    float4 uv : TEXCOORD0;
    float3 uv2 : TEXCOORD1;
    float scale : TEXCOORD9;
    float3 at : TEXCOORD3;
    float3 normal : TEXCOORD4;
    float3 tangent : TEXCOORD5;
    float3 bitangent : TEXCOORD6;
    float3 tangent2 : TEXCOORD7;
    float3 bitangent2 : TEXCOORD8;
    float4 prev : TEXCOORD19;
};

[numthreads(128, 1, 1)]
[outputtopology("triangle")]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID, out vertices Out verts[128], out indices uint3 tris[128]) {
    const uint a0 = (ROOT(2).x >> 5) << 2, a1 = (ROOT(2).y >> 5) << 2, a2 = (ROOT(2).z >> 5) << 2;
    const uint shift = (ROOT(4).z >> 28) & 12;
    const uint4 meta = tables.Load4(a0 + 344), streams = tables.Load4(a1 + 4);
    const uint wCam = tables.Load(a1 + 20), wRow = tables.Load(a0 + 292), wK = tables.Load(a2);
    const Piece p = promotedPiece(group.x, tid, shift);

    SetMeshOutputCounts(p.nv, p.np);
    if (tid < p.np) tris[tid] = p.indicesOf(promoted.Load(shift + p.triAt));
    if (tid >= p.nv) return;

    const uint vtx = p.vertex(promoted.Load(min(shift + (p.vertexAt & 0x7ffffffc), LIMIT)));
    const uint4 h = vertices_.Load4(0), h44 = vertices_.Load4(44), lo = vertices_.Load4(96);
    const uint h16 = vertices_.Load(16);
    const float4 scale = vertices_.Load<float4>(112);
    const Palette lut = paletteOf(meta.x, ROOT(3).z + 4);
    const Buf props = buf(meta.w), world = buf(streams.w), cam = cbv(wCam);
    const uint prop = props.L(min(buf(streams.x).L(20) * 48, LIMIT - props.base));
    const float row = (float)(uint)rowOf(wRow, prop, row1(cbv(wK), 0));
    const float3 local = localOf(h.x, vtx, lo, scale.xyz);
    const uint nw = vertices_.Load(place(h.z, vtx)), sw = vertices_.Load(place(h44.x, vtx));
    const float4 col = colorOf(h.y, vtx), col1 = rgba(vertices_.Load(place(h44.y, vtx)));

    Out v;
    v.c0 = float4(lut.lookup((uint)row, col.z).rgb, col.w);
    v.c1 = float4(col1.xy, col.xy);
    v.c2 = float4(lut.lookup((uint)(row + 1), col1.w).rgb, col.w);
    v.uv = float4(uvOf(h.w, vtx, scale.w), uvOf(h16, vtx, scale.w));
    v.uv2 = float3(uvOf(h44.w, vtx, scale.w), col1.z);

    const Rigid m = {row3(world, 0), row3(world, 16), row3(world, 32), row3(world, 48)};
    v.scale = sqrt(mad(m.x.z, m.x.z, mad(m.x.y, m.x.y, m.x.x * m.x.x)));
    v.at = m.origin + m.rotate(local);
    v.pos = project(cam, 352, v.at);
    const float4 was = row4(world, 112) + mad(row4(world, 96), local.z,
                       mad(row4(world, 80), local.y, row4(world, 64) * local.x));
    v.prev = motion(project(cam, 416, was), streams.z);

    float3 n, t;
    frameOf(nw, n, t);
    const float4 second = secondFrame(sw);
    v.normal = unit(m.rotate(n));
    v.tangent = unit(m.rotate(t));
    v.tangent2 = unit(m.rotate(second.xyz));
    v.bitangent = unit(crossed(v.tangent, v.normal, (nw & 0x40000000) ? -1 : 1));
    v.bitangent2 = unit(crossed(v.tangent2, v.normal, second.w));
    verts[tid] = v;
}
