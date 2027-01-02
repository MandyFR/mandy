// One thing a draw of three layers, with two rows of a palette, four places in textures and three frames of directions: 792314eae4f7da77 and, with how far
// away it is (DISTANCE_FADE), 3e6992c064c72c10.
#include "rigid_fours.hlsli"

struct Out {
    precise float4 pos : SV_Position;
    float4 tintA : COLOR0;
    float4 mix_ : COLOR1;
    float4 tintB : COLOR2;
    nointerpolation float4 layer : COLOR3;
    float4 uv : TEXCOORD0;
    float3 uv2 : TEXCOORD1;
    float scale : TEXCOORD9;
    nointerpolation float2 uv3 : TEXCOORD2;
    float3 at : TEXCOORD3;
#ifdef DISTANCE_FADE
    float fade : TEXCOORD10;
#endif
    float3 normal : TEXCOORD4;
    float3 tangent : TEXCOORD5;
    float3 side : TEXCOORD6;
    float3 tangentB : TEXCOORD7;
    float3 sideB : TEXCOORD8;
    float3 tangentC : TEXCOORD22;
    float3 sideC : TEXCOORD23;
    float4 prev : TEXCOORD19;
};

[numthreads(32, 1, 1)]
[outputtopology("triangle")]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID, out vertices Out verts[128], out indices uint3 tris[128]) {
    const uint a0 = (ROOT(2).x >> 5) << 2, a1 = (ROOT(2).y >> 5) << 2, a2 = (ROOT(2).z >> 5) << 2, shift = (ROOT(4).z >> 28) & 12;
    const uint4 meta = tables.Load4(a0 + 344);
    const uint wWho = tables.Load(a1 + 4), wRow = tables.Load(a0 + 292), wK = tables.Load(a2);
    const uint3 named = tables.Load3(a1 + 12);
    const uint4 h = vertices_.Load4(0), hB = vertices_.Load4(44), lo = vertices_.Load4(96);
    const uint h1 = vertices_.Load(16), h3 = vertices_.Load(60), hC = vertices_.Load(72);
    const float4 scale = vertices_.Load<float4>(112);
    const Piece p = pieceAt(group.x, shift);
    SetMeshOutputCounts(p.nv, p.np);

    const Buf ids = buf(meta.x), props = buf(meta.w), world = buf(named.y), cam = cbv(named.z);
    const uint slot = paletteSlot(ids.L(min(ROOT(3).z + 4, LIMIT - ids.base)));
    const uint who = buf(wWho).L(20);
    const float k = asfloat(cbv(wK).L(0));
    const float2 jitter = row2(buf(named.x), 68);
    const uint4 t4 = triangles4(p, shift, tid), v4 = vertices4(p, shift, tid);

    const uint prop = props.L(min(who * 48, LIMIT - props.base));
    const uint width = widthOf(slot);
    const Rows4 now = rows4(world, 0), then_ = rows4(world, 64), view = rows4(cam, 352), viewThen = rows4(cam, 416);
    uint2 posW[4], uvW[4], uv1W[4], uv2W[4], uv3W[4];
    uint frameW[4], frameBW[4], frameCW[4], mixW[4], layerW[4];
    uint4 colourW[4];
    uint q;
    [unroll] for (q = 0; q < 4; q++) {
        posW[q] = vertices_.Load2(place(h.x, v4[q]));
        uvW[q] = uvWords(h.w, v4[q]);
        uv1W[q] = uvWords(h1, v4[q]);
        uv2W[q] = uvWords(hB.w, v4[q]);
        uv3W[q] = uvWords(h3, v4[q]);
        frameW[q] = vertices_.Load(place(h.z, v4[q]));
        frameBW[q] = vertices_.Load(place(hB.x, v4[q]));
        frameCW[q] = vertices_.Load(place(hC, v4[q]));
        mixW[q] = vertices_.Load(place(hB.y, v4[q]));
        layerW[q] = vertices_.Load(place(hB.z, v4[q]));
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
        tintB[q] = texelOf(slot, start.y + (mixW[q] >> 24)).rgb;
    }

    [unroll] for (q = 0; q < 4; q++) {
        const uint i = tid * 4 + q;
        if (i < p.np) tris[i] = indicesOf(t4[q], p.nv);
        [branch] if (i < p.nv) {
            Out v;
            const float3 local = localFrom(posW[q], lo, scale.xyz), more = unorms(mixW[q]).xyz;
            const float4 b = secondFrame(frameBW[q]), c_ = secondFrame(frameCW[q]);
            float3 n, t;
            framesFrom(frameW[q], n, t);
            v.tintA = float4(tintA[q], colour[q].w);
            v.mix_ = float4(more.xy, colour[q].xy);
            v.tintB = float4(tintB[q], colour[q].w);
            v.layer = unorms(layerW[q]);
            v.uv = float4(uvFrom(h.w, uvW[q], scale.w), uvFrom(h1, uv1W[q], scale.w));
            v.uv2 = float3(uvFrom(hB.w, uv2W[q], scale.w), more.z);
            v.uv3 = uvFrom(h3, uv3W[q], scale.w);
            v.scale = size;
            v.normal = unit(now.turned(n));
            v.tangent = unit(now.turned(t));
            v.side = unitCrossed(v.tangent, v.normal, (frameW[q] & 0x40000000) ? -1 : 1);
            v.tangentB = unit(now.turned(b.xyz));
            v.sideB = unitCrossed(v.tangentB, v.normal, b.w);
            v.tangentC = unit(now.turned(c_.xyz));
            v.sideC = unitCrossed(v.tangentC, v.normal, c_.w);
            const float3 at = now.of(local).xyz;
            v.at = at;
#ifdef DISTANCE_FADE
            v.fade = saturate((lengthOf(at) - 3) * 0.06666667);
#endif
            v.pos = view.of(at);
            const float4 was = viewThen.of(then_.of(local));
            precise float2 xy = jitter * (float2(0.5, -0.5) * was.xy);
            v.prev = float4(xy, was.zw);
            verts[i] = v;
        }
    }
}
