// The light of traced reflections as bright as the engine makes it, for each point's own ray of this picture (src/render/rr/energy.rs): from an earlier port.
//
//   dxc -T cs_6_0 -E main -Fo rr_energy.dxil rr_energy.hlsl
//
// The engine presses its samples together with x / (1 + s * Y(x)), takes their mean and spreads it again: a mean in which bright samples weigh
// less. DLSS would take the plain one of the samples themselves, which is brighter. So each sample is scaled by its weight among its neighbours,
// first in a small group of them (s1), then that group's mean in a window (s2).
//
// With GRAIN (also -E wider) a point of a dull surface shows more than its own sample: the average of those of its surface around it, so scaled, no
// wider than the surface spreads what it mirrors. Among 9 x 9 points first (main), then where it spreads wider among one in four of 17 x 17 of that
// average (wider). What mirrors sharply keeps its own sample to the bit.
cbuffer Constants : register(b0) {
    // Of the frame's constants, and how many neighbours the engine takes.
    float s1_const;
    float s2_const;
    float spatial_taps;
    // How the material's view puts its four numbers.
    uint mapping;
    // The engine's two scales, if no memory of the card's has them.
    float in_scale_const;
    float out_scale_const;
    uint scales_const;
    // What a sample without end becomes: the most the picture holds, or nought.
    float endless;
#ifdef GRAIN
    // The camera as the engine's resolve has it: the way through a point of the picture, one of depth long (across, down, ahead for each axis), and in
    // the fourth numbers what makes its depth a distance. The last of all: whether they are here, or in memory of the card's (`camera`).
    float4 way_x;
    float4 way_y;
    float4 way_z;
#endif
};
Texture2D<float4> samples : register(t0);
Texture2D<uint> rays : register(t1);
Texture2D<float4> material_in : register(t2);
Texture2D<float4> exposure : register(t3);
ByteAddressBuffer scales : register(t0, space1);
RWTexture2D<uint> lit : register(u0);
#ifdef GRAIN
Texture2D<float> depth_in : register(t4);
// How far each ray went, as the engine's resolve reads it.
Texture2D<float4> went : register(t5);
ByteAddressBuffer camera : register(t1, space1);
RWTexture2D<uint> average_out : register(u1);
// The same for the second program, in place of the samples.
Texture2D<uint> average_in : register(t0);
#endif

static const uint win_radius = 4;
static const float max_rough_diff = 0.1;

float4 material(uint2 at) {
    float4 m = material_in[at];
    float from[6] = { m.x, m.y, m.z, m.w, 0.0, 1.0 };
    return float4(from[min(mapping & 7u, 5u)], from[min((mapping >> 3) & 7u, 5u)], from[min((mapping >> 6) & 7u, 5u)], from[min((mapping >> 9) & 7u, 5u)]);
}

static const float3 LUMA = float3(0.2125, 0.7154, 0.0721);

groupshared float2 tile_yr[1024];
groupshared uint tile_n[1024];
groupshared float w2_tile[576];
#ifdef GRAIN
// The mean of the first weight is known for every point that is averaged.
#define MEANS_FROM 0u
#define MEANS_SIDE 24u
groupshared uint tile_light[1024];
#else
#define MEANS_FROM 4u
#define MEANS_SIDE 16u
#endif
groupshared float w1m_tile[MEANS_SIDE * MEANS_SIDE];
groupshared uint tile_has_traced;

uint hash_u32(uint x) {
    x ^= x >> 16;
    x *= 0x7feb352du;
    x ^= x >> 15;
    x *= 0x846ca68bu;
    x ^= x >> 16;
    return x;
}

float3 decode_normal(uint p) {
    float2 o = float2(p & 0xfffu, (p >> 12) & 0xfffu) * (2.0 / 4095.0) - 1.0;
    float z = 1.0 - abs(o.x) - abs(o.y);
    float t = saturate(-z);
    o.x += (o.x >= 0.0) ? -t : t;
    o.y += (o.y >= 0.0) ? -t : t;
    return normalize(float3(o.x, o.y, z));
}

// A direction in three signed numbers of 10 bits.
uint pack_n10(float3 n) {
    int3 q = int3(round(clamp(n, -1.0, 1.0) * 511.0));
    return (uint(q.x) & 1023u) | ((uint(q.y) & 1023u) << 10) | ((uint(q.z) & 1023u) << 20);
}

int3 unpack_n10(uint p) {
    return int3(int(p << 22) >> 22, int(p << 12) >> 22, int(p << 2) >> 22);
}

// 0.9 * 511 * 511.
static const int NORMAL_DOT_MIN = 235009;

// R9G9B9E5.
uint packed(float3 colour) {
    colour = clamp(colour, 0.0, 65408.0);
    float top = max(colour.r, max(colour.g, colour.b));
    int exponent = max(-16, int(floor(log2(max(top, 1e-30))))) + 16;
    float unit = exp2(float(exponent) - 24.0);
    if (floor(top / unit + 0.5) >= 512.0) {
        exponent += 1;
        unit *= 2.0;
    }
    uint3 mantissa = uint3(floor(colour / unit + 0.5));
    return mantissa.r | (mantissa.g << 9) | (mantissa.b << 18) | (uint(exponent) << 27);
}

// Whether a ray of this picture is behind it: there is one, and it is not one the engine left out for its budget (bits 31 and 29).
bool traced(uint word) {
    return word != 0xffffffffu && (word & 0xa0000000u) != 0xa0000000u;
}

// By what the engine presses and scales light; `false`: one of the numbers is none.
bool scaled(out float s1, out float s2, out float out_mul) {
    float in_scale = in_scale_const;
    float out_scale = out_scale_const;
    if (scales_const == 0u) {
        in_scale = asfloat(scales.Load(0u));
        out_scale = asfloat(scales.Load(4u));
    }
    float exp_v = exposure[uint2(0, 0)].r;
    bool valid = isfinite(exp_v) && exp_v > 0.0
        && isfinite(in_scale) && in_scale > 0.0
        && isfinite(out_scale) && out_scale > 0.0
        && isfinite(s1_const) && s1_const >= 0.0
        && isfinite(s2_const) && s2_const > 0.0
        // (Each may be a number and their product none, which every point would then be.)
        && isfinite(in_scale * out_scale) && isfinite(s1_const * in_scale * exp_v) && isfinite(s2_const * in_scale * exp_v);
    s1 = valid ? max(s1_const * in_scale * exp_v, 0.0) : 0.0;
    s2 = valid ? max(s2_const * in_scale * exp_v, 0.0) : 0.0;
    out_mul = valid ? (in_scale * out_scale) : 1.0;
    return valid;
}

#ifdef GRAIN
float3 unpacked(uint word) {
    return float3(word & 511u, (word >> 9) & 511u, (word >> 18) & 511u) * exp2(float(word >> 27) - 24.0);
}

// In squares of points: below the first a surface counts as sharp, and up to the second 9 x 9 points hold the average.
static const float SHARP = 0.16;
static const float FIRST = 6.25;
static const float SECOND = 56.0;

// How far a surface spreads what its ray found, as the square of a distance in the picture: what is mirrored stands as far behind the surface as the ray
// went, and is spread by that part of the way to the eye.
float spread_of(uint2 at, float roughness, float2 dims) {
    float2 depths = float2(way_x.w, way_y.w);
    float3 x = way_x.xyz, y = way_y.xyz, z = way_z.xyz;
    if (way_z.w == 0.0) {
        depths = asfloat(camera.Load2(0u));
        x = asfloat(camera.Load3(8u));
        y = asfloat(camera.Load3(20u));
        z = asfloat(camera.Load3(32u));
    }
    float far = went[at].x;
    // (-1 as the ray left it and 10000 behind the engine's filter: it found nothing. That filter turns the sign of others for reasons of its own.)
    bool nothing = far == -1.0 || abs(far) >= 9999.0;
    float ray = abs(far);
    float3 to = float3((float2(at) + 0.5) / dims * float2(2.0, -2.0) + float2(-1.0, 1.0), 1.0);
    float eye = depths.x / (depths.y + 1.0 - depth_in[at]) * length(float3(dot(x, to), dot(y, to), dot(z, to)));
    float part = nothing ? 1.0 : ray / (eye + ray);
    float wide = 0.5 * dims.x / length(float3(x.x, y.x, z.x)) * roughness * roughness * part;
    return isfinite(eye) && eye > 0.0 && isfinite(wide) ? max(wide * wide - SHARP, 0.0) : 0.0;
}

// How much a point `apart` from another counts for it, the ways they face `turned` from each other.
float nearness(int2 apart, float spread, int3 turned, float roughness) {
    float bend = 511.0 * (2.0 * roughness * roughness + 0.004);
    return exp(-0.5 * (float(dot(apart, apart)) / spread + float(dot(turned, turned)) / (bend * bend)));
}
#endif

[numthreads(16, 16, 1)]
void main(uint3 gid : SV_GroupID, uint3 gtid : SV_GroupThreadID, uint3 dtid : SV_DispatchThreadID) {
    uint width, height;
    lit.GetDimensions(width, height);
    int2 dims = int2(width, height);
    int2 base = int2(gid.xy) * 16 - 8;

    float s1, s2, out_mul;
    bool valid_params = scaled(s1, s2, out_mul);
    uint group_size = (isfinite(spatial_taps) && spatial_taps >= 1.0)
        ? (1u + min(uint(round(spatial_taps)), 24u))
        : 3u;

    uint tid = gtid.y * 16u + gtid.x;
    if (tid == 0u) {
        tile_has_traced = 0u;
    }
    GroupMemoryBarrierWithGroupSync();

    // 32 x 32 points: how bright and rough they are, and which way they face. Moved by 8, so that the first one of a thread is its own.
    float3 own_rgb = 0.0;
    [unroll]
    for (uint oy = 0; oy < 32; oy += 16) {
        [unroll]
        for (uint ox = 0; ox < 32; ox += 16) {
            uint lx = (gtid.x + 8u + ox) & 31u;
            uint ly = (gtid.y + 8u + oy) & 31u;
            int2 coord = base + int2(lx, ly);
            bool inside = coord.x >= 0 && coord.y >= 0 && coord.x < dims.x && coord.y < dims.y;
            float2 yr = float2(0.0, -1.0);
            uint npack = 0u;
#ifdef GRAIN
            uint light = 0u;
#endif
            if (inside) {
                if (traced(rays[uint2(coord)])) {
                    float3 c = samples[uint2(coord)].rgb;
                    // (No number, or less than nothing, is black. Something endlessly bright is not: that was a black point in the brightest reflections.)
                    c = select(isfinite(c), max(c, 0.0), select(c > 0.0, endless.xxx, 0.0));
                    if (ox == 0u && oy == 0u) {
                        own_rgb = c;
                        tile_has_traced = 1u;
                    }
                    float4 mat = material(uint2(coord));
                    uint3 b = uint3(saturate(mat.rgb) * 255.0 + 0.5);
                    yr = float2(dot(c, LUMA), mat.a);
                    npack = pack_n10(decode_normal(b.r | (b.g << 8) | (b.b << 16)));
#ifdef GRAIN
                    light = packed(c);
#endif
                }
            }
#ifdef GRAIN
            tile_light[ly * 32u + lx] = light;
#endif
            tile_yr[ly * 32u + lx] = yr;
            tile_n[ly * 32u + lx] = npack;
        }
    }
    GroupMemoryBarrierWithGroupSync();

    // (Nothing traced here: the engine's stays.)
    if (tile_has_traced == 0u) {
        return;
    }

    // The second weight of the 24 x 24 in the middle, and the mean of the first for our own 16 x 16.
    for (uint idx = tid; idx < 576u; idx += 256u) {
        uint wy = idx / 24u;
        uint wx = idx - wy * 24u;
        uint lx = wx + 4u;
        uint ly = wy + 4u;
        float2 yr0 = tile_yr[ly * 32u + lx];
        if (yr0.y < 0.0) {
            w2_tile[wy * 24u + wx] = -1.0;
            continue;
        }
        float y0 = yr0.x;
        float r0 = yr0.y;
        int3 n0 = unpack_n10(tile_n[ly * 32u + lx]);
        float w1_0 = 1.0 / (1.0 + s1 * y0);
        float sum_wy = w1_0 * y0;
        float sum_w1 = w1_0;
        uint cnt = 1u;

        int2 gpos = base + int2(lx, ly);
        uint h0 = hash_u32(uint(gpos.x) * 1973u ^ uint(gpos.y) * 9277u ^ 17u);
        uint start = h0 % 81u;
        uint stride = 11u + 3u * ((h0 >> 8) & 15u);

        for (uint step = 0u; step < 81u && cnt < group_size; ++step) {
            uint k = (start + step * stride) % 81u;
            if (k == 40u)
                continue;
            int dy = int(k / 9u) - 4;
            int dx = int(k % 9u) - 4;
            uint nx = uint(int(lx) + dx);
            uint ny = uint(int(ly) + dy);
            float2 yrn = tile_yr[ny * 32u + nx];
            if (yrn.y < 0.0 || abs(yrn.y - r0) > max_rough_diff)
                continue;
            if (dot(unpack_n10(tile_n[ny * 32u + nx]), n0) < NORMAL_DOT_MIN)
                continue;
            float w1n = 1.0 / (1.0 + s1 * yrn.x);
            sum_wy += w1n * yrn.x;
            sum_w1 += w1n;
            cnt += 1u;
        }
        float a = sum_wy / sum_w1;
        w2_tile[wy * 24u + wx] = 1.0 / (1.0 + s2 * a);
        if (wx >= MEANS_FROM && wx < MEANS_FROM + MEANS_SIDE && wy >= MEANS_FROM && wy < MEANS_FROM + MEANS_SIDE) {
            w1m_tile[(wy - MEANS_FROM) * MEANS_SIDE + (wx - MEANS_FROM)] = sum_w1 / float(cnt);
        }
    }
    GroupMemoryBarrierWithGroupSync();

    // The mean of the second over the window, and the point's own sample by its weights.
    if (!valid_params || dtid.x >= width || dtid.y >= height)
        return;
    uint lx = gtid.x + 8u;
    uint ly = gtid.y + 8u;
    uint wx = gtid.x + 4u;
    uint wy = gtid.y + 4u;
    float2 yr0 = tile_yr[ly * 32u + lx];
    if (yr0.y < 0.0) {
        return;
    }
    float y0 = yr0.x;
    float r0 = yr0.y;
    int3 n0 = unpack_n10(tile_n[ly * 32u + lx]);
    int wr = int(min(win_radius, 4u));
    float sum_w2 = 0.0;
    float cnt_w2 = 0.0;
    uint own_mean = (wy - MEANS_FROM) * MEANS_SIDE + (wx - MEANS_FROM);
#ifdef GRAIN
    float spread = min(spread_of(dtid.xy, r0, float2(width, height)), FIRST);
    float4 average = 0.0;
#endif
    for (int dy = -wr; dy <= wr; ++dy) {
        for (int dx = -wr; dx <= wr; ++dx) {
            float w2n = w2_tile[(uint(int(wy) + dy)) * 24u + (uint(int(wx) + dx))];
            if (w2n <= 0.0)
                continue;
            uint nx = uint(int(lx) + dx);
            uint ny = uint(int(ly) + dy);
            if (abs(tile_yr[ny * 32u + nx].y - r0) > max_rough_diff)
                continue;
            if (dot(unpack_n10(tile_n[ny * 32u + nx]), n0) < NORMAL_DOT_MIN)
                continue;
            sum_w2 += w2n;
            cnt_w2 += 1.0;
#ifdef GRAIN
            if (spread > 0.0) {
                uint there = ny * 32u + nx;
                float w1n = 1.0 / (1.0 + s1 * tile_yr[there].x) / w1m_tile[uint(int(own_mean) + dy * int(MEANS_SIDE) + dx)];
                average += nearness(int2(dx, dy), spread, unpack_n10(tile_n[there]) - n0, r0) * float4(w1n * w2n * unpacked(tile_light[there]), 1.0);
            }
#endif
        }
    }
    float w1_0 = 1.0 / (1.0 + s1 * y0);
    float w1_m = w1m_tile[own_mean];
    float w2_0 = w2_tile[wy * 24u + wx];
    float w2_m = cnt_w2 > 0.0 ? (sum_w2 / cnt_w2) : w2_0;
    float factor = (w1_0 / w1_m) * (w2_0 / w2_m) * out_mul;
    float3 shown = own_rgb * factor;
#ifdef GRAIN
    if (average.a > 0.0) {
        shown = average.rgb / (average.a * w2_m) * out_mul;
    }
    average_out[dtid.xy] = packed(shown);
#endif
    lit[dtid.xy] = packed(shown);
}

#ifdef GRAIN
// The second average: of the first, at every fourth point each way. What spreads no wider than that is left alone.
[numthreads(16, 16, 1)]
void wider(uint3 gid : SV_GroupID, uint3 gtid : SV_GroupThreadID, uint3 dtid : SV_DispatchThreadID) {
    uint width, height;
    lit.GetDimensions(width, height);
    int2 dims = int2(width, height);
    int2 base = int2(gid.xy) * 16 - 8;
    [unroll]
    for (uint part = 0; part < 4; ++part) {
        uint2 l = (gtid.xy + 8u + uint2(part & 1u, part >> 1) * 16u) & 31u;
        int2 coord = base + int2(l);
        float roughness = -1.0;
        uint npack = 0u;
        uint light = 0u;
        if (all(coord >= 0) && all(coord < dims) && traced(rays[uint2(coord)])) {
            float4 mat = material(uint2(coord));
            uint3 b = uint3(saturate(mat.rgb) * 255.0 + 0.5);
            roughness = mat.a;
            npack = pack_n10(decode_normal(b.r | (b.g << 8) | (b.b << 16)));
            light = average_in[uint2(coord)];
        }
        tile_yr[l.y * 32u + l.x] = float2(0.0, roughness);
        tile_n[l.y * 32u + l.x] = npack;
        tile_light[l.y * 32u + l.x] = light;
    }
    GroupMemoryBarrierWithGroupSync();

    uint own = (gtid.y + 8u) * 32u + gtid.x + 8u;
    float r0 = tile_yr[own].y;
    float s1, s2, out_mul;
    // (Without its numbers the first wrote nothing.)
    if (dtid.x >= width || dtid.y >= height || r0 < 0.0 || !scaled(s1, s2, out_mul)) {
        return;
    }
    float spread = min(spread_of(dtid.xy, r0, float2(width, height)) - FIRST, SECOND);
    if (spread <= 0.0) {
        return;
    }
    int3 n0 = unpack_n10(tile_n[own]);
    float4 average = 0.0;
    for (int dy = -8; dy <= 8; dy += 4) {
        for (int dx = -8; dx <= 8; dx += 4) {
            uint there = uint(int(own) + dy * 32 + dx);
            int3 n = unpack_n10(tile_n[there]);
            if (tile_yr[there].y < 0.0 || abs(tile_yr[there].y - r0) > max_rough_diff || dot(n, n0) < NORMAL_DOT_MIN) {
                continue;
            }
            average += nearness(int2(dx, dy), spread, n - n0, r0) * float4(unpacked(tile_light[there]), 1.0);
        }
    }
    if (average.a > 0.0) {
        lit[dtid.xy] = packed(average.rgb / average.a);
    }
}
#endif
