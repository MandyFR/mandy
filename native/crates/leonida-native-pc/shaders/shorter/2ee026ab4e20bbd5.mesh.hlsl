// 2ee026ab4e20bbd5, mesh. Position, camera-relative place and one UV; one meshlet or several small ones a group.
//
// Against form 0: a group of one meshlet takes no quotients and no wave reads, the counts go out
// before the vertex work, each triangle is written once, and a quotient of thread numbers is one
// float division. Every user-data row keeps its zero (USER_ZERO, #2811).
// Meshlets put together in one group are alike. Were they not, a slot past the end of its own
// meshlet would give an empty triangle and a zero vertex, where form 0 gives leftover registers.
cbuffer Roots : register(b0, space0) { uint4 c[5]; }
cbuffer Rows : register(b128, space1) { float4 k[4096]; }
ByteAddressBuffer tables : register(t252, space1);
ByteAddressBuffer vertices_ : register(t3, space1);
ByteAddressBuffer meshlets : register(t0, space2);
ByteAddressBuffer lists : register(t2, space2);
ByteAddressBuffer transforms : register(t1, space2);

static const uint LIMIT = 2147483584u;

struct Vertex {
    float4 pos : SV_Position;
    float3 at : TEXCOORD0;
    float2 uv : TEXCOORD1;
};

struct Buf {
    uint slot, base;
};
Buf buf(uint w, uint shift) {
    const bool raw = (int)w < 0;
    Buf b;
    b.slot = min(raw ? 606783u : w & 268435455u, 999999u);
    b.base = raw ? w << 4 : shift;
    return b;
}
Buf buf(uint w) { return buf(w, (w >> 26) & 12); }

uint4 row4(Buf b, uint at) {
    ByteAddressBuffer data = ResourceDescriptorHeap[b.slot];
    return data.Load4(b.base + at);
}

uint bits7(uint x, uint from) { return (x >> from) & 127; }
uint place(uint head, uint vtx) { return ((head >> 3) & 60) * vtx + ((head >> 7) & 33554428u); }

// Both are at most 128. The half keeps the quotient 1/256 and more from the next
// integer, so that the rounding of the division never shows.
uint ratio(uint x, uint by) { return (uint)(((float)x + 0.5) / (float)by); }

// One rounding, as in x + y and x - y. A plain sum could be reordered with its neighbours,
// and `precise` would reach every FMad before it, which form 0 leaves free.
float3 plus(float3 x, float3 y) { return mad(-x, -1, y); }
float3 minus(float3 x, float3 y) { return mad(y, -1, x); }

// The word of the culled list for this meshlet, negative where there is none.
int listed(uint cmd, uint shifts, uint user, uint slot, inout uint total) {
    uint at, view;
    if (cmd & 0x08000000) {
        const uint w = lists.Load(((cmd << 2) & 536870908u) + ((shifts >> 24) & 12));
        if (cmd >> 29) {
            total = w >> 15;
            slot = min(total - 1, slot);
        }
        if ((w & 32767) == 32767) return -1;
        const Buf b = buf(tables.Load(((user >> 5) << 2) + 200));
        ByteAddressBuffer views = ResourceDescriptorHeap[b.slot];
        view = min(views.Load(b.base + 2040) & 134217727u, 606782u);
        at = ((w & 32767) << 4) + slot;
    } else {
        view = cmd & 1023;
        at = ((cmd >> 6) & 2097136u) + slot;
    }
    Buffer<float4> list = ResourceDescriptorHeap[view];
    return asint(list[min(at, 134217727u)].x);
}

[numthreads(128, 1, 1)]
[outputtopology("triangle")]
void main(uint tid : SV_GroupIndex, uint3 group : SV_GroupID,
          out vertices Vertex verts[128], out indices uint3 tris[128]) {
    const uint zero = c[4].y;
    const uint2 user = c[2 + zero].xy;
    const uint cmd = c[3 + zero].y;
    const uint shifts = c[4 + zero].z;
    const uint merge = cmd >> 29;
    const uint mesh = (shifts >> 28) & 12;
    const uint4 head = meshlets.Load4(mesh);

    // The meshlet of this thread's vertex and triangle, counted from the first of the group.
    const uint first = (group.x & 33554431u) << merge;
    uint ofVertex = 0, ofTriangle = 0;
    [branch] if (merge != 0) {
        ofVertex = ratio(tid, bits7(head.w, 0) + 1);
        ofTriangle = ratio(tid, bits7(head.w, 7) + 1);
    }
    const uint slot = first + ofVertex;

    uint total = 0;
    int word = -1;
    [branch] if (cmd & 0x10000000) word = listed(cmd, shifts, user.x, slot, total);

    uint piece = slot, instance = 0;
    const uint pieces = head.x & 131071u;
    [branch] if (word >= 0) {
        piece = (uint)word & 65535u;
        instance = (uint)word >> 16;
    } else if (slot >= pieces) {
        // Mostly the instances of a mesh of one meshlet.
        [branch] if (pieces > 1) {
            instance = slot / pieces;
            piece = slot - instance * pieces;
        } else {
            instance = slot;
            piece = 0;
        }
    }

    const uint2 desc = meshlets.Load2(mesh + 12 + (piece << 4));
    const uint start = ((head.x << 4) & 2097136u) | 12u;
    const uint nv = bits7(desc.x, 0) + 1, np = bits7(desc.x, 7) + 1;
    uint verticesHere = nv, trianglesHere = np;     // what this thread's meshlet gives,
    uint numVertices = nv, numTriangles = np;       // and what the group declares
    bool none = false;
    [branch] if (merge != 0) {
        const uint n = min(first + (1u << merge), total) - first;
        verticesHere = n * nv;
        trianglesHere = n * np;
        numVertices = WaveReadLaneFirst(verticesHere);
        numTriangles = WaveReadLaneFirst(trianglesHere);
        none = numVertices - 1 >= 128 || numTriangles - 1 >= 128;
    }

    SetMeshOutputCounts(none ? 1 : numVertices, none ? 1 : numTriangles);
    if (none) {
        if (tid == 0) tris[tid] = uint3(0, 0, 0);
        return;
    }
    if (tid < numTriangles) {
        uint3 t = uint3(0, 0, 0);
        if (tid < trianglesHere) {
            const uint at = (((desc.x << 1) & 65536u) | (desc.y >> 16)) + tid - np * ofTriangle;
            const uint w = meshlets.Load(min(start + (at << 2), LIMIT - mesh) + mesh);
            t = uint3(bits7(w, 0), bits7(w, 7), bits7(w, 14)) + nv * ofTriangle;
            t = all(t < numVertices) ? t : uint3(0, 0, 0);
        }
        tris[tid] = t;
    }
    if (tid >= numVertices) return;

    Vertex v = (Vertex)0;
    if (tid < verticesHere) {
        const uint at = start + (head.y << 2)
                      + (((((desc.x << 2) & 65536u) | (desc.y & 65535u)) + tid - nv * ofVertex) << 1);
        const uint pair = meshlets.Load(min(mesh + (at & 0x7ffffffc), LIMIT));
        const uint vtx = (at & 2) ? pair >> 16 : pair & 65535u;

        const uint4 streams = vertices_.Load4(0);
        const float4 low = vertices_.Load<float4>(96), scale = vertices_.Load<float4>(112);
        const uint table = (user.y >> 5) << 2;
        const uint2 perInstance = tables.Load2(table + 12);
        const Buf view = buf(tables.Load(table + 28), 0);

        const uint2 p = vertices_.Load2(place(streams.x, vtx));
        const float3 xyz = mad(float3(uint3(p.x >> 8, (p.x & 255) | ((p.y << 8) & 16776960u), p.y >> 16)),
                               scale.xyz, low.xyz);
        const uint order = asuint(low.w);
        const float3 local = select(order == 0, xyz.zyx, select(order == 1, xyz.yzx, xyz));

        // Two floats, or two shorts in one word. The second read stays inside the vertex.
        const uint uvAt = place(streams.w, vtx);
        const bool whole = (streams.w & 15) == 2;
        const uint u0 = vertices_.Load(uvAt), u1 = vertices_.Load(uvAt + select(whole, 4u, 0u));
        // Rounding is symmetric and the two products add up to exactly 1 at 32767:
        // only -32768 needs a limit.
        const float2 s = float2((int)(u0 << 16) >> 16, (int)u0 >> 16);
        precise float2 uv = s * 3.05175781e-05 + s * 9.31350996e-10;
        v.uv = select(whole, asfloat(uint2(u0, u1)), scale.w * max(uv, -1));

        const Buf ids = buf(perInstance.x), hides = buf(perInstance.y);
        ByteAddressBuffer idData = ResourceDescriptorHeap[ids.slot];
        const uint id = idData.Load(min(instance << 2, LIMIT - ids.base) + ids.base);
        ByteAddressBuffer hideData = ResourceDescriptorHeap[hides.slot];
        const bool hidden = (hideData.Load(hides.base + ((id >> 3) & 8188)) >> (id & 31)) & 1;

        const uint row = ((id & 65535u) << 6) + ((shifts >> 26) & 12);
        const float4 m0 = transforms.Load<float4>(row);
        const float4 m1 = transforms.Load<float4>(row + 16);
        const float4 m2 = transforms.Load<float4>(row + 32);
        const float3 turned = mad(local.z, m2.xyz, mad(local.y, m1.xyz, m0.xyz * local.x));

        // The place less the camera's, taken through an origin and 32 m tiles in x and y.
        const float4 origin = asfloat(row4(view, 208));
        const float2 tile = float2((int)(asuint(origin.w) << 16) >> 16, asint(origin.w) >> 16);
        const float3 camera = k[25 + zero].xyz, base = float3(m0.w, m1.w, m2.w);
        const float2 cell = trunc(base.xy * 0.03125), cameraCell = trunc(camera.xy * 0.03125);
        const float3 fromOrigin = base - origin.xyz;
        const float2 inTile = mad(32, cell - tile, mad(-32, cell, fromOrigin.xy));
        const float3 moved = plus(turned, float3(inTile, fromOrigin.z));
        const float2 xy = minus(plus(moved, origin.xyz), camera).xy;
        v.at.xy = mad(-32, cameraCell - tile, mad(32, cameraCell, xy));
        v.at.z = minus(moved, camera - origin.xyz).z;

        const float4 clip = k[32 + zero] + mad(k[31 + zero], v.at.z, mad(k[30 + zero], v.at.y, k[29 + zero] * v.at.x));
        v.pos = select(hidden, float4(0, 0, 0, 1), clip);
    }
    verts[tid] = v;
}
