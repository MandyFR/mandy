// ambient.hlsl - the passes of the light estimated from the picture (crate::ambient), each compiled on its own with its
// name defined. The words of the root constants are ambient.rs' `words`.

#define ROOT "RootConstants(num32BitConstants=12, b0), DescriptorTable(SRV(t0, numDescriptors=2), UAV(u0, numDescriptors=2)), UAV(u2), UAV(u3)"

// The picture is taken in cells, their light is gathered at points.
#define CX 64
#define CY 36
#define CELLS (CX * CY)
#define PX 160
#define PY 90
#define POINTS (PX * PY)

cbuffer Words : register(b0)
{
    // The share of the estimate (of reflections: the most of it one may have).
    float share;
    // Of the creases' shade: how strong, and how far in metres.
    float strength;
    float radius;
    // The distance where the title's depth is 1, in metres, and the tangent of half its field of view.
    float near;
    float tan_y;
    // The picture's size (of the light measured at places: how many there are).
    uint width;
    uint height;
    // How far the slow mean goes towards a frame's own.
    float follow;
    // The most the air and the particles get, in light around; the least the light measured at places has.
    float air;
    // Which of its two images the resolve's light may go to (PACKED, PLAIN), and whether its constants are bound (KNOWN).
    uint bound;
    // Up to how many times the light around the light measured at places may be `air`'s of an hour before (0: none is).
    float past;
};
#define PACKED 1u
#define PLAIN 2u
#define KNOWN 4u

// Of each cell: the light it sends out; at CELLS the slow mean of them all (w: there is one); from PLACES on where it is;
// from SUMS on what its place is made of; from DEPTHS on 1/z at 15x15 spots of it, three in an element, as `place` saw them
// in the frame whose light the next `keep` reads; at WHOLE the slow mean before the lamps were held down (w: the luminance
// of the last frame's own mean), and behind it that light, one a cell.
#define PLACES (CELLS + 1)
#define SUMS (PLACES + CELLS)
#define DEPTHS (SUMS + CELLS)
#define WHOLE (DEPTHS + 75 * CELLS)
RWStructuredBuffer<float4> cells : register(u2);

// Three a point: red, green and blue, each a direction and a mean; at READY whether there are any. From OTHERS on three
// more a point, three times: the light at the nearest surface of the point's tile, at the farthest and at one between, where
// they are not the point's own; from OTHER_Z on, one a point, how far its own and those three are (0: none). At MORE how many
// of those surfaces there are, then for each where it is and where its light goes.
#define READY (POINTS * 3)
#define OTHERS (READY + 1)
#define OTHER_Z (OTHERS + POINTS * 9)
#define MORE (OTHER_Z + POINTS)
#if defined(GATHER) || defined(GATHER_MORE)
// (As bytes, for the count.)
RWByteAddressBuffer points : register(u3);
void put(uint at, float4 v) { points.Store4(at * 16, asuint(v)); }
#elif !defined(MEASURED)
RWStructuredBuffer<float4> points : register(u3);
#endif

static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);
// The new frame's part of a cell's light and place: a lamp so small that the jitter shows it in one frame and not in the
// next pumps otherwise.
static const float NEW = 0.5;
// A texel counts for no more than this many times the slow mean. The title lights what is beside a lamp itself; the lamp's
// light from cells as coarse as these moved over the ground and the trees with the view. What it takes is given back evenly.
static const float LAMP_MOST = 3.0;
// The slow mean's part of a point's light: the brightness follows what comes into view otherwise.
static const float HELD = 0.5;

#if defined(PLACE) || defined(GATHER) || defined(RAISE)
Texture2D<float> depth : register(t0);

// The point seen at a texel, in metres from the eye (x right, y up, z away).
float3 seen(int2 p, float2 size)
{
    float d = depth.Load(int3(clamp(p, int2(0, 0), int2(size) - 1), 0));
    float z = min(near / max(d, 1e-7), 1000.0);
    float2 ndc = (float2(p) + 0.5) / size * 2.0 - 1.0;
    return float3(ndc.x * tan_y * size.x / size.y * z, -ndc.y * tan_y * z, z);
}
#endif

#ifdef KEEP
// Behind the program that keeps the light the visible surfaces send out: a group a cell, a thread for each of its 25 places.
RWTexture2D<float3> radiance : register(u0);
groupshared float3 part_light[25];
groupshared float3 part_whole[25];
groupshared float4 part_place[25];
[RootSignature(ROOT)]
[numthreads(5, 5, 1)]
void main(uint3 at : SV_GroupID, uint3 part : SV_GroupThreadID, uint one : SV_GroupIndex)
{
    uint w, h;
    radiance.GetDimensions(w, h);
    uint cell = at.y * CX + at.x;
    uint2 spot = at.xy * 5 + part.xy;
    // Every texel of the place, not one: a sample found a small lamp in one frame and missed it in the next.
    uint2 a = spot * uint2(w, h) / uint2(CX * 5, CY * 5);
    uint2 b = max((spot + 1) * uint2(w, h) / uint2(CX * 5, CY * 5), a + 1);
    float2 spots = float2(CX, CY) * 15.0 / float2(w, h);
    float2 first = float2(spot) * 3.0;
    uint from = DEPTHS + cell * 75 + one * 3;
    float3x3 away = float3x3(cells[from].xyz, cells[from + 1].xyz, cells[from + 2].xyz);
    // By the last frame's own mean where that is more: a dark picture that turns bright is not held down until the slow mean
    // has followed.
    float room = max(dot(cells[CELLS].rgb, LUMA), cells[WHOLE].w);
    float most = cells[CELLS].w > 0.0 ? clamp(LAMP_MOST * room, 1e-3, 20.0) : 20.0;
    float3 light = 0, whole = 0;
    float4 where_it_is = 0;
    for (uint ty = a.y; ty < b.y; ty++)
    {
        float down = (float(ty) + 0.5) * spots.y - first.y;
        float3 row = down < 1.0 ? away[0] : down < 2.0 ? away[1] : away[2];
        for (uint tx = a.x; tx < b.x; tx++)
        {
            float3 t = radiance[uint2(tx, ty)];
            // (Compared, so that what is no number is no light.)
            t = float3(t.r > 0.0 ? min(t.r, 65504.0) : 0.0, t.g > 0.0 ? min(t.g, 65504.0) : 0.0, t.b > 0.0 ? min(t.b, 65504.0) : 0.0);
            t /= max(1.0, dot(t, LUMA) / 20.0);
            whole += t;
            t /= max(1.0, dot(t, LUMA) / most);
            light += t;
            // Where this light is: each texel by its light and by 1/z, so that the sky behind a lamp does not pull it away.
            // (The small part is for a cell without light.)
            float across = (float(tx) + 0.5) * spots.x - first.x;
            float z = across < 1.0 ? row.x : across < 2.0 ? row.y : row.z;
            where_it_is += (dot(t, LUMA) + 1e-6) * float4(tx, ty, 1.0, z);
        }
    }
    float texels = float((b.x - a.x) * (b.y - a.y));
    part_light[one] = light / texels;
    part_whole[one] = whole / texels;
    part_place[one] = where_it_is;
    GroupMemoryBarrierWithGroupSync();
    if (one != 0)
        return;
    light = 0;
    whole = 0;
    where_it_is = 0;
    for (uint i = 0; i < 25; i++)
    {
        light += part_light[i] / 25.0;
        whole += part_whole[i] / 25.0;
        where_it_is += part_place[i];
    }
    float4 was = cells[cell];
    cells[cell] = float4(was.w > 0.0 ? lerp(was.rgb, light, NEW) : light, 1.0);
    cells[WHOLE + 1 + cell] = float4(whole, 1.0);
    // From the sums of the texels to those of the directions.
    float2 ndc = (where_it_is.xy + 0.5 * where_it_is.z) * 2.0 / float2(w, h) - where_it_is.z;
    where_it_is.xy = float2(ndc.x * tan_y * float(w) / float(h), -ndc.y * tan_y);
    float4 before = cells[SUMS + cell];
    if (was.w > 0.0 && before.w > 0.0)
        where_it_is = lerp(before, where_it_is, NEW);
    cells[SUMS + cell] = where_it_is;
    // (No depth yet: a cell without a place counts for nothing.)
    float3 p = where_it_is.w > 1e-9 ? where_it_is.xyz / where_it_is.w : 0.0;
    cells[PLACES + cell] = float4(p, p.z * p.z);
}
#endif

#ifdef MEAN
// A thread a column of the cells.
groupshared float3 column[CX];
groupshared float3 column_whole[CX];
[RootSignature(ROOT)]
[numthreads(CX, 1, 1)]
void main(uint one : SV_GroupIndex)
{
    float3 sum = 0, whole = 0;
    for (uint i = one; i < CELLS; i += CX)
    {
        sum += cells[i].rgb;
        whole += cells[WHOLE + 1 + i].rgb;
    }
    column[one] = sum;
    column_whole[one] = whole;
    GroupMemoryBarrierWithGroupSync();
    if (one != 0)
        return;
    for (uint c = 1; c < CX; c++)
    {
        sum += column[c];
        whole += column_whole[c];
    }
    float3 now = sum / CELLS;
    float4 was = cells[CELLS];
    // Four times slower down than up: a lamp that leaves the view does not darken the room at once.
    float rate = was.w <= 0.0 ? 1.0 : dot(now, LUMA) < dot(was.rgb, LUMA) ? follow * 0.25 : follow;
    cells[CELLS] = float4(lerp(was.rgb, now, rate), 1.0);
    // (At the same rate: their difference is only what the lamps were held down by.)
    cells[WHOLE] = float4(lerp(cells[WHOLE].rgb, whole / CELLS, rate), dot(now, LUMA));
}
#endif

#ifdef PLACE
// The depth now, for the `keep` that comes later in the frame: put at the next frame's, a lamp's light was on what had come
// to its texel as the camera turned.
[RootSignature(ROOT)]
[numthreads(8, 4, 1)]
void main(uint3 at : SV_DispatchThreadID)
{
    // (The list of the gather that follows starts anew.)
    if (all(at.xy == 0))
        points[MORE] = 0;
    float2 size = float2(width, height);
    uint cell = at.y * CX + at.x;
    for (uint i = 0; i < 75; i++)
    {
        // Three spots in a row of one of the 25 places.
        uint2 first = uint2(i / 3 % 5 * 3, i / 15 * 3 + i % 3);
        float3 d;
        for (uint j = 0; j < 3; j++)
        {
            float2 in_cell = (float2(first.x + j, first.y) + 0.5) / 15.0;
            d[j] = depth.Load(int3(min(uint2((float2(at.xy) + in_cell) * size / float2(CX, CY)), uint2(size) - 1), 0));
        }
        cells[DEPTHS + cell * 75 + i] = float4(max(max(d, 1e-7) / near, 0.001), 0.0);
    }
}
#endif

#if defined(GATHER) || defined(GATHER_MORE)
// The cells' light at a place, put at `at0`: each counts by the share of the place's surroundings it covers.
void light_at(float3 p, uint at0)
{
    float r2 = 0.25 + 0.0025 * p.z * p.z;
    float whole = 0;
    float3 toward = 0, light = 0, red = 0, green = 0, blue = 0;
    for (uint i = 0; i < CELLS; i++)
    {
        float4 c = cells[PLACES + i];
        float3 l = cells[i].rgb;
        float3 d = c.xyz - p;
        float dd = dot(d, d);
        float w = c.w / (dd + r2);
        float3 dir = d / sqrt(dd + 0.25 * r2);
        whole += w;
        toward += w * dir;
        light += w * l;
        red += w * l.r * dir;
        green += w * l.g * dir;
        blue += w * l.b * dir;
    }
    whole = max(whole, 1e-6);
    light /= whole;
    toward /= whole;
    put(at0, float4(red / whole - light.r * toward, light.r));
    put(at0 + 1, float4(green / whole - light.g * toward, light.g));
    put(at0 + 2, float4(blue / whole - light.b * toward, light.b));
}
#endif

#ifdef GATHER
void list(float3 surface, uint at0)
{
    uint slot;
    points.InterlockedAdd(MORE * 16, 1, slot);
    points.Store4((MORE + 1 + slot) * 16, uint4(asuint(surface), at0));
}

[RootSignature(ROOT)]
[numthreads(32, 1, 1)]
void main(uint3 at : SV_DispatchThreadID)
{
    // (The CPU can record a gather behind a keep that runs after it.)
    if (cells[CELLS].w == 0.0)
        return;
    float2 size = float2(width, height);
    uint one = at.y * PX + at.x;
    float3 p = seen(int2((float2(at.xy) + 0.5) * size / float2(PX, PY)), size);
    light_at(p, one * 3);
    // A point shows one surface and its tile may hold more, the bar of a door and what is behind it: missed by the point, a
    // bar took the light of the room behind and flashed as the camera moved.
    float3 nearest = p, farthest = p;
    float bend = 0.0;
    float before[18];
    float3 tile[36];
    for (uint i = 0; i < 36; i++)
    {
        float2 in_tile = (float2(i % 6, i / 6) + 0.5) / 6.0;
        float3 o = seen(int2((float2(at.xy) + in_tile) * size / float2(PX, PY)), size);
        tile[i] = o;
        if (o.z < nearest.z)
            nearest = o;
        if (o.z > farthest.z)
            farthest = o;
        // 1/z is even across a flat surface however it leans: two spots on opposite sides make twice the point's. Where they
        // do not, an edge runs through.
        float d = p.z / o.z;
        if (i < 18)
            before[i] = d;
        else
            bend = max(bend, abs(before[35 - i] + d - 2.0));
    }
    float apart = bend > 0.03 ? 1.02 : 1.1;
    float3 others = float3(nearest.z * apart < p.z ? nearest.z : 0.0, farthest.z > p.z * apart ? farthest.z : 0.0, 0.0);
    // Of the surfaces between, the one most apart from the point's own, the nearest and the farthest.
    float3 between = p;
    float most_apart = apart;
    for (uint j = 0; j < 36; j++)
    {
        float z = tile[j].z;
        float off = min(max(z, p.z) / min(z, p.z), min(z / nearest.z, farthest.z / z));
        if (off > most_apart)
        {
            most_apart = off;
            between = tile[j];
            others.z = z;
        }
    }
    if (others.x > 0.0)
        list(nearest, OTHERS + one * 3);
    if (others.y > 0.0)
        list(farthest, OTHERS + (POINTS + one) * 3);
    if (others.z > 0.0)
        list(between, OTHERS + (2 * POINTS + one) * 3);
    put(OTHER_Z + one, float4(p.z, others));
    if (one == 0)
        put(READY, float4(1, 0, 0, 0));
}
#endif

#ifdef GATHER_MORE
// The listed surfaces' light, shared out evenly: in the gather one bar made all the threads beside it wait.
[RootSignature(ROOT)]
[numthreads(32, 1, 1)]
void main(uint3 at : SV_DispatchThreadID)
{
    if (cells[CELLS].w == 0.0)
        return;
    uint count = min(points.Load(MORE * 16), POINTS * 3);
    for (uint i = at.x; i < count; i += POINTS)
    {
        uint4 one = points.Load4((MORE + 1 + i) * 16);
        light_at(asfloat(one.xyz), one.w);
    }
}
#endif

#ifdef RAISE
// In place of the light the title's resolve made of rays that found nothing.
RWTexture2D<uint> packed_light : register(u0);
RWTexture2D<float3> plain_light : register(u1);
// The title's constants of that program: how it keeps its light.
ByteAddressBuffer frame : register(t1);

// Nine bits of each colour and a shared exponent.
uint pack(float3 c)
{
    c = min(c, 65408.0);
    float top = max(c.r, max(c.g, c.b));
    int e = clamp(int(floor(log2(max(top, 1e-9)))) + 16, 0, 31);
    float scale = exp2(float(24 - e));
    if (top * scale >= 511.5)
    {
        e = min(e + 1, 31);
        scale = exp2(float(24 - e));
    }
    uint3 m = min(uint3(c * scale + 0.5), 511u);
    return m.r | (m.g << 9) | (m.b << 18) | (uint(e) << 27);
}

// How much a surface counts for a texel by how far off in depth it is.
float at_depth(float z, float at)
{
    float off = abs(z - at) / at;
    return 1.0 / ((0.02 + off) * (1.0 + 100.0 * off * off));
}

[RootSignature(ROOT)]
[numthreads(8, 8, 1)]
void main(uint3 at : SV_DispatchThreadID)
{
    // (The title's light stays until there is an estimate.)
    if (at.x >= width || at.y >= height || cells[CELLS].w == 0.0 || points[READY].x == 0.0)
        return;
    float2 size = float2(width, height);
    int2 p = int2(at.xy);
    float3 found = 0;
    // (Nothing is there but the sky: none, as the title has it.)
    if (depth.Load(int3(p, 0)) > 0.0)
    {
        float3 c = seen(p, size);
        float3 l = seen(p + int2(-1, 0), size), r = seen(p + int2(1, 0), size);
        float3 u = seen(p + int2(0, -1), size), d = seen(p + int2(0, 1), size);
        float3 dx = abs(l.z - c.z) < abs(r.z - c.z) ? c - l : r - c;
        float3 dy = abs(u.z - c.z) < abs(d.z - c.z) ? c - u : d - c;
        float3 n = normalize(cross(dy, dx) + float3(0, 0, -1e-9));
        if (dot(n, c) > 0.0)
            n = -n;
        // How open it is: the creases' shade.
        float open = 1.0;
        float px = min(radius * size.y / (2.0 * tan_y * c.z), 128.0);
        float noise = frac(52.9829189 * frac(dot(float2(p), float2(0.06711056, 0.00583715))));
        if (strength > 0.0 && px >= 1.5 && c.z < 400.0)
        {
            float shut = 0.0;
            const int N = 12;
            for (int i = 0; i < N; i++)
            {
                float a = i * 2.399963 + noise * 6.2831853;
                float2 o = float2(cos(a), sin(a)) * (sqrt((i + 0.5) / N) * px);
                float3 v = seen(p + int2(round(o)), size) - c;
                float vv = dot(v, v);
                float over = dot(v, n) - 0.004 * c.z - 0.005;
                shut += max(over, 0.0) / sqrt(vv + 1e-6) * saturate(1.0 - vv / (radius * radius));
            }
            open = saturate(1.0 - strength * 2.0 * shut / N);
        }
        // Between the four points around, the surfaces at its own depth first; which four is dithered a little.
        float2 g = (float2(p) + 0.5) / size * float2(PX, PY) - 0.5 + (noise - 0.5) * 0.5;
        int2 g0 = int2(floor(g));
        float2 f = g - float2(g0);
        float4 sr = 0, sg = 0, sb = 0;
        float sum = 0;
        for (int k = 0; k < 4; k++)
        {
            int2 q = clamp(g0 + int2(k & 1, k >> 1), int2(0, 0), int2(PX, PY) - 1);
            uint one = q.y * PX + q.x;
            float4 zs = points[OTHER_Z + one];
            float2 b = float2(k & 1 ? f.x : 1 - f.x, k >> 1 ? f.y : 1 - f.y);
            for (uint j = 0; j < 4; j++)
            {
                if (zs[j] <= 0.0)
                    continue;
                uint at0 = one * 3 + (j == 0 ? 0 : OTHERS + (j - 1) * POINTS * 3);
                float w = (b.x * b.y + 1e-3) * at_depth(zs[j], c.z);
                sr += w * points[at0];
                sg += w * points[at0 + 1];
                sb += w * points[at0 + 2];
                sum += w;
            }
        }
        sum = max(sum, 1e-12);
        float3 all_round = float3(sr.w, sg.w, sb.w) / sum;
        found = all_round + 1.2 * float3(dot(sr.xyz, n), dot(sg.xyz, n), dot(sb.xyz, n)) / sum;
        found = clamp(found, 0.2 * all_round, 2.5 * all_round);
        float3 evenly = max(cells[WHOLE].rgb - cells[CELLS].rgb, 0.0);
        found = (lerp(found, cells[CELLS].rgb, HELD) + evenly) * share * open;
        found = float3(found.r > 0.0 ? found.r : 0.0, found.g > 0.0 ? found.g : 0.0, found.b > 0.0 ? found.b : 0.0);
        found = min(found, 65408.0);
    }
    bool packed = (bound & PACKED) != 0;
    if ((bound & PLAIN) != 0 && packed && (bound & KNOWN) != 0)
        packed = frame.Load(44) != 0;
    if (packed)
        packed_light[p] = pack(found);
    else
        plain_light[p] = found;
}
#endif

#if defined(AIR) || defined(MIRRORED)
// The light around in a direction of the picture, by the points; the slow mean before there are any.
float3 around(float2 uv)
{
    uint2 q = min(uint2(uv * float2(PX, PY)), uint2(PX - 1, PY - 1));
    uint at0 = (q.y * PX + q.x) * 3;
    float3 there = float3(points[at0].w, points[at0 + 1].w, points[at0 + 2].w);
    return points[READY].x == 0.0 ? cells[CELLS].rgb : there;
}
#endif

#ifdef AIR
// The air, and what particles and see-through surfaces get: no more than the light around. The rays that found nothing gave
// them the sky's, indoors too: a veil, and white specks.
RWTexture3D<float3> scattered : register(u0);
[RootSignature(ROOT)]
[numthreads(8, 8, 2)]
void main(uint3 at : SV_DispatchThreadID)
{
    uint w, h, d;
    scattered.GetDimensions(w, h, d);
    if (at.x >= w || at.y >= h || at.z >= d || cells[CELLS].w == 0.0)
        return;
    // Near, of the room; far, of the surface seen there: towards a window it may be as bright as outside.
    float3 there = around((float2(at.xy) + 0.5) / float2(w, h));
    float most = air * lerp(dot(cells[CELLS].rgb, LUMA), dot(there, LUMA), float(at.z) / float(d));
    float3 c = scattered[at];
    float has = dot(c, LUMA);
    // (Turned round, so that what is no number is no light.)
    if (!(has <= most))
        scattered[at] = has < 1e30 ? c * (most / has) : 0.0;
}
#endif

#ifdef MIRRORED
// The reflections' rays that found nothing: the title gave each the sky, on a floor indoors too. The light around in its
// place, no brighter than the sky was.
RWTexture2D<float3> reflected : register(u0);
[RootSignature(ROOT)]
[numthreads(8, 8, 1)]
void main(uint3 at : SV_DispatchThreadID)
{
    uint w, h;
    reflected.GetDimensions(w, h);
    if (at.x >= w || at.y >= h || cells[CELLS].w == 0.0)
        return;
    float3 most = share * lerp(around((float2(at.xy) + 0.5) / float2(w, h)), cells[CELLS].rgb, 0.2);
    float was = dot(reflected[at.xy], LUMA);
    was = was > 0.0 ? was : 0.0;
    reflected[at.xy] = most * min(1.0, was / max(dot(most, LUMA), 1e-6));
}
#endif

#ifdef MEASURED
// The light the title measures at places of its choosing, by which it lights a phone's screen among others: 56 bytes each,
// nine coefficients of three colours as halves, the first three the mean. The mean is no less than so many times the light
// around (`air`: ambient.rs' `part_measured`). What the pass gave goes into the title's next measurement: where the hour has
// lowered it since, what may still come of that (`past`) counts for nothing.
RWByteAddressBuffer places : register(u3);
[RootSignature(ROOT)]
[numthreads(32, 1, 1)]
void main(uint3 at : SV_DispatchThreadID)
{
    float3 room = cells[WHOLE].rgb;
    // (Turned round, so that what is no number is no light.)
    if (at.x >= width || cells[CELLS].w == 0.0 || !(all(room >= 0.0) && all(room < 1e30)))
        return;
    // The first coefficient of light that is the same from everywhere: the light over the first harmonic,
    // 1 / (2 * sqrt(pi)).
    float3 around = room * share * 3.5449077;
    float3 least = min(around * air, 65000.0);
    uint2 was = places.Load2(at.x * 56);
    float3 mean = float3(f16tof32(was.x), f16tof32(was.x >> 16), f16tof32(was.y));
    mean = float3(mean.x <= 65504.0 ? mean.x : 0.0, mean.y <= 65504.0 ? mean.y : 0.0, mean.z <= 65504.0 ? mean.z : 0.0);
    if (dot(mean, LUMA) <= dot(around, LUMA) * past)
        mean = 0.0;
    uint3 now = f32tof16(max(mean, least));
    places.Store2(at.x * 56, uint2(now.x | now.y << 16, now.z | (was.y & 0xffff0000)));
}
#endif
