// 89036e16fa081505, mesh. One thing a draw with two rows of a palette and two frames of directions.
#include "rigid_fours.hlsli"

struct Out {
    precise float4 pos : SV_Position;
    float4 tintA : COLOR0;
    float4 mix_ : COLOR1;
    float4 tintB : COLOR2;
    float4 uv : TEXCOORD0;
    float3 uv2 : TEXCOORD1;
    float scale : TEXCOORD9;
    float3 at : TEXCOORD3;
    float3 normal : TEXCOORD4;
    float3 tangent : TEXCOORD5;
    float3 side : TEXCOORD6;
    float3 tangentB : TEXCOORD7;
    float3 sideB : TEXCOORD8;
};

[numthreads(32, 1, 1)]
[outputtopology("triangle")]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID, out vertices Out verts[128], out indices uint3 tris[128]) {
    const uint a0 = (ROOT(2).x >> 5) << 2, a1 = (ROOT(2).y >> 5) << 2, a2 = (ROOT(2).z >> 5) << 2, shift = (ROOT(4).z >> 28) & 12;
    const uint4 meta = tables.Load4(a0 + 344), named = tables.Load4(a1 + 4);
    const uint wCam = tables.Load(a1 + 20), wRow = tables.Load(a0 + 292), wK = tables.Load(a2);
    const uint4 h = vertices_.Load4(0), lo = vertices_.Load4(96);
    const uint2 hB = vertices_.Load2(44);
    const uint h1 = vertices_.Load(16), h2 = vertices_.Load(56);
    const float4 scale = vertices_.Load<float4>(112);
    const Piece p = pieceAt(group.x, shift);
    SetMeshOutputCounts(p.nv, p.np);

    const Buf ids = buf(meta.x), props = buf(meta.w), world = buf(named.w), cam = cbv(wCam);
    const uint slot = paletteSlot(ids.L(min(ROOT(3).z + 32, LIMIT - ids.base)));
    const uint who = buf(named.x).L(20);
    const float k = asfloat(cbv(wK).L(0));
    const uint4 t4 = triangles4(p, shift, tid), v4 = vertices4(p, shift, tid);

    const uint prop = props.L(min(who * 48, LIMIT - props.base));
    const uint width = widthOf(slot);
    const Rows4 now = rows4(world, 0), view = rows4(cam, 352);
    uint2 posW[4], uvW[4], uv1W[4], uv2W[4];
    uint frameW[4], frameBW[4], colourBW[4];
    uint4 colourW[4];
    uint q;
    [unroll] for (q = 0; q < 4; q++) {
        posW[q] = vertices_.Load2(place(h.x, v4[q]));
        uvW[q] = uvWords(h.w, v4[q]);
        uv1W[q] = uvWords(h1, v4[q]);
        uv2W[q] = uvWords(h2, v4[q]);
        frameW[q] = vertices_.Load(place(h.z, v4[q]));
        frameBW[q] = vertices_.Load(place(hB.x, v4[q]));
        colourBW[q] = vertices_.Load(place(hB.y, v4[q]));
        colourW[q] = colourWords(h.y, v4[q]);
    }
    const uint2 start = twoRows(width, keptRow(wRow, prop), k);
    const float size = lengthOf(now.x.xyz);

    float4 colour[4];
    float3 tintA[4], tintB[4];
    [unroll] for (q = 0; q < 4; q++) {
        colour[q] = colourFrom(h.y, colourW[q]);
        tintA[q] = texelOf(slot, start.x + (uint)mad(255, colour[q].z, 0.5)).rgb;
        // (The column of a byte's UNORM value is the byte.)
        tintB[q] = texelOf(slot, start.y + (colourBW[q] >> 24)).rgb;
    }

    [unroll] for (q = 0; q < 4; q++) {
        const uint i = tid * 4 + q;
        if (i < p.np) tris[i] = indicesOf(t4[q], p.nv);
        [branch] if (i < p.nv) {
            Out v;
            const float3 local = localFrom(posW[q], lo, scale.xyz), more = unorms(colourBW[q]).xyz;
            const float4 b = secondFrame(frameBW[q]);
            float3 n, t;
            framesFrom(frameW[q], n, t);
            v.tintA = float4(tintA[q], colour[q].w);
            v.mix_ = float4(more.xy, colour[q].xy);
            v.tintB = float4(tintB[q], colour[q].w);
            v.uv = float4(uvFrom(h.w, uvW[q], scale.w), uvFrom(h1, uv1W[q], scale.w));
            v.uv2 = float3(uvFrom(h2, uv2W[q], scale.w), more.z);
            v.scale = size;
            v.normal = unit(now.turned(n));
            v.tangent = unit(now.turned(t));
            v.side = unitCrossed(v.tangent, v.normal, (frameW[q] & 0x40000000) ? -1 : 1);
            v.tangentB = unit(now.turned(b.xyz));
            v.sideB = unitCrossed(v.tangentB, v.normal, b.w);
            const float3 at = now.of(local).xyz;
            v.at = at;
            v.pos = view.of(at);
            verts[i] = v;
        }
    }
}
