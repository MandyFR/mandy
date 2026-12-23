// motion.hlsl - the motion of what the title's reflections show, for DLSS Ray Reconstruction
// (crate::rr::motion, which sets CHECK and the water's test in front of it).
//
// A flat mirror shows a thing as far behind itself as the ray went from it: the image lies on the line from the eye
// through the pixel, at the mirror's depth and the ray's length further along that line. The pass takes the image into
// the camera of the upscale before and gives the way from the pixel to there, in the units and the direction of the
// title's own motion vectors. Neither camera has jitter. A pixel the image's motion is not known of has the title's.

cbuffer Frame : register(b0)
{
    uint2 size;
    uint have;            // what there is: the bits below
    uint unused;
    float2 to_pixels;     // the title's vectors to render pixels
    float2 depth;         // a depth value d is depth.y / (d + depth.x) in front of the camera
    float2 lens;          // clip x and y scale, now and at the upscale before
    float2 lens_before;
    float4 right_before;  // from a point of the camera now (its eye's way in w) to the axes of the one before
    float4 up_before;
    float4 back_before;
};
#define SCENE_RAYS 1u
#define WATER_RAYS 2u
#define WATER 4u
#define CAMERAS 8u
#define SAMPLES 16u

Texture2D<float4> g_normal : register(t0);  // the guide: the world's normal, roughness in alpha
Texture2D<float> g_depth : register(t1);
Texture2D<float2> g_vectors : register(t2);
Texture2D<float> g_went : register(t3);     // the guide: how far the pixel's ray went
Texture2D<float4> w_surface : register(t4);
Texture2D<float> w_depth : register(t5);
Texture2D<float> g_glass : register(t6);
RWTexture2D<float2> o_vectors : register(u0);
#if CHECK
RWTexture2D<float2> o_samples : register(u1);
#endif

// The largest half: a ray that found nothing.
static const float FAR = 65504.0;
// Roughness from which a surface shows no image, and from which it begins to blur away.
static const float ROUGH = 0.65;
static const float BLURS = 0.45;

// The depth in front of the camera of what stands at pixel `p` (0: nothing), and whether that is water.
float depth_at(uint2 p, out bool wet)
{
    float d = g_depth[p];
    wet = (have & WATER) != 0u && water_stands(w_surface[p], w_depth[p], d);
    if (wet)
        d = w_depth[p];
    return d > 0.0 && d <= 1.0 ? depth.y / (d + depth.x) : 0.0;
}

// One over the depth of the image of a thing `went` from a surface at depth `z`, on a line that goes `shrink` deeper
// for each metre of its length. 0, for a ray that found nothing: as far as there is.
float nearness(float z, float went, float shrink)
{
    return went >= FAR ? 0.0 : rcp(z + went * shrink);
}

// The mean of that over the pixels around `p` of the same surface: this and not the distance is what the image's motion
// goes by, so a ray that found nothing beside one that did counts as one, and does not drown it.
float nearness_around(uint2 p, float z, float3 normal, bool wet, float went, float shrink)
{
    float sum = nearness(z, went, shrink);
    float count = 1.0;
    [loop] for (int y = -2; y <= 2; ++y)
    {
        [loop] for (int x = -2; x <= 2; ++x)
        {
            int2 at = int2(p) + int2(x, y);
            if ((x == 0 && y == 0) || any(at < 0) || any(at >= int2(size)))
                continue;
            float beside = g_went[at];
            if (!(beside > 0.0) || !isfinite(beside))
                continue;
            float4 other = g_normal[at];
            if (other.a >= ROUGH || dot(normal, other.xyz) < 0.95)
                continue;
            bool its_wet;
            float its_z = depth_at(at, its_wet);
            if (its_wet != wet || abs(its_z - z) > 0.02 * z)
                continue;
            sum += nearness(z, beside, shrink);
            count += 1.0;
        }
    }
    return sum / count;
}

// The way from `ndc`, where the line of view `view` (to depth 1) meets the screen, to where the camera before saw the
// point of that line `near` one over its depth away: in render pixels, x right and y down. False: not in front of it.
bool way_back(float3 view, float near, float2 ndc, out float2 way)
{
    float4 at = float4(view, near);
    float3 before = float3(dot(right_before, at), dot(up_before, at), dot(back_before, at));
    way = float2(0.0, 0.0);
    if (!(before.z < -0.0001))
        return false;
    way = (before.xy * lens_before / -before.z - ndc) * float2(0.5, -0.5) * float2(size);
    return all(isfinite(way));
}

// The vector for pixel `p`, whose own is `own`, and how much of it is the image's (`share`).
float2 vector_of(uint2 p, float2 own, out float share)
{
    share = 0.0;
    if ((have & CAMERAS) == 0u)
        return own;
    float4 surface = g_normal[p];
    if (!all(isfinite(surface)) || surface.a >= ROUGH || dot(surface.xyz, surface.xyz) < 0.5)
        return own;
    bool wet;
    float z = depth_at(p, wet);
    if (!(z > 0.0) || !isfinite(z) || (have & (wet ? WATER_RAYS : SCENE_RAYS)) == 0u)
        return own;
    // Glass is drawn over the surface the guides hold, and hides its image. The title's water is in the same mask, and
    // there the guides hold the water itself.
    if (!wet && g_glass[p] > 0.1)
        return own;
    float went = g_went[p];
    if (!(went > 0.0) || !isfinite(went))
        return own;
    float2 ndc = (float2(p) + 0.5) / float2(size) * float2(2.0, -2.0) + float2(-1.0, 1.0);
    float3 view = float3(ndc / lens, -1.0);
    float titles = saturate((surface.a - BLURS) / (ROUGH - BLURS));
    if (!wet)
    {
        // A mirror that moves by itself (a car) is not where the cameras alone have it: the title's vector, from a
        // pixel of difference on. (Not asked of water, whose pixels may have the vectors of the ground below.)
        float2 still;
        if (!way_back(view, rcp(z), ndc, still))
            return own;
        titles = max(titles, smoothstep(0.75, 1.25, length(still - own * to_pixels)));
        if (titles >= 1.0)
            return own;
    }
    float near = nearness_around(p, z, surface.xyz, wet, went, rsqrt(dot(view, view)));
    float2 way;
    if (!way_back(view, near, ndc, way))
        return own;
    float2 its = way / to_pixels;
    if (!all(isfinite(its)) || any(abs(its) > FAR))
        return own;
    share = 1.0 - titles;
    return lerp(its, own, titles);
}

[RootSignature("RootConstants(num32BitConstants=24, b0), DescriptorTable(SRV(t0, numDescriptors=7), UAV(u0, numDescriptors=2))")]
[numthreads(8, 8, 1)]
void image_vectors(uint3 id : SV_DispatchThreadID)
{
    if (any(id.xy >= size))
        return;
    float2 own = g_vectors[id.xy];
    float share = 0.0;
    float2 its = float2(0.0, 0.0);
    if (all(isfinite(own)) && all(abs(own) <= FAR))
        its = vector_of(id.xy, own, share);
    o_vectors[id.xy] = its;
#if CHECK
    if ((have & SAMPLES) != 0u && all((id.xy & 15u) == 0u))
    {
        // What is there: water with its share of glass, a smooth dry surface, another. Then the image's share.
        bool wet;
        depth_at(id.xy, wet);
        float there = wet ? saturate(g_glass[id.xy]) : (g_normal[id.xy].a < ROUGH ? -1.0 : -2.0);
        o_samples[id.xy / 16u] = float2(there, share);
    }
#endif
}
