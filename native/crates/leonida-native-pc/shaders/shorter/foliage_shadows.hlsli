// The foliage of props with bones in the shadow maps: 9b330a4c15bc3e97 and, FLUTTERS, ff2afa5e9a460ff0, whose leaves flutter.
//
// MESH_VIEW: where the view of the mesh's own numbers stands in its table. The others follow it.
cbuffer CB0 : register(b0, space0) { uint4 root[5]; };
SamplerState nearest : register(s0, space0);
ByteAddressBuffer descriptors : register(t252, space1);
ByteAddressBuffer vertexData : register(t3, space1);
ByteAddressBuffer windData : register(t128, space1);
ByteAddressBuffer volumes : register(t0, space2);
ByteAddressBuffer gusts : register(t1, space2);
Texture2D<float4> noise : register(t2, space2);
Texture1D<float4> curve : register(t3, space2);
Texture2D<float4> gustMap : register(t4, space2);
Texture3D<float4> nearFlow : register(t5, space2);
Texture3D<float4> turbulence : register(t6, space2);
Texture2D<float4> waveMap : register(t7, space2);
Texture3D<float4> midFlow : register(t8, space2);
Texture3D<float4> fineFlow : register(t9, space2);
Texture2D<float4> swellMap : register(t10, space2);
Texture3D<float4> wideFlow : register(t11, space2);

static const uint BONES = 8u, KINDS = 60u, DETAILS = 128u, TIMES = 144u, TILES = 192u, LISTS = 232u, PATCHES = 236u, GROUND = 376u;
// These hand on so little that a card holds no fewer groups for what sixteen things share.
#define FEW 16u
#include "foliage_mesh.hlsli"

struct Output {
    precise float4 pos : SV_Position;
    float2 t0 : TEXCOORD0;
    float4 color : COLOR0;
};

[numthreads(128, 1, 1)]
[outputtopology("triangle")]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID,
          out vertices Output verts[128], out indices uint3 tris[128])
{
    const uint rootOffset = root[4u].y;
    const uint4 tables = root[2u + rootOffset], draw = root[3u + rootOffset];
    const uint viewBits = root[4u + rootOffset].z;
    const uint sceneTable = (tables.x >> 5u) << 2u, meshTable = (tables.y >> 5u) << 2u, constantsView = (tables.z >> 5u) << 2u;

    // The mesh's table.
    const uint recordView = descriptors.Load(meshTable);
    const uint4 t0 = descriptors.Load4(meshTable + MESH_VIEW), t16 = descriptors.Load4(meshTable + MESH_VIEW + 16u);
    const uint meshletView = t0.z, eyeView = t0.w;
    Views views;
    views.mesh = t0.x;
    views.rowsNow = t0.y;
#ifdef SKINNED
    const uint skinView = descriptors.Load(meshTable + 4u), setView = t16.x, maskView = t16.z;
    views.list = t16.y;
    views.camera = descriptors.Load(meshTable + MESH_VIEW + 32u);
#else
    const uint maskView = t16.y;
    views.list = t16.x;
    views.camera = t16.w;
#endif

    const uint4 streams = vertexData.Load4(0u);
#ifdef SKINNED
    const uint3 boneStreams = vertexData.Load3(24u);
    const uint bonesView = descriptors.Load(sceneTable + BONES);
#endif
    const float4 least = vertexData.Load<float4>(96u), size = vertexData.Load<float4>(112u);
    const Part part = partOf(tid, group.x, draw, sceneTable, meshletView);
    const uint index = part.index;
    uint kind;
    const bool blows = blowsOn(views.mesh, sceneTable, kind);
    const uint2 counts = part.single ? part.counts : countsOf(part, draw, sceneTable, meshletView);
    // The vertex is read at once by every lane, whether there is wind or not.
#ifdef FLUTTERS
    const float3 colour = colourOf(streams.y, index);
#else
    const float4 colour = colourAlphaOf(streams.y, index);
#endif
    const float3 place = localOf(streams.x, index, least, size);
    const uint number = uint(mad(255.0f, colour.x, 0.5f));
    const uint id = numberOf(part.piece.instance, views.list);
#ifdef SKINNED
    const uint weights = vertexData.Load(streamAddress(boneStreams.x, index));
#endif
    Shifts moved = (Shifts)0;
    Swayed wind = (Swayed)0;
    bool windy = false;
    [branch] if (blows) {
        wind = windsOf(tid, part, draw, sceneTable, views, recordView, constantsView, eyeView, viewBits, kind);
        windy = part.hasVertex & ((wind.seeds.x & WINDY) != 0u);
        if (windy)
            moved = swayedBy(wind, place, number, recordView, sceneTable);
    }

    Output vertex = (Output)0;
    // What the pack's program leaves in the vertices and triangles no piece has.
    uint leftover;
#if defined(SKINNED) && defined(FLUTTERS)
    vertex.t0 = asfloat(uint2(part.primitiveSlot, part.vertexStart));
    vertex.color.xy = asfloat(uint2(part.unused, part.triangles));
    leftover = part.piece.instance;
#elif defined(FLUTTERS)
    vertex.t0.x = asfloat(part.triangles);
    vertex.color.y = asfloat(part.single ? 0u : part.unused);
    leftover = part.primitiveSlot;
#else
    vertex.t0 = asfloat(uint2(part.single ? 0u : part.unused, part.primitiveSlot));
#ifndef SKINNED
    vertex.color.x = asfloat(part.triangles);
#endif
    leftover = part.doubled;
#endif
    if (part.hasVertex) {
        float3 now = place;
#ifdef SKINNED
        const Pose pose = poseOf(holdOf(weights, boneStreams.z, index), setOf(setView, skinView, 48u, id), bonesView);
        now = movedBy(pose.now, place);
#endif
#ifdef FLUTTERS
        // (Only the leaves ask for its directions.)
        [branch] if (windy) {
            Directions d = directionsOf(vertexData.Load(streamAddress(streams.z, index)));
#ifdef SKINNED
            d.normal = rotatedBy(pose.now, d.normal);
            d.tangent = rotatedBy(pose.now, d.tangent);
#endif
            moved = flutterOf(moved, colour.y, colour.z, d.tangent, bitangentOf(d), d.normal, wind, constantsView, sceneTable);
        }
#endif
        now = now + moved.now;

        ByteAddressBuffer camera = ResourceDescriptorHeap[buf(views.camera).slot];
        const uint cameraBase = cbv(views.camera).base;
        const float4 eye = camera.Load<float4>(cameraBase + 208u);
        const Place at = placeOf(views.rowsNow, id, eye);
        float3 world = mad(now.z, at.z.xyz, mad(now.y, at.y.xyz, now.x * at.x.xyz)) + at.at;
        ByteAddressBuffer masks = ResourceDescriptorHeap[buf(maskView).slot];
        const uint hidden = masks.Load((((65535u & id) >> 5u) << 2u) + buf(maskView).base) & (1u << (id & 31u));
        const float4 c0 = camera.Load<float4>(cameraBase + 352u), c1 = camera.Load<float4>(cameraBase + 368u);
        const float4 c2 = camera.Load<float4>(cameraBase + 384u), c3 = camera.Load<float4>(cameraBase + 400u);
        precise float4 clip = c3 + mad(c2, world.z, mad(c1, world.y, c0 * world.x));

        vertex.pos = select(hidden != 0u, float4(0, 0, 0, 1), clip);
        vertex.t0 = coordinateOf(streams.w, index, size.w);
#if defined(FLUTTERS)
        vertex.color = float4(colour, asfloat(0x3b808081u) * float((id >> 16u) & 255u));
#else
        vertex.color = colour;
#endif
#if defined(SKINNED) && defined(FLUTTERS)
        leftover = asuint(vertex.color.w);
#else
        leftover = hidden;
#endif
    }

    const bool invalid = any(counts == 0u) | any(counts > 128u);
    const uint vertexCount = select(invalid, 1u, counts.x), triangleCount = select(invalid, 1u, counts.y);
    SetMeshOutputCounts(vertexCount, triangleCount);
    if (tid < triangleCount)
        tris[tid] = trianglesOf(part, leftover, vertexCount, invalid);
    if (!invalid & (tid < vertexCount))
        verts[tid] = vertex;
}
