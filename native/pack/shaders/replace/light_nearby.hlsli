#ifndef LEONIDA_NATIVE_LIGHT_NEARBY_INCLUDED
#define LEONIDA_NATIVE_LIGHT_NEARBY_INCLUDED

// For the program that gathers the indirect light over the frames (34fb51b8a0312e82), whose views and samplers these name as it does.
//
// The title looks for a point's light in the four texels of the frame before that it came from. Where none of them fits it shows this frame's few
// rays as they are; and it keeps a light for a frame or two only where that of the nearest probe is unsteady (the four bits its gathering leaves
// for each point). Leaves have both all the time, for they move, are thin, and have probes on them that do the same. By day the sky lights
// them evenly and nobody sees it; at night, by a few lamps, they flicker.
//
// Mandy's own, for the diffuse light alone. Leaves keep what the title finds in its four texels for `LEAVES_KEEP` frames; where it finds nothing,
// they take light of the frame before from a texel or two further on (`light_nearby`). All else, and leaves without any, take the mean of this
// frame's round the point (`light_round`).
//
// Light from nearby is for leaves alone. The ground a wheel has just left finds some within those two texels only along the wheel's edge as it was,
// and has none further in: with it a thin ring stood where the wheel had been.

/// The kind of surface leaves are.
static const uint LEAVES = 3u;
static const int LEAVES_KEEP = 8;
/// So many frames light from nearby counts at most; the second for a point with reflections, whose own frames go by the same number.
static const int NEARBY_KEEPS = 8;
static const int NEARBY_KEEPS_MIRRORED = 4;

/// Light as the title mixes it: what is brighter than one counts for less.
float3 light_pressed(float3 c) { return select(c > 1.0f, sqrt(c), c); }
float3 light_released(float3 c) { return select(c > 1.0f, c * c, c); }

/// The mean of the last frame's light (pressed) in the texels round the four whose upper left one is `corner`, by depth, kind and direction as the
/// title tests them; w: of how many frames it is, 0 if there is none.
float4 light_nearby(float2 from, float2 corner, float2 texel, float2 last, uint kind, float3 N, float z, float depthScale, float depthBias, float exposure)
{
    // The four themselves first: a leaf turns, so for leaves a direction that is far from the same will do.
    static const float2 PLACES[5] = { float2(0.0f, 0.0f), float2(-2.0f, -2.0f), float2(2.0f, 2.0f), float2(2.0f, -2.0f), float2(-2.0f, 2.0f) };
    const float least = select(kind == LEAVES, 0.0f, 0.75f);
    const float invZ = 1.0f / max(9.99999975e-06f, z);
    float4 sum = 0.0f;
    float weights = 0.0f;
    for (uint i = 0u; i < 5u; ++i)
    {
        const float2 at = corner + PLACES[i];
        const float2 uv = (at + 1.0f) * texel;
        // (Gather order: the lower left, the lower right, the upper right, the upper left.)
        const float4 x = at.x + float4(0.0f, 1.0f, 1.0f, 0.0f);
        const float4 y = at.y + float4(1.0f, 1.0f, 0.0f, 0.0f);
        const float4 depths = abs(prevDepthTex.GatherRed(s0, uv));
        const uint4 meta = asuint(prevMetaTex.GatherRed(s0, uv));
        const bool4 there = and(and(and(x >= 0.0f, x < last.x), and(y >= 0.0f, y < last.y)), and(depths != 0.0f, (meta >> 6u) == kind));
        const float4 off = depths - z;
        float4 w = select(there, 1.0f - saturate(min(abs(off), abs(off + depthBias)) * invZ * depthScale), 0.0f);
        if (!any(w > 0.0f))
        {
            continue;
        }
        const float4 ex = mad(prevNormTex.GatherRed(s0, uv), 2.0f, -1.0f);
        const float4 ey = mad(prevNormTex.GatherGreen(s0, uv), 2.0f, -1.0f);
        const float4 nz = 1.0f - abs(ex) - abs(ey);
        const float4 t = saturate(-nz);
        const float4 ox = ex + select(ex >= 0.0f, -t, t);
        const float4 oy = ey + select(ey >= 0.0f, -t, t);
        const float4 alike = (ox * N.x + oy * N.y + nz * N.z) * rsqrt(ox * ox + oy * oy + nz * nz);
        const float4 dx = x - from.x;
        const float4 dy = y - from.y;
        w = select(alike >= least, w / (1.0f + dx * dx + dy * dy), 0.0f);
        const float all = w.x + w.y + w.z + w.w;
        if (all > 0.0f)
        {
            // (What is no number counts as dark here, and does not spread.)
            const float4 r = max(prevDiffTex.GatherRed(s1, uv) * exposure, 0.0f);
            const float4 g = max(prevDiffTex.GatherGreen(s1, uv) * exposure, 0.0f);
            const float4 b = max(prevDiffTex.GatherBlue(s1, uv) * exposure, 0.0f);
            sum.x += dot(w, select(r > 1.0f, sqrt(r), r));
            sum.y += dot(w, select(g > 1.0f, sqrt(g), g));
            sum.z += dot(w, select(b > 1.0f, sqrt(b), b));
            sum.w += dot(w, (float4)(meta & 15u));
            weights += all;
        }
        if (i == 0u && weights > 0.25f)
        {
            break;
        }
    }
    return weights > 0.0f ? sum / weights : 0.0f;
}

/// The mean of this frame's light (pressed) round a point, of what is of its kind and at its depth; `own`: the point's.
float3 light_round(int2 pix, int2 last, uint kind, float z, float2 toDepth, float3 own, float exposure)
{
    const float invZ = 1.0f / max(9.99999975e-06f, z);
    float4 sum = float4(own, 1.0f);
    for (uint i = 0u; i < 9u; ++i)
    {
        const int2 at = pix + 2 * (int2(i % 3u, i / 3u) - 1);
        if (i == 4u || any(at < 0) || any(at > last))
        {
            continue;
        }
        const float depth = depthTex.Load(int3(at, 0)).x;
        const uint flags = gbufMatTex.Load(int3(at, 0)).y;
        const uint low = flags & 7u;
        const uint its = (low & 3u) == 1u ? 1u : low == 2u ? 2u : (low == 3u || (flags & 64u) != 0u) ? 3u : 0u;
        const float off = abs(toDepth.x / ((toDepth.y + 1.0f) - depth) - z) * invZ;
        const float w = (depth != 0.0f && its == kind) ? 1.0f - saturate(20.0f * off) : 0.0f;
        if (w > 0.0f)
        {
            sum += w * float4(light_pressed(max(curDiffTex.Load(int3(at, 0)).xyz * exposure, 0.0f)), 1.0f);
        }
    }
    return sum.xyz / sum.w;
}

#endif
