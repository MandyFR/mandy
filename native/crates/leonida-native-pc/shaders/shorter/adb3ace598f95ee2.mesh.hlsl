// adb3ace598f95ee2, mesh. Rigid geometry with a clip plane and a 10:10:10 normal.
#define RIGID_HELPERS_ONLY
#define NOUGHT c[4].x
#include "b7a81f5b96f4ca93.mesh.hlsl"

struct Out {
    precise float4 pos : SV_Position;
    precise float4 plane : SV_ClipDistance0;
    float2 uv : TEXCOORD0;
    float3 at : TEXCOORD3;
    float3 normal : TEXCOORD4;
    float4 prev : TEXCOORD8;
};

[numthreads(128, 1, 1)]
[outputtopology("triangle")]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID, out vertices Out verts[128], out indices uint3 tris[128]) {
    const uint a1 = (ROOT(2).y >> 5) << 2, shift = (ROOT(4).y >> 28) & 12;
    const uint4 streams = tables.Load4(a1 + 8);
    const uint wPlane = tables.Load(a1 + 24);
    const Buf mesh = buf(streams.x), cam = cbv(streams.w);
    const Piece p = tablePiece(mesh, group.x, tid);

    SetMeshOutputCounts(p.nv, p.np);
    if (tid < p.np) tris[tid] = p.indicesOf(mesh.L(min(p.triAt, LIMIT - mesh.base)));
    if (tid >= p.nv) return;

    const uint vtx = vertexOf(mesh, p);
    const uint4 h = vertices_.Load4(0), lo = vertices_.Load4(96);
    const float4 scale = vertices_.Load<float4>(112);
    const float3 local = localOf(h.x, vtx, lo, scale.xyz);
    const uint nw = vertices_.Load(place(h.z, vtx));
    const Rigid m = rigidAt(shift);
    Out v;
    v.uv = uvOf(h.w, vtx, scale.w);
    v.at = m.origin + m.rotate(local);
    v.pos = project(cam, 352, v.at);
    v.plane = float4(planeDistance(row4(cbv(wPlane), 0), v.pos), 0, 0, 0);
    v.normal = m.rotate(secondFrame(nw).xyz);
    v.prev = motion(project(cam, 416, previousAt(shift, local)), streams.y);
    verts[tid] = v;
}
