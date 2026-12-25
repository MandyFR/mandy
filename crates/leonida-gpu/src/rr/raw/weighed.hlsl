// weighed.hlsl - the samples of the opaque scene's reflections over what the title gathered of them. Behind common.hlsl.
//
// The title gives a bright sample beside dark ones less than its share, in two steps, before it averages, and gives the
// light back over the average; without that a lone ray to a lamp is a white dot for Ray Reconstruction too. The same
// two weights here, each over the average of those of the pixels around on the same surface, with the title's own
// numbers: the picture keeps its light and the dot loses its edge.

cbuffer Set : register(b0)
{
    uint2 size;
    uint screen_at;
    uint outputs;
};
Texture2D<float4> t_samples : register(t0);
Texture2D<float4> t_went : register(t1);
Texture2D<float4> t_material : register(t2);  // the normal in rgb, the roughness in alpha
Texture2D<float4> t_exposure : register(t3);
RWTexture2D<uint> o_packed : register(u0);
RWTexture2D<float4> o_plain : register(u1);

#define SIDE 16       // of a group, in pixels
#define EDGE 8        // around it, for the two steps of four pixels each
#define WINDOW 32
#define REACH 4
#define INNER 24      // the group and the four pixels around it
static const float3 LUMINANCE = float3(0.2125, 0.7154, 0.0721);
// Pixels of one surface: their roughness this near, and the cosine of their normals (0.9, in the squares of 511).
static const float SAME_ROUGHNESS = 0.1;
static const int SAME_NORMAL = 235009;

groupshared float2 g_light[WINDOW * WINDOW];  // the luminance and the roughness; below zero: no sample there
groupshared uint g_normal[WINDOW * WINDOW];
groupshared float g_second[INNER * INNER];
groupshared float g_first_mean[SIDE * SIDE];
groupshared uint g_any;

uint scattered(uint x)
{
    x ^= x >> 16;
    x *= 0x7feb352du;
    x ^= x >> 15;
    x *= 0x846ca68bu;
    x ^= x >> 16;
    return x;
}

float3 normal_of(uint bits)
{
    float2 o = float2(bits & 0xfffu, (bits >> 12) & 0xfffu) * (2.0 / 4095.0) - 1.0;
    float z = 1.0 - abs(o.x) - abs(o.y);
    float t = saturate(-z);
    o.x += o.x >= 0.0 ? -t : t;
    o.y += o.y >= 0.0 ? -t : t;
    return normalize(float3(o, z));
}

uint kept_normal(float3 n)
{
    int3 q = int3(round(clamp(n, -1.0, 1.0) * 511.0));
    return (uint(q.x) & 1023u) | ((uint(q.y) & 1023u) << 10) | ((uint(q.z) & 1023u) << 20);
}

int3 back_normal(uint bits)
{
    return int3(int(bits << 22) >> 22, int(bits << 12) >> 22, int(bits << 2) >> 22);
}

bool same_surface(uint there, float roughness, int3 normal)
{
    float2 other = g_light[there];
    return other.y >= 0.0 && abs(other.y - roughness) <= SAME_ROUGHNESS && dot(back_normal(g_normal[there]), normal) >= SAME_NORMAL;
}

void store(uint2 p, float3 light)
{
    if (keeps_it_packed())
    {
        if (outputs & PACKED)
            o_packed[p] = packed_light(light);
    }
    else if (outputs & PLAIN)
        // (What is no number goes to 0, as in the packed one.)
        o_plain[p] = float4(light.r > 0.0 ? min(light.r, FAR) : 0.0, light.g > 0.0 ? min(light.g, FAR) : 0.0,
                            light.b > 0.0 ? min(light.b, FAR) : 0.0, 0.0);
}

[RootSignature(ROOT)]
[numthreads(SIDE, SIDE, 1)]
void weighed(uint3 group : SV_GroupID, uint3 at : SV_GroupThreadID, uint3 id : SV_DispatchThreadID)
{
    bool ours = of_the_scene(size, screen_at);
    // What the samples were made at and what they are gathered at, over each other.
    float2 exposures = asfloat(t_exposures.Load2(0u));
    // How fast each of the two weights falls with the light, and as many of the pixels around as the title's own filter
    // would take.
    float falls_first = asfloat(t_frame.Load(0x190u));
    float falls_second = asfloat(t_frame.Load(0x90u));
    float around = asfloat(t_frame.Load(0x74u));

    float exposure = t_exposure[uint2(0, 0)].r;
    float to_light = exposures.x * exposure;
    bool known = isfinite(exposure) && exposure > 0.0 && all(isfinite(exposures)) && all(exposures > 0.0)
        && isfinite(exposures.x * exposures.y) && isfinite(falls_first) && falls_first >= 0.0 && isfinite(falls_second)
        && falls_second > 0.0 && isfinite(falls_first * to_light) && isfinite(falls_second * to_light);
    float first = known ? falls_first * to_light : 0.0;
    float second = known ? falls_second * to_light : 0.0;
    float back = known ? exposures.x * exposures.y : 1.0;
    uint most = isfinite(around) && around >= 1.0 ? 1u + uint(round(min(around, 24.0))) : 3u;

    uint lane = at.y * SIDE + at.x;
    if (lane == 0u)
        g_any = 0u;
    GroupMemoryBarrierWithGroupSync();

    // Each lane reads four of the window's pixels, its own first.
    bool inside = all(id.xy < size);
    float3 own = inside ? t_samples[id.xy].rgb : 0.0;
    int2 corner = int2(group.xy) * SIDE - EDGE;
    [unroll] for (uint part = 0u; part < 4u; ++part)
    {
        uint2 w = (at.xy + EDGE + uint2(part & 1u, part >> 1u) * SIDE) & (WINDOW - 1);
        int2 p = corner + int2(w);
        float2 light = float2(0.0, -1.0);
        uint normal = 0u;
        if (all(p >= 0) && all(p < int2(size)) && ray_went(t_went[p].x) != 0.0)
        {
            float4 surface = t_material[p];
            if (isfinite(surface.a) && surface.a >= 0.0 && surface.a <= 1.0)
            {
                float3 c = part == 0u ? own : t_samples[p].rgb;
                c = all(isfinite(c)) ? max(c, 0.0) : 0.0;
                if (part == 0u)
                    InterlockedOr(g_any, 1u);
                uint3 b = uint3(saturate(surface.rgb) * 255.0 + 0.5);
                light = float2(dot(c, LUMINANCE), surface.a);
                normal = kept_normal(normal_of(b.r | (b.g << 8) | (b.b << 16)));
            }
        }
        g_light[w.y * WINDOW + w.x] = light;
        g_normal[w.y * WINDOW + w.x] = normal;
    }
    GroupMemoryBarrierWithGroupSync();

    if (!ours)
        return;
    if (g_any == 0u || !known)
    {
        if (inside)
            store(id.xy, own);
        return;
    }

    // The first weight against the average of some pixels around, and the second by that average.
    for (uint i = lane; i < INNER * INNER; i += SIDE * SIDE)
    {
        uint2 inner = uint2(i % INNER, i / INNER);
        uint2 w = inner + (EDGE - REACH);
        uint here = w.y * WINDOW + w.x;
        float2 light = g_light[here];
        if (light.y < 0.0)
        {
            g_second[i] = -1.0;
            continue;
        }
        int3 normal = back_normal(g_normal[here]);
        float weight = 1.0 / (1.0 + first * light.x);
        float weights = weight;
        float sum = weight * light.x;
        uint count = 1u;
        // In an order of the pixel's own, so that the few taken are not on one side.
        int2 p = corner + int2(w);
        uint order = scattered(uint(p.x) * 1973u ^ uint(p.y) * 9277u ^ 17u);
        uint start = order % 81u;
        uint stride = 11u + 3u * ((order >> 8) & 15u);
        [loop] for (uint step = 0u; step < 81u && count < most; ++step)
        {
            uint k = (start + step * stride) % 81u;
            if (k == 40u)
                continue;
            uint there = uint(int(here) + (int(k / 9u) - REACH) * WINDOW + int(k % 9u) - REACH);
            if (!same_surface(there, light.y, normal))
                continue;
            float its = g_light[there].x;
            float share = 1.0 / (1.0 + first * its);
            sum += share * its;
            weights += share;
            count += 1u;
        }
        g_second[i] = 1.0 / (1.0 + second * (sum / weights));
        if (all(inner >= REACH) && all(inner < REACH + SIDE))
            g_first_mean[(inner.y - REACH) * SIDE + inner.x - REACH] = weights / float(count);
    }
    GroupMemoryBarrierWithGroupSync();

    if (!inside)
        return;
    uint here = (at.y + EDGE) * WINDOW + at.x + EDGE;
    float2 light = g_light[here];
    if (light.y < 0.0)
    {
        store(id.xy, own);
        return;
    }
    int3 normal = back_normal(g_normal[here]);
    uint middle = (at.y + REACH) * INNER + at.x + REACH;
    float sum = 0.0;
    float count = 0.0;
    [loop] for (int y = -REACH; y <= REACH; ++y)
    {
        [loop] for (int x = -REACH; x <= REACH; ++x)
        {
            float its = g_second[uint(int(middle) + y * INNER + x)];
            if (its <= 0.0 || !same_surface(uint(int(here) + y * WINDOW + x), light.y, normal))
                continue;
            sum += its;
            count += 1.0;
        }
    }
    float own_first = 1.0 / (1.0 + first * light.x);
    float own_second = g_second[middle];
    float mean = count > 0.0 ? sum / count : own_second;
    float share = (own_first / g_first_mean[lane]) * (own_second / mean) * back;
    store(id.xy, (all(isfinite(own)) ? max(own, 0.0) : 0.0) * share);
}
