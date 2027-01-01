// da22b2adfd4f76d3, mesh. Two tangent frames, a clip plane and distance fades.
//
// NVIDIA's cards hold few mesh groups at a time, and run one 32 threads at a time. So a group here is one wave, whose threads take four vertices and four
// triangles each, and its reads stand in stages in front of the work: the tables and heads; what they name; the piece; the numbers of the vertices; all words
// of the four. What the whole draw has in common is read by 32 threads, not by 128, and nobody waits a second time for what another vertex waited for.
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

// Numbers of 8, 10 and 16 bits as the pack makes them, one product each.
float4 fromBytes(uint w) { return asfloat(0x3b808081u) * float4((w >> uint4(0, 8, 16, 24)) & 255); }
float4 frameFrom(uint w) { return mad(float4(asfloat(0x3a802008u) * float3((w >> uint3(0, 10, 20)) & 1023), 0.333333343 * (float)(w >> 30)), 2, -1); }

// What a vertex has in the streams.
struct Words { uint2 at, uv0, uv1, uv2; uint4 colour; uint frame, frame2, colour1, colour2; };

float3 localFrom(uint2 w, uint4 lo, float3 scale) {
    const uint3 xyz = uint3(w.x >> 8, (w.x & 255) | ((w.y << 8) & 16776960u), w.y >> 16);
    precise float3 p = mad(float3(xyz), scale, asfloat(lo.xyz));
    return lo.w == 0 ? p.zyx : lo.w == 1 ? p.yzx : p;
}
float2 uvFrom(uint head, uint2 w, float scale) {
    const float2 f = float2((int)(w.x << 16) >> 16, (int)w.x >> 16);
    precise float2 uv = scale * max(-1, f * 3.05175781e-05 + f * 9.31350996e-10);
    return (head & 15) == 2 ? asfloat(w) : uv;
}

struct Rows4 {
    float4 x, y, z, w;
    float4 of(float3 p) { return w + mad(z, p.z, mad(y, p.y, x * p.x)); }
};
Rows4 rows4(Buf b, uint at) {
    Rows4 r;
    r.x = row4(b, at); r.y = row4(b, at + 16); r.z = row4(b, at + 32); r.w = row4(b, at + 48);
    return r;
}

[numthreads(32, 1, 1)]
[outputtopology("triangle")]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID, out vertices Out verts[128], out indices uint3 tris[128]) {
    const uint a1 = (ROOT(2).y >> 5) << 2, shift = (ROOT(4).z >> 28) & 12;
    const uint wMesh = tables.Load(a1 + 12), wPlane = tables.Load(a1 + 36);
    const uint4 streams = tables.Load4(a1 + 20);
    const uint4 h = vertices_.Load4(0), h44 = vertices_.Load4(44), lo = vertices_.Load4(96);
    const uint h16 = vertices_.Load(16);
    const float4 scale = vertices_.Load<float4>(112);
    const Rigid m = rigidAt(shift), then_ = rigidAt(shift + 64);

    const Buf mesh = buf(wMesh), cam = cbv(streams.w);
    const uint2 head = mesh.L2(0);
    const float4 plane = row4(cbv(wPlane), 0);
    const Rows4 view = rows4(cam, 352), viewThen = rows4(cam, 416);
    const float2 jitter = row2(buf(streams.x), 68);

    const Piece p = pieceAt(head, mesh.L2(12 + (pieceOf(ROOT(3).y, group.x, head.x) << 4)), 0);
    SetMeshOutputCounts(p.nv, p.np);

    // Four triangles lie in four words, four numbers of vertices in two or in parts of three.
    const uint4 t4 = mesh.L4(p.triAt + (tid << 4));
    const uint numbersAt = p.vertexAt + (tid << 3);
    const uint3 n3 = mesh.L3(numbersAt & 0x7ffffffc);
    const uint2 two = (numbersAt & 2) ? uint2((n3.x >> 16) | (n3.y << 16), (n3.y >> 16) | (n3.z << 16)) : n3.xy;
    // (Nought in the place of those behind the last vertex: the streams have no bound.)
    const uint4 v4 = select(tid * 4 + uint4(0, 1, 2, 3) < p.nv, uint4(two.x & 65535u, two.x >> 16, two.y & 65535u, two.y >> 16), 0);

    Words words[4];
    uint q;
    [unroll] for (q = 0; q < 4; q++) {
        words[q].at = vertices_.Load2(place(h.x, v4[q]));
        words[q].colour = vertices_.Load4(place(h.y, v4[q]));
        words[q].frame = vertices_.Load(place(h.z, v4[q]));
        words[q].uv0 = vertices_.Load2(place(h.w, v4[q]));
        words[q].uv1 = vertices_.Load2(place(h16, v4[q]));
        words[q].uv2 = vertices_.Load2(place(h44.w, v4[q]));
        words[q].frame2 = vertices_.Load(place(h44.x, v4[q]));
        words[q].colour1 = vertices_.Load(place(h44.y, v4[q]));
        words[q].colour2 = vertices_.Load(place(h44.z, v4[q]));
    }

    [unroll] for (q = 0; q < 4; q++) {
        const uint i = tid * 4 + q;
        if (i < p.np) tris[i] = p.indicesOf(t4[q]);
        [branch] if (i < p.nv) {
            const Words w = words[q];
            const float3 local = localFrom(w.at, lo, scale.xyz);
            Out v;
            v.uv = float4(uvFrom(h.w, w.uv0, scale.w), uvFrom(h16, w.uv1, scale.w));
            v.uv2 = uvFrom(h44.w, w.uv2, scale.w);
            v.c0 = (h.y & 15) == 6 ? fromBytes(w.colour.x) : asfloat(w.colour);
            v.c1 = fromBytes(w.colour1);
            v.c2 = fromBytes(w.colour2);
            // Round(255 * unorm8(byte)) is the byte for every input, including 255.
            v.c2.z = (float)bits(w.colour2, 16, 4) * 0.0666666701;
            v.c3 = (float)bits(w.colour2, 20, 4) * 0.0666666701;

            v.at = m.origin + m.rotate(local);
            v.pos = view.of(v.at);
            v.plane = float4(planeDistance(plane, v.pos), 0, 0, 0);
            const float4 was = viewThen.of(mad(then_.z, local.z, mad(then_.y, local.y, mad(then_.x, local.x, then_.origin))));
            precise float2 xy = jitter * (float2(0.5, -0.5) * was.xy);
            v.prev = float4(xy, was.zw);

            float3 n, t;
            frameOf(w.frame, n, t);
            const float4 second = frameFrom(w.frame2);
            v.normal = m.rotate(n);
            v.tangent = m.rotate(t);
            v.tangent2 = m.rotate(second.xyz);
            v.bitangent = crossed(v.tangent, v.normal, (w.frame & 0x40000000) ? -1 : 1);
            v.bitangent2 = crossed(v.tangent2, v.normal, second.w);
            v.view = float3(along(v.tangent, v.at), along(v.bitangent, v.at), along(v.normal, v.at));
            v.view2 = float2(along(v.tangent2, v.at), along(v.bitangent2, v.at));

            // The two length calculations accumulate x and y in opposite orders.
            const float r2 = mad(v.at.z, v.at.z, mad(v.at.y, v.at.y, v.at.x * v.at.x));
            const float3 dir = v.at * rsqrt(max(r2, TINY));
            const float d = sqrt(r2) - 3;
            v.fade = saturate(mad(d, -0.0666666701, 1)) * (1 - v.c2.x);
            v.distanceFade = mad(0.200000003, abs(len2(dir)), 0.800000012 * saturate(0.0666666701 * d));
            verts[i] = v;
        }
    }
}
