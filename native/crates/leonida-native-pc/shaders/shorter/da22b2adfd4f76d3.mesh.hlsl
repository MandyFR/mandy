// da22b2adfd4f76d3, mesh. Two tangent frames, a clip plane and distance fades.
#define RIGID_HELPERS_ONLY
#include "b7a81f5b96f4ca93.mesh.hlsl"

struct Out {
    precise float4 pos : SV_Position;
    precise float4 plane : SV_ClipDistance0;
    float4 c0 : COLOR0;
    float4 c1 : COLOR1;
    float4 c2 : COLOR2;
    float c3 : COLOR3;
    float2 uv2 : TEXCOORD1;
    float fade : TEXCOORD15;
    float4 uv : TEXCOORD0;
    float3 normal : TEXCOORD2;
    float distanceFade : TEXCOORD16;
    float3 at : TEXCOORD3;
    float3 tangent : TEXCOORD4;
    float3 bitangent : TEXCOORD5;
    float3 tangent2 : TEXCOORD6;
    float3 bitangent2 : TEXCOORD7;
    float3 view : TEXCOORD8;
    float2 view2 : TEXCOORD10;
    float4 prev : TEXCOORD14;
};

float along(float3 v, float3 at) { return mad(v.z, at.z, mad(v.x, at.x, v.y * at.y)); }

[numthreads(128, 1, 1)]
[outputtopology("triangle")]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID, out vertices Out verts[128], out indices uint3 tris[128]) {
    const uint a1 = (ROOT(2).y >> 5) << 2, shift = (ROOT(4).z >> 28) & 12;
    // Reuse the same mesh descriptor and header for direct and indirect groups.
    const Buf mesh = buf(tables.Load(a1 + 12));
    const uint4 streams = tables.Load4(a1 + 20);
    const uint wPlane = tables.Load(a1 + 36);
    const Buf cam = cbv(streams.w);
    const Piece p = tablePiece(mesh, group.x, tid);

    SetMeshOutputCounts(p.nv, p.np);
    if (tid < p.np) tris[tid] = p.indicesOf(mesh.L(min(p.triAt, LIMIT - mesh.base)));
    if (tid >= p.nv) return;

    const uint vtx = vertexOf(mesh, p);
    const uint4 h = vertices_.Load4(0), h44 = vertices_.Load4(44), lo = vertices_.Load4(96);
    const uint h16 = vertices_.Load(16);
    const float4 scale = vertices_.Load<float4>(112);
    const float3 local = localOf(h.x, vtx, lo, scale.xyz);
    const uint nw = vertices_.Load(place(h.z, vtx)), sw = vertices_.Load(place(h44.x, vtx));
    const uint col1 = vertices_.Load(place(h44.y, vtx)), col2 = vertices_.Load(place(h44.z, vtx));

    Out v;
    v.uv = float4(uvOf(h.w, vtx, scale.w), uvOf(h16, vtx, scale.w));
    v.uv2 = uvOf(h44.w, vtx, scale.w);
    v.c0 = colorOf(h.y, vtx);
    v.c1 = rgba(col1);
    v.c2 = rgba(col2);
    // Round(255 * unorm8(byte)) is the byte for every input, including 255.
    v.c2.z = (float)bits(col2, 16, 4) * 0.0666666701;
    v.c3 = (float)bits(col2, 20, 4) * 0.0666666701;

    const Rigid m = rigidAt(shift);
    v.at = m.origin + m.rotate(local);
    v.pos = project(cam, 352, v.at);
    v.plane = float4(planeDistance(row4(cbv(wPlane), 0), v.pos), 0, 0, 0);
    v.prev = motion(project(cam, 416, previousAt(shift, local)), streams.x);

    float3 n, t;
    frameOf(nw, n, t);
    const float4 second = secondFrame(sw);
    v.normal = m.rotate(n);
    v.tangent = m.rotate(t);
    v.tangent2 = m.rotate(second.xyz);
    v.bitangent = crossed(v.tangent, v.normal, (nw & 0x40000000) ? -1 : 1);
    v.bitangent2 = crossed(v.tangent2, v.normal, second.w);
    v.view = float3(along(v.tangent, v.at), along(v.bitangent, v.at), along(v.normal, v.at));
    v.view2 = float2(along(v.tangent2, v.at), along(v.bitangent2, v.at));

    // The two length calculations accumulate x and y in opposite orders.
    const float r2 = mad(v.at.z, v.at.z, mad(v.at.y, v.at.y, v.at.x * v.at.x));
    const float3 dir = v.at * rsqrt(max(r2, TINY));
    const float d = sqrt(r2) - 3;
    v.fade = saturate(mad(d, -0.0666666701, 1)) * (1 - v.c2.x);
    v.distanceFade = mad(0.200000003, abs(len2(dir)), 0.800000012 * saturate(0.0666666701 * d));
    verts[tid] = v;
}
