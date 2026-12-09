
#if defined(PLACE) || defined(GATHER) || defined(RAISE)
#define RESOLVE_DEPTH
#define RS "RootConstants(num32BitConstants=20, b0), DescriptorTable(UAV(u0)), UAV(u1), UAV(u2), DescriptorTable(SRV(t0))"
#else
#define RS "RootConstants(num32BitConstants=20, b0), DescriptorTable(UAV(u0)), UAV(u1), UAV(u2)"
#endif
#define CX 64
#define CY 36
#define CELLS (CX * CY)
#define PX 160
#define PY 90
cbuffer Set : register(b0) {
    float level; float constant; float strength; float radius;
    float near; float tan_y; uint width; uint height;
    float follow; float most; float air; float unused;
    float jump; float fresh; float dt; float lowest;
    // The reflections' guard: the share of them kept, and 1 to bound them by the
    // light around their own place rather than the whole screen's.
    float miss; float local_bound; float spare0; float spare1;
};
// Cells: the light they send out (then, at CELLS, the slow mean), from
// CELLS + 1 on where they are.
RWStructuredBuffer<float4> cells : register(u1);
// Three a point: red, green and blue, each a mean and a direction.
RWStructuredBuffer<float4> points : register(u2);
static const float3 LUMA = float3(0.2126, 0.7152, 0.0722);

// Negative or non-finite colour is no light in that channel.
float clean_channel(float value) {
    return asuint(value) < 0x7f800000u ? value : 0.0;
}
float3 clean_light(float3 value) {
    return float3(clean_channel(value.r), clean_channel(value.g), clean_channel(value.b));
}

#ifdef RESOLVE_DEPTH
Texture2D<float> depth : register(t0);
// The point seen at a texel, in metres from the eye (x right, y up, z away).
float3 seen(int2 p, float2 size) {
    float d = depth.Load(int3(clamp(p, int2(0, 0), int2(size) - 1), 0));
    float z = min(near / max(d, 1e-7), 1000.0);
    float2 ndc = (float2(p) + 0.5) / size * 2.0 - 1.0;
    return float3(ndc.x * tan_y * size.x / size.y * z, -ndc.y * tan_y * z, z);
}
// The surface's facing at a texel, towards the eye, from the depth `step` texels
// around (the side nearer in depth on each axis, as `raise` takes it).
float3 facing(int2 p, float2 size, int step) {
    float3 c = seen(p, size);
    float3 l = seen(p + int2(-step, 0), size), r = seen(p + int2(step, 0), size);
    float3 u = seen(p + int2(0, -step), size), d = seen(p + int2(0, step), size);
    float3 dx = abs(l.z - c.z) < abs(r.z - c.z) ? c - l : r - c;
    float3 dy = abs(u.z - c.z) < abs(d.z - c.z) ? c - u : d - c;
    float3 n = normalize(cross(dy, dx) + float3(0, 0, -1e-9));
    return dot(n, c) > 0.0 ? -n : n;
}
#endif

#ifdef KEEP
RWTexture2D<float3> radiance : register(u0);
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void keep(uint3 at : SV_DispatchThreadID) {
    uint w, h;
    radiance.GetDimensions(w, h);
    float3 sum = 0;
    for (uint y = 0; y < 5; y++) for (uint x = 0; x < 5; x++) {
        uint2 p = uint2((float2(at.xy) + (float2(x, y) + 0.5) / 5.0) * float2(w, h) / float2(CX, CY));
        float3 c = max(radiance[p], 0.0);
        c = any(isnan(c)) || any(isinf(c)) ? 0.0 : c;
        // Lamps and glints count, but not for everything.
        sum += c / max(1.0, dot(c, LUMA) / 20.0);
    }
    cells[at.y * CX + at.x] = float4(sum / 25.0, 1.0);
}
[RootSignature(RS)]
[numthreads(1, 1, 1)]
void mean() {
    float3 sum = 0;
    for (uint i = 0; i < CELLS; i++) sum += cells[i].rgb;
    float4 was = cells[CELLS];
    float3 now = sum / CELLS;
    // (`jump` > 0: a change of more than that factor either way is
    // followed at once, as a new room is.)
    float a = max(dot(now, LUMA), 1e-5), b = max(dot(was.rgb, LUMA), 1e-5);
    bool jumped = jump > 0.0 && max(a / b, b / a) > jump;
    // Its fourth part: seconds since the light around last jumped (from
    // 0.001; 0: nothing kept yet).
    float age = was.a > 0.0 && !jumped ? was.a + dt : 0.001;
    cells[CELLS] = float4(was.a > 0.0 ? lerp(was.rgb, now, jumped ? 1.0 : follow) : now, age);
}
#endif

#ifdef PLACE
[RootSignature(RS)]
[numthreads(8, 4, 1)]
void place(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    float3 p = seen(int2((float2(at.xy) + 0.5) * size / float2(CX, CY)), size);
    cells[CELLS + 1 + at.y * CX + at.x] = float4(p, p.z * p.z);
}
#endif

#ifdef GATHER
groupshared float4 tile_pos[64];
groupshared float3 tile_light[64];
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void gather(uint3 at : SV_DispatchThreadID, uint lid : SV_GroupIndex) {
    bool active = at.x < PX && at.y < PY;
    float3 p = 0;
    float3 n = 0;
    float r2 = 0;
    if (active) {
        float2 size = float2(width, height);
        int2 texel = int2((float2(at.xy) + 0.5) * size / float2(PX, PY));
        p = seen(texel, size);
        r2 = 0.25 + 0.0025 * p.z * p.z;
        // (`LEONIDA_AMBIENT_COSINE`: the point's facing, over about a third of the grid's spacing.)
        if (COSINE) n = facing(texel, size, max(int(size.x / float(PX * 3)), 1));
    }
    float whole = 0;
    float3 toward = 0, light = 0, red = 0, green = 0, blue = 0;
    for (uint base = 0; base < CELLS; base += 64) {
        uint idx = base + lid;
        tile_pos[lid] = cells[CELLS + 1 + idx];
        tile_light[lid] = cells[idx].rgb;
        GroupMemoryBarrierWithGroupSync();
        if (active) for (uint j = 0; j < 64; j++) {
            float4 c = tile_pos[j];
            float3 L = tile_light[j];
            float3 d = c.xyz - p;
            float dd = dot(d, d);
            float w = c.w / (dd + r2);
            float3 dir = d / sqrt(dd + 0.25 * r2);
            // A surface takes light from what lies before it, by the cosine: not
            // from its own plane (a sunlit road lit again by its own sunlit
            // cells) nor from behind it. (A little of everything stays, so that
            // a point no cell faces is not left with nothing.)
            if (COSINE) w *= 0.02 + saturate(dot(d * rsqrt(max(dd, 1e-6)), n));
            whole += w;
            toward += w * dir;
            light += w * L;
            red += w * L.r * dir;
            green += w * L.g * dir;
            blue += w * L.b * dir;
        }
        GroupMemoryBarrierWithGroupSync();
    }
    if (!active) return;
    whole = max(whole, 1e-6);
    light /= whole;
    toward /= whole;
    uint at0 = (at.y * PX + at.x) * 3;
    points[at0] = float4(red / whole - light.r * toward, light.r);
    points[at0 + 1] = float4(green / whole - light.g * toward, light.g);
    points[at0 + 2] = float4(blue / whole - light.b * toward, light.b);
}
#endif

#ifdef AIR
RWTexture3D<float3> scattered : register(u0);
// No more than a multiple of the light around: of the room as the last
// seconds showed it, and of the surface seen in this direction (towards a
// window the air outside may be as bright as the sky is).
[RootSignature(RS)]
[numthreads(8, 8, 2)]
void clear_air(uint3 at : SV_DispatchThreadID) {
    uint w, h, d;
    scattered.GetDimensions(w, h, d);
    if (at.x >= w || at.y >= h || at.z >= d) return;
    uint2 q = min(uint2((float2(at.xy) + 0.5) / float2(w, h) * float2(PX, PY)), uint2(PX - 1, PY - 1));
    uint at0 = (q.y * PX + q.x) * 3;
    float3 seen_there = float3(points[at0].w, points[at0 + 1].w, points[at0 + 2].w);
    float far = float(at.z) / float(d);
    float cap = air * lerp(dot(cells[CELLS].rgb, LUMA), dot(seen_there, LUMA), far);
    float3 c = scattered[at];
    // A cell that holds no number (NaN) or an infinity (its exponent bits all set) is added up
    // along every view ray through it, and the upscaler shows a NaN as black (a black sun, black
    // or white patches). No comparison with a NaN holds, so the cap below let it through: such a
    // cell is no light. After voidopcode/vilocity bf68945 (GPL-3.0), whose volume also carries
    // what the air lets through; this one is colour alone.
    if (any((asuint(c) & 0x7f800000u) == 0x7f800000u)) { scattered[at] = float3(0.0, 0.0, 0.0); return; }
    float has = dot(c, LUMA);
    if (has > cap) scattered[at] = c * (cap / has);
}
#endif

// R9G9B9E5 kept in 32-bit integers (the light and the reflections).
float3 unpack(uint v) {
    return float3(v & 511, (v >> 9) & 511, (v >> 18) & 511) * exp2(float(v >> 27) - 24.0);
}
uint pack(float3 c) {
    c = clamp(c, 0.0, 65408.0);
    float top = max(c.r, max(c.g, c.b));
    int e = clamp(int(floor(log2(max(top, 1e-9)))) + 16, 0, 31);
    float scale = exp2(float(24 - e));
    if (top * scale >= 511.5) { e = min(e + 1, 31); scale = exp2(float(24 - e)); }
    uint3 m = min(uint3(c * scale + 0.5), 511u);
    return m.r | (m.g << 9) | (m.b << 18) | (uint(e) << 27);
}

#ifdef REFLECT
RWTexture2D<uint> kept : register(u0);
// Leonida: a reflection no brighter than `unused` times the room's light,
// and a colour more than twice as strong in one channel as its grey pulled
// towards that grey (nothing lit by the scene does that; a miss's sky or a
// stale history does).
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void guard_reflect(uint3 at : SV_DispatchThreadID) {
    if (at.x >= width || at.y >= height) return;
    // (`miss`: the share kept, `LEONIDA_REFLECT_MISS`; 1 unless asked.)
    float3 c = unpack(kept[at.xy]) * miss;
    if (unused > 0.0) {
        float y = dot(c, LUMA);
        float peak = max(c.r, max(c.g, c.b));
        c = lerp(c, y.xxx, saturate((peak / max(y, 1e-6) - 2.0) * 0.5));
        float around = dot(cells[CELLS].rgb, LUMA);
        if (local_bound > 0.5) {
            // The stand-in's light around this place of the screen (`LEONIDA_REFLECT_LOCAL`).
            uint2 q = min(uint2((float2(at.xy) + 0.5) / float2(width, height) * float2(PX, PY)), uint2(PX - 1, PY - 1));
            uint at0 = (q.y * PX + q.x) * 3;
            around = clean_channel(dot(float3(points[at0].w, points[at0 + 1].w, points[at0 + 2].w), LUMA));
        }
        float cap = unused * max(around, 0.05);
        if (y > cap) c *= cap / y;
    }
    kept[at.xy] = pack(c);
}
#endif

#ifdef RAISE
RWTexture2D<uint> light : register(u0);
[RootSignature(RS)]
[numthreads(8, 8, 1)]
void raise(uint3 at : SV_DispatchThreadID) {
    float2 size = float2(width, height);
    if (at.x >= width || at.y >= height) return;
    int2 p = int2(at.xy);
    float3 c = seen(p, size);
    float3 l = seen(p + int2(-1, 0), size), r = seen(p + int2(1, 0), size);
    float3 u = seen(p + int2(0, -1), size), d = seen(p + int2(0, 1), size);
    float3 dx = abs(l.z - c.z) < abs(r.z - c.z) ? c - l : r - c;
    float3 dy = abs(u.z - c.z) < abs(d.z - c.z) ? c - u : d - c;
    float3 n = normalize(cross(dy, dx) + float3(0, 0, -1e-9));
    if (dot(n, c) > 0.0) n = -n;
    // How open it is (as in beloooo's cd9f78ce).
    float open = 1.0;
    float px = min(radius * size.y / (2.0 * tan_y * c.z), 128.0);
    float noise = frac(52.9829189 * frac(dot(float2(p), float2(0.06711056, 0.00583715))));
    if (strength > 0.0 && px >= 1.5 && c.z < 400.0) {
        float sum = 0.0;
        const int N = 12;
        for (int i = 0; i < N; i++) {
            float a = i * 2.399963 + noise * 6.2831853;
            float2 o = float2(cos(a), sin(a)) * (sqrt((i + 0.5) / N) * px);
            float3 v = seen(p + int2(round(o)), size) - c;
            float vv = dot(v, v);
            float over = dot(v, n) - 0.004 * c.z - 0.005;
            sum += max(over, 0.0) / sqrt(vv + 1e-6) * saturate(1.0 - vv / (radius * radius));
        }
        open = saturate(1.0 - strength * 2.0 * sum / N);
    }
    float3 found;
    if (constant > 0.0) {
        found = float3(1.0, 0.98, 0.94) * constant * open;
        light[p] = pack(found);
        return;
    }
    // Between the four points around, those at its own depth first; which
    // four is dithered a little.
    float2 g = (float2(p) + 0.5) / size * float2(PX, PY) - 0.5 + (noise - 0.5) * 0.5;
    int2 g0 = int2(floor(g));
    float2 f = g - float2(g0);
    float4 sr = 0, sg = 0, sb = 0;
    float sum = 0;
    for (int k = 0; k < 4; k++) {
        int2 q = clamp(g0 + int2(k & 1, k >> 1), int2(0, 0), int2(PX, PY) - 1);
        float z = seen(int2((float2(q) + 0.5) * size / float2(PX, PY)), size).z;
        float2 b = float2(k & 1 ? f.x : 1 - f.x, k >> 1 ? f.y : 1 - f.y);
        float w = (b.x * b.y + 1e-3) / (0.02 + abs(z - c.z) / c.z);
        uint at0 = (q.y * PX + q.x) * 3;
        sr += w * points[at0];
        sg += w * points[at0 + 1];
        sb += w * points[at0 + 2];
        sum += w;
    }
    float3 all = float3(sr.w, sg.w, sb.w) / sum;
    found = all + 1.2 * float3(dot(sr.xyz, n), dot(sg.xyz, n), dot(sb.xyz, n)) / sum;
    found = clamp(found, 0.2 * all, 2.5 * all);
    found = lerp(found, cells[CELLS].rgb, 0.2) * level * open;
    found = clean_light(found);
    // At least the floor (`LEONIDA_AMBIENT_FLOOR`), shaded in creases as the rest.
    found = max(found, float3(1.0, 0.98, 0.94) * lowest * open);
    float3 was = unpack(light[p]);
    // Magenta (green far below red and blue) is what the probes' memory held, not light.
    // Ported from cocainebunnylaboratories/cblvictoryvi 1bf62e1 (after Belobug/VIctory-Belobug-AMD 81ebb7bd, GPL-3.0).
    if (MAGENTA_DROP && was.g < 0.5 * min(was.r, was.b) && max(was.r, was.b) > 0.02) was = 0.0;
    // The same for a neon green far above red and blue (`LEONIDA_AMBIENT_GREEN=1`) and a blue far above green
    // and above red (`LEONIDA_AMBIENT_BLUE=1`). After lobomfz/VIctory-xmem 5a60834 (GPL-3.0), from coastingVI
    // via dfmbrollins/victory-linux-nvidia.
    if (GREEN_DROP && was.g > 1.8 * max(was.r, was.b) && was.g > 0.05) was = 0.0;
    if (BLUE_DROP && was.b > 2.5 * was.g && was.b > was.r && was.b > 0.02) was = 0.0;
    // What the program left counts as far as it can be true: the sky's light
    // outdoors, not the blocks of other memory.
    // For `fresh` seconds after the light around jumped (a new room) the
    // title's leftover counts for no more than the estimate, then up to
    // `most` times it again: its history holds the place before.
    float bound = fresh > 0.0 ? lerp(1.0, most, saturate(cells[CELLS].a / fresh)) : most;
    float top = max(dot(found, LUMA) * bound, 1e-6);
    float has = dot(was, LUMA);
    was *= min(1.0, top / max(has, 1e-6));
    // Leonida (`LEONIDA_AMBIENT_NEAR`): without ray tracing the title's probe resolve leaves stale tiles
    // of 16x16 where its probes found nothing, and `max` kept them as a mosaic on faces and hair; near
    // surfaces take the estimate, and past 100 m what was there comes back, fully by 250 m, for the sky's
    // light. After DoubleGhosty/cool_fox b0906d4 (NoLogicAlan's fix of its issue #151, GPL-3.0).
    float far_off = NEAR_FOUND ? saturate((c.z - 100.0) / 150.0) : 1.0;
    light[p] = pack(lerp(found, max(was, found), far_off));
}
#endif
