// 903776ba469c8bac, mesh: plants that sway in layers and have a colour out of a palette, with where each vertex was in the last frame.
//
// The wind is worked out once for an instance and frame, not by every lane, and the layers of both frames are walked together: `foliage_wind.hlsli`.
#define LISTED
#define LAST_FRAME
#define BYTES_IN_ONE_PRODUCT

cbuffer CB0 : register(b0, space0) { uint4 root[5]; };
SamplerState nearest : register(s0, space0);
ByteAddressBuffer descriptors : register(t252, space1);
ByteAddressBuffer vertexData : register(t3, space1);
ByteAddressBuffer windData : register(t128, space1);
ByteAddressBuffer volumes : register(t0, space2);
ByteAddressBuffer gusts : register(t1, space2);
ByteAddressBuffer previousGusts : register(t2, space2);
#define GUSTS_THEN_BOUND

// Its other views are in the tables of the scene and of the mesh.
static uint ofScene, ofMesh;
uint heapSlot(uint at) { return min(descriptors.Load(at) & 0xfffffffu, 999999u); }
Texture1D<float4> line_() { return ResourceDescriptorHeap[heapSlot(ofMesh + 40u)]; }
Texture2D<float4> flat_(uint at) { return ResourceDescriptorHeap[heapSlot(ofScene + at)]; }
Texture3D<float4> deep_(uint at) { return ResourceDescriptorHeap[heapSlot(ofScene + at)]; }
#define curve line_()
#define noise flat_(480u)
#define waveMap flat_(612u)
#define gustMap flat_(724u)
#define swellMap flat_(732u)
#define midFlowThen deep_(388u)
#define turbulence deep_(432u)
#define nearFlow deep_(492u)
#define wideFlowThen deep_(500u)
#define nearFlowThen deep_(540u)
#define midFlow deep_(620u)
#define fineFlow deep_(664u)
#define fineFlowThen deep_(704u)
#define wideFlow deep_(736u)

static const uint KINDS = 100u, DETAILS = 200u, TIMES = 220u, TILES = 296u, LISTS = 344u, PATCHES = 356u, GROUND = 588u;
#include "foliage_mesh.hlsli"

struct Output {
    precise float4 pos : SV_Position;
    float4 color1 : COLOR1;
    float2 t0 : TEXCOORD0;
    float t9 : TEXCOORD9;
#ifdef PACKED_HALVES
    nointerpolation uint4 along_ : HALVES_LMFIPNIDAJEDBELL;
#else
    float3 t1 : TEXCOORD1;
    float4 t4 : TEXCOORD4;
#endif
    float3 t3 : TEXCOORD3;
    float4 color2 : COLOR2;
    float4 t10 : TEXCOORD10;
    nointerpolation float4 t17 : TEXCOORD17;
};

[numthreads(32, 1, 1)]
[outputtopology("triangle")]
void main(uint thread : SV_GroupIndex, uint3 group : SV_GroupID,
          out vertices Output verts[128], out indices uint3 tris[128])
{
    const uint rootOffset = root[4u].y;
    const uint4 tables = root[2u + rootOffset], draw = root[3u + rootOffset];
    const uint viewBits = root[4u + rootOffset].z;
    const uint sceneTable = (tables.x >> 5u) << 2u, meshTable = (tables.y >> 5u) << 2u, constantsView = (tables.z >> 5u) << 2u;
    ofScene = sceneTable;
    ofMesh = meshTable;

    const uint4 t0 = descriptors.Load4(meshTable), t16 = descriptors.Load4(meshTable + 16u);
    const uint recordView = t0.x, meshletView = t16.y, eyeView = t16.z;
    Views views;
    views.rowsThen = t0.z;
    views.mesh = t0.w;
    views.rowsNow = t16.x;
    views.list = t16.w;
    views.camera = descriptors.Load(meshTable + 44u);

    const uint4 streams = vertexData.Load4(0u);
    const float4 least = vertexData.Load<float4>(96u), size = vertexData.Load<float4>(112u);
    const Turns turns = turnsOf(thread, group.x, draw, sceneTable, meshletView, views.list);
    uint kind;
    const bool blows = blowsOn(views.mesh, sceneTable, kind);
    const bool invalid = any(turns.counts == 0u) | any(turns.counts > 128u);
    const uint vertexCount = select(invalid, 1u, turns.counts.x), triangleCount = select(invalid, 1u, turns.counts.y);
    SetMeshOutputCounts(vertexCount, triangleCount);
    Ahead ahead = (Ahead)0;
    [branch] if (blows)
        ahead = windsAhead(turns, draw, sceneTable, views, recordView, constantsView, eyeView, viewBits, kind);
    // What the draw has for all of its vertices, and a group of one thing for all of its own, is read once.
    ByteAddressBuffer camera = ResourceDescriptorHeap[buf(views.camera).slot];
    const uint cameraBase = cbv(views.camera).base;
    const float4 c0 = camera.Load<float4>(cameraBase + 352u), c1 = camera.Load<float4>(cameraBase + 368u);
    const float4 c2 = camera.Load<float4>(cameraBase + 384u), c3 = camera.Load<float4>(cameraBase + 400u);
    const float4 d0 = camera.Load<float4>(cameraBase + 416u), d1 = camera.Load<float4>(cameraBase + 432u);
    const float4 d2 = camera.Load<float4>(cameraBase + 448u), d3 = camera.Load<float4>(cameraBase + 464u);
    ByteAddressBuffer eyes = ResourceDescriptorHeap[buf(eyeView).slot];
    const float2 jitter = eyes.Load<float2>(68u + buf(eyeView).base);
    ByteAddressBuffer scene = ResourceDescriptorHeap[buf(descriptors.Load(sceneTable + LISTS)).slot];
    const uint sceneBase = buf(descriptors.Load(sceneTable + LISTS)).base;
    Texture1D<float4> palette = ResourceDescriptorHeap[textureSlot(scene.Load(min(draw.z + 8u, 0x7fffffc0u - sceneBase) + sceneBase))];
    uint width, levels;
    palette.GetDimensions(0, width, levels);
    width = ((width - 1u) & 65535u) + 1u;
    const uint maskView = descriptors.Load(meshTable + 32u);
    ByteAddressBuffer rows = ResourceDescriptorHeap[buf(views.rowsNow).slot], masks = ResourceDescriptorHeap[buf(maskView).slot];
    Standing it = standingOf(turns.ids.x, views);
    uint3 words = rows.Load3(min(((65535u & turns.ids.x) << 6u) + 52u + buf(views.rowsNow).base, 0x7fffffc0u));
    uint shown = masks.Load((((65535u & turns.ids.x) >> 5u) << 2u) + buf(maskView).base);
    [loop] for (uint turn = 0u; turn < 4u; ++turn) {
        const Part part = partOf(turns, turn);
        const uint tid = thread + 32u * turn, index = part.hasVertex ? part.index : 0u;    // (The vertices' view has no bound: vertex 0 where there is none.)
        const float3 colour = colourOf(streams.y, index);
        const float3 place = localOf(streams.x, index, least, size);
        Shifts moved = (Shifts)0;
        [branch] if (blows) {
            const Swayed wind = windsOf(ahead, part, turns, draw, sceneTable, views, recordView, constantsView, eyeView, viewBits, kind);
            if (part.hasVertex & ((wind.seeds.x & WINDY) != 0u))
                moved = swayedBy(wind, place, uint(mad(255.0f, colour.x, 0.5f)), recordView, sceneTable);
        }

        Output vertex = (Output)0;
        // What the pack's program leaves in the vertices no piece has.
        uint leftover = 0u;
        [branch] if (!part.hasVertex && tid < max(vertexCount, triangleCount)) {
            const Leftovers l = leftoversOf(tid, turns, draw, sceneTable, meshletView);
            vertex.t0 = asfloat(uint2(l.vertexSlot, l.primitiveSlot));
            vertex.t9 = asfloat(l.vertexStart);
            leftover = l.unused;
        }
        if (part.hasVertex) {
            const uint id = part.id;
            const Directions d = directionsOf(vertexData.Load(streamAddress(streams.z, index)));
            const float2 uv = coordinateOf(streams.w, index, size.w);
            [branch] if (!turns.single) {
                it = standingOf(id, views);
                words = rows.Load3(min(((65535u & id) << 6u) + 52u + buf(views.rowsNow).base, 0x7fffffc0u));
                shown = masks.Load((((65535u & id) >> 5u) << 2u) + buf(maskView).base);
            }

            // Its colour: a row of the palette for the instance, a column for the vertex.
            const uint many = width >> (8u - (width & 7u)), row = int(words.x) < 0 ? 0u : words.x >> 24u;
            vertex.color1 = palette.Load(int2((row >= many ? many - 1u : row) * (256u >> (width & 7u)) + uint(mad(255.0f, colour.z, 0.5f)), 0));

            const float3 now = moved.now + place, then = moved.then + place;
            const float3 world = mad(now.z, it.now.z.xyz, mad(now.y, it.now.y.xyz, now.x * it.now.x.xyz)) + it.now.at;
            const float3 before = mad(then.z, it.then.z.xyz, mad(then.y, it.then.y.xyz, then.x * it.then.x.xyz)) + it.then.at;
            float3 n = d.normal;
            if (len2(n) < 0.1f)
                n = float3(0, 0, 1);
            n = mad(n.z, it.now.z.xyz, mad(n.y, it.now.y.xyz, n.x * it.now.x.xyz));
            n = rsqrt(max(len2(n), TINY)) * n;
            const float4 tangent = float4(mad(d.tangent.z, it.now.z.xyz, mad(d.tangent.y, it.now.y.xyz, it.now.x.xyz * d.tangent.x)), d.hand);

            const uint hidden = shown & (1u << (id & 31u));
            precise float4 clip = c3 + mad(c2, world.z, mad(c1, world.y, c0 * world.x));
            const float4 clipThen = d3 + mad(d2, before.z, mad(d1, before.y, d0 * before.x));

            vertex.pos = select(hidden != 0u, float4(0, 0, 0, 1), clip);
            vertex.t0 = uv;
            vertex.t9 = sqrt(len2(it.now.x.xyz));
#ifdef PACKED_HALVES
            vertex.along_ = uint4(halves(n), halves(tangent));
#else
            vertex.t1 = halves(n);
            vertex.t4 = halves(tangent);
#endif
            vertex.t3 = world;
            vertex.color2 = float4(fromByte(words.x & 255u), fromByte((words.x >> 8u) & 255u), fromByte((words.x >> 16u) & 255u),
                                   int(words.x) < 0 ? asfloat(0x3c010204u) * float((words.x >> 24u) & 127u) : 1.0f);
            vertex.t10 = float4(jitter.x * (clipThen.x * 0.5f), jitter.y * (-0.5f * clipThen.y), clipThen.zw);
            vertex.t17 = float4(fromByte((id >> 16u) & 255u), float(65535u & id), fromByte((words.z >> 16u) & 255u), fromByte(words.z >> 24u));
            leftover = asuint(clip.z);
        }

        if (tid < triangleCount)
            tris[tid] = trianglesOf(part, leftover, vertexCount, invalid);
        if (!invalid & (tid < vertexCount))
            verts[tid] = vertex;
    }
}
