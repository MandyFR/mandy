// The foliage of props in the shadow maps:
//   55157e536826fe12   props that stand still
//   93b71ecaee341239   FLUTTERS: their leaves flutter, too
//   9b330a4c15bc3e97   SKINNED: props with bones
//   ff2afa5e9a460ff0   both
//   910b4be059bfb28f   both, seen from a LAMP: it hands on places relative to that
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

#ifdef LAMP
static const uint BONES = 20u, KINDS = 100u, DETAILS = 200u, TIMES = 220u, TILES = 296u, LISTS = 344u, PATCHES = 356u, GROUND = 588u;
#else
static const uint BONES = 8u, KINDS = 60u, DETAILS = 128u, TIMES = 144u, TILES = 192u, LISTS = 232u, PATCHES = 236u, GROUND = 376u;
#endif
#include "foliage_mesh.hlsli"

struct Output {
    precise float4 pos : SV_Position;
#ifdef LAMP
    float3 t0 : TEXCOORD0;
    float2 t1 : TEXCOORD1;
#else
    float2 t0 : TEXCOORD0;
    float4 color : COLOR0;
#endif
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
#ifdef LAMP
    const uint2 seen = descriptors.Load2(meshTable + 44u);
    const uint lampView = seen.x;
    views.camera = seen.y;
#else
    views.camera = descriptors.Load(meshTable + MESH_VIEW + 32u);
#endif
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
    const Turns turns = turnsOf(thread, group.x, draw, sceneTable, meshletView, views.list);
    uint kind;
#ifdef LAMP
    ByteAddressBuffer lamp = ResourceDescriptorHeap[buf(lampView).slot];
    const uint lampBase = cbv(lampView).base;
    const bool blows = blowsOn(views.mesh, sceneTable, kind) & !(lamp.Load<float>(lampBase + 420u) < 0.0f);
#else
    const bool blows = blowsOn(views.mesh, sceneTable, kind);
#endif
    const bool invalid = any(turns.counts == 0u) | any(turns.counts > 128u);
    const uint vertexCount = select(invalid, 1u, turns.counts.x), triangleCount = select(invalid, 1u, turns.counts.y);
    SetMeshOutputCounts(vertexCount, triangleCount);
    Ahead ahead = (Ahead)0;
    [branch] if (blows)
        ahead = windsAhead(turns, draw, sceneTable, views, recordView, constantsView, eyeView, viewBits, kind);
    // What the draw has for all of its vertices, and a group of one thing for all of its own, is read once.
    ByteAddressBuffer camera = ResourceDescriptorHeap[buf(views.camera).slot];
    const uint cameraBase = cbv(views.camera).base;
    const float4 eye = camera.Load<float4>(cameraBase + 208u);
#ifdef LAMP
    const float3 stands = lamp.Load<float3>(lampBase + 400u);
    const float2 cells = trunc(0.03125f * stands.xy);
    const float4 c0 = lamp.Load<float4>(lampBase + 464u), c1 = lamp.Load<float4>(lampBase + 480u);
    const float4 c2 = lamp.Load<float4>(lampBase + 496u), c3 = lamp.Load<float4>(lampBase + 512u);
#else
    const float4 c0 = camera.Load<float4>(cameraBase + 352u), c1 = camera.Load<float4>(cameraBase + 368u);
    const float4 c2 = camera.Load<float4>(cameraBase + 384u), c3 = camera.Load<float4>(cameraBase + 400u);
#endif
    ByteAddressBuffer masks = ResourceDescriptorHeap[buf(maskView).slot];
    Place at = placeOf(views.rowsNow, turns.ids.x, eye);
    uint shown = masks.Load((((65535u & turns.ids.x) >> 5u) << 2u) + buf(maskView).base);
    [loop] for (uint turn = 0u; turn < 4u; ++turn) {
        const Part part = partOf(turns, turn);
        const uint tid = thread + 32u * turn, index = part.hasVertex ? part.index : 0u;    // (The vertices' view has no bound: vertex 0 where there is none.)
        // The vertex is read at once by every lane, whether there is wind or not.
#ifdef FLUTTERS
        const float3 colour = colourOf(streams.y, index);
#else
        const float4 colour = colourAlphaOf(streams.y, index);
#endif
        const float3 place = localOf(streams.x, index, least, size);
        const uint number = uint(mad(255.0f, colour.x, 0.5f));
        const uint id = part.id;
#ifdef SKINNED
        const uint weights = vertexData.Load(streamAddress(boneStreams.x, index));
#endif
        Shifts moved = (Shifts)0;
        Swayed wind = (Swayed)0;
        bool windy = false;
        [branch] if (blows) {
            wind = windsOf(ahead, part, turns, draw, sceneTable, views, recordView, constantsView, eyeView, viewBits, kind);
            windy = part.hasVertex & ((wind.seeds.x & WINDY) != 0u);
            if (windy)
                moved = swayedBy(wind, place, number, recordView, sceneTable);
        }

        Output vertex = (Output)0;
        uint leftover = 0u;
        [branch] if (!part.hasVertex && tid < max(vertexCount, triangleCount)) {
            const Leftovers l = leftoversOf(tid, turns, draw, sceneTable, meshletView);
#if defined(LAMP)
            vertex.t1 = asfloat(uint2(l.primitiveSlot, l.vertexStart));
            leftover = l.unused;
#elif defined(SKINNED) && defined(FLUTTERS)
            vertex.t0 = asfloat(uint2(l.primitiveSlot, l.vertexStart));
            vertex.color.xy = asfloat(uint2(l.unused, l.triangles));
            leftover = l.instance;
#elif defined(FLUTTERS)
            vertex.t0.x = asfloat(l.triangles);
            vertex.color.y = asfloat(turns.single ? 0u : l.unused);
            leftover = l.primitiveSlot;
#else
            vertex.t0 = asfloat(uint2(turns.single ? 0u : l.unused, l.primitiveSlot));
#ifndef SKINNED
            vertex.color.x = asfloat(l.triangles);
#endif
            leftover = l.doubled;
#endif
        }
        if (part.hasVertex) {
            [branch] if (!turns.single) {
                at = placeOf(views.rowsNow, id, eye);
                shown = masks.Load((((65535u & id) >> 5u) << 2u) + buf(maskView).base);
            }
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
#ifndef LAMP   // (the title leaves it as it is there)
                d.tangent = rotatedBy(pose.now, d.tangent);
#endif
#endif
                moved = flutterOf(moved, colour.y, colour.z, d.tangent, bitangentOf(d), d.normal, wind, constantsView, sceneTable);
            }
#endif
            now = now + moved.now;

            float3 world = mad(now.z, at.z.xyz, mad(now.y, at.y.xyz, now.x * at.x.xyz)) + at.at;
            const uint hidden = shown & (1u << (id & 31u));
#ifdef LAMP
            // From the camera's cell to the lamp's place.
            world = float3(mad(-32.0f, cells - cellOf(eye.w), mad(32.0f, cells, (eye.xy + world.xy) - stands.xy)), world.z - (stands.z - eye.z));
#endif
            precise float4 clip = c3 + mad(c2, world.z, mad(c1, world.y, c0 * world.x));

            vertex.pos = select(hidden != 0u, float4(0, 0, 0, 1), clip);
#ifdef LAMP
            vertex.t0 = world;
            vertex.t1 = coordinateOf(streams.w, index, size.w);
#else
            vertex.t0 = coordinateOf(streams.w, index, size.w);
#endif
#if defined(LAMP)
#elif defined(FLUTTERS)
            vertex.color = float4(colour, asfloat(0x3b808081u) * float((id >> 16u) & 255u));
#else
            vertex.color = colour;
#endif
#if defined(SKINNED) && defined(FLUTTERS) && !defined(LAMP)
            leftover = asuint(vertex.color.w);
#else
            leftover = hidden;
#endif
        }

        if (tid < triangleCount)
            tris[tid] = trianglesOf(part, leftover, vertexCount, invalid);
        if (!invalid & (tid < vertexCount))
            verts[tid] = vertex;
    }
}
