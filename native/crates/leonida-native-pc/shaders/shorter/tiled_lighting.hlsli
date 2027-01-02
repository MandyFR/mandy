// The title's tiled lighting of one pixel, the classes with every kind of light: the sun, the lights of the pixel's cell of the light
// grid, fill light, sky light, rim light, glow, exposure.
//
// 1cd9bc634417a981 is this file as it is.
// a9a0b814cd938ec0 defines SCATTER_LAYER: materials with a thin layer that lets light through, a second lobe of the sun and of every
// light.
// 48e74d16cbfa45e3 and 1702071f810bed34 are the same two WITHOUT_SUN. What they bind stands at other registers.
// OTHER_CARDS: as the packs of AMD's and Intel's cards bind it, all alike. They hand in no nought, so the shifts stand a word earlier; some views
// have another register, some none, and some that have none with NVIDIA's cards have one.
//
// Written to hold few values at a time and to wait seldom. The loop over the lights is most of the program, and what a pixel keeps at
// the widest place anywhere decides how many pixels the card has in work at once.
//
// - A light is asked first whether it reaches the pixel (distance, cone, edges), then for its mask, its planes and its shadow, and
//   only then for the rest; the title works out all of it for every light of the cell.
// - Directions are made again from the pixel's place, and a light's axes are read again for its textures.
// - The angles of a rectangle are taken in its own axes, where a plane through an edge is one number.
// - What is the same for every light is multiplied in after the loop; the fill light and the pixel's depth are worked out after it;
//   single bits and bytes share one value.
// - What can be read together is read together, before what needs it.
// - The fill light's block, there twice in the title's program, is here once. The water's height, of which only "is there water" is
//   used, is not worked out. Cube maps are read by direction.
//
// The formulas and their constants are the title's. Sums are taken in another order, so last bits differ: see `render/shorter.rs`.

#include "view_heap_layout.hlsli"

#if defined(OTHER_CARDS) && !defined(QUAD_MASK)
cbuffer UserData : register(b0, space0) { uint4 ud[4]; };
#else
cbuffer UserData : register(b0, space0) { uint4 ud[5]; };
#endif
// Behind the title's own words: the quad mask, where there is one; a nought, added to the row of each constant, for some reads at a row the program
// names give stale values on NVIDIA's cards; and by how many bytes each raw view begins before the title's buffer.
static uint zero;
#ifdef OTHER_CARDS
// (Only NVIDIA's driver needs the nought.)
#define ZERO 0u
#ifdef QUAD_MASK
#define SHIFTS ud[4].x
#else
#define SHIFTS ud[3].w
#endif
#elif defined(QUAD_MASK)
#define ZERO ud[4].x
#define SHIFTS ud[4u + zero].y
#else
#define ZERO ud[3].w
#define SHIFTS ud[4u + zero].x
#endif
cbuffer Pass : register(b128, space1) { float4 pass_rows[4096]; };       // table 0 entry 178
cbuffer Frame : register(b129, space1) { float4 frame_rows[4096]; };     // table 0 entry 177
float4 pass_row(uint n) { return pass_rows[n + zero]; }
float4 frame_row(uint n) { return frame_rows[n + zero]; }

ByteAddressBuffer table_list : register(t252, space1);

#ifdef WITHOUT_SUN
// (STENCILS: as what the pack has the picture of the stencils declared.)
#if defined(OTHER_CARDS) && !defined(QUAD_MASK)
#define AT(nvidia, others) register(t##others, space2)
cbuffer Water : register(b131, space1) { float4 water_rows[4096]; };    // table 0 entry 180
#else
#define AT(nvidia, others) register(t##nvidia, space2)
#endif
cbuffer Camera : register(b130, space1) { float4 camera_rows[4096]; };  // table 1 entry 12
ByteAddressBuffer scene : register(t128, space1);             // table 0 entry 24
ByteAddressBuffer view : register(t129, space1);              // table 1 entry 4
ByteAddressBuffer sky : AT(7, 6);                             // table 0 entry 22
#if defined(OTHER_CARDS) && defined(QUAD_MASK)
ByteAddressBuffer sun : register(t5, space2);                 // table 1 entry 0
#else
ByteAddressBuffer sun : register(t131, space1);               // table 1 entry 0
#endif
ByteAddressBuffer rim : register(t130, space1);               // table 0 entry 44

ByteAddressBuffer lights : register(t0, space2);              // table 0 entry 27: 512 bytes a light
ByteAddressBuffer spot_ends : register(t1, space2);           // table 0 entry 10
ByteAddressBuffer light_colors : register(t2, space2);        // table 0 entry 30
ByteAddressBuffer shadow_slots : register(t3, space2);        // table 1 entry 3
ByteAddressBuffer materials : register(t4, space2);           // table 0 entry 7
#if !defined(OTHER_CARDS) || !defined(QUAD_MASK)
ByteAddressBuffer material_ids : register(t5, space2);        // table 0 entry 42
#endif
#if defined(OTHER_CARDS) && !defined(QUAD_MASK)
ByteAddressBuffer exposure : register(t132, space1);          // table 0 entry 21
#else
ByteAddressBuffer exposure : register(t6, space2);            // table 0 entry 21
#endif
ByteAddressBuffer sun_power : AT(8, 7);                       // table 0 entry 29
Texture2D<float4> round_light_map : AT(9, 8);                 // table 0 entry 100
Texture2D<uint4> shadow_tiles : AT(10, 9);                    // table 0 entry 121
Texture2D<uint4> shadow_texels : AT(11, 10);                  // table 0 entry 145
Texture2D<float4> fill_depths : AT(13, 12);                   // table 0 entry 110
Texture3D<uint4> light_grid : AT(12, 11);                     // table 1 entry 10
Texture2D<float4> ripples : AT(14, 13);                       // table 0 entry 155
Texture2D<float4> ripples_bend : AT(15, 14);                  // table 0 entry 84
Texture2D<float4> back_pages : AT(16, 15);                    // table 0 entry 93
Texture1D<float4> air_map : AT(32, 31);                       // table 0 entry 153
Texture2D<STENCILS> stencils : AT(17, 16);                    // table 0 entry 54
Texture2D<float4> water_far_b : AT(18, 17);                   // table 0 entry 55
Texture2D<float4> mirrors : AT(19, 18);                       // table 0 entry 57
Texture2D<uint4> wet_rows : AT(20, 19);                       // table 0 entry 61
Texture2D<float4> water_far_a : AT(21, 20);                   // table 0 entry 67
Texture2D<float4> gbuffer_albedo : AT(22, 21);                // table 0 entry 73
Texture2D<float4> gbuffer_shiny : AT(24, 23);                 // table 0 entry 94
Texture2D<float4> water_near_a : AT(25, 24);                  // table 0 entry 116
Texture2D<float4> depths_now : AT(26, 25);                    // table 0 entry 124
Texture2D<float4> gbuffer_marks : AT(27, 26);                 // table 0 entry 125
Texture2D<float4> sky_around : AT(28, 27);                    // table 0 entry 126
Texture2D<float4> fit_map : AT(29, 28);                       // table 0 entry 132
Texture2D<float4> open_directions : AT(30, 29);               // table 0 entry 134
Texture2D<float4> gbuffer_look : AT(31, 30);                  // table 0 entry 146
Texture2D<float4> water_near_b : AT(33, 32);                  // table 0 entry 156
Texture2D<float4> insides : AT(34, 33);                       // table 0 entry 160
Texture2D<float4> fill_half : AT(36, 35);                     // table 1 entry 9
#else
ByteAddressBuffer scene : register(t128, space1);             // table 0 entry 24
ByteAddressBuffer view : register(t129, space1);              // table 1 entry 4
ByteAddressBuffer sky : register(t130, space1);               // table 0 entry 22
ByteAddressBuffer sun : register(t131, space1);               // table 1 entry 0
#if defined(OTHER_CARDS) && defined(QUAD_MASK)
ByteAddressBuffer rim : register(t5, space2);                 // table 0 entry 44
#else
ByteAddressBuffer rim : register(t132, space1);               // table 0 entry 44
#endif
#if defined(OTHER_CARDS) && !defined(QUAD_MASK)
cbuffer Clouds : register(b130, space1) { float4 cloud_rows[4096]; };   // table 1 entry 11
cbuffer Camera : register(b131, space1) { float4 camera_rows[4096]; };  // table 1 entry 12
#endif

ByteAddressBuffer lights : register(t0, space2);              // table 0 entry 27: 512 bytes a light
ByteAddressBuffer spot_ends : register(t1, space2);           // table 0 entry 10
ByteAddressBuffer light_colors : register(t2, space2);        // table 0 entry 30
ByteAddressBuffer shadow_slots : register(t3, space2);        // table 1 entry 3
#if defined(OTHER_CARDS) && defined(QUAD_MASK)
ByteAddressBuffer material_ids : register(t4, space2);        // table 0 entry 42
#else
ByteAddressBuffer materials : register(t4, space2);           // table 0 entry 7
ByteAddressBuffer material_ids : register(t5, space2);        // table 0 entry 42
#endif
ByteAddressBuffer exposure : register(t6, space2);            // table 0 entry 21
ByteAddressBuffer sun_power : register(t7, space2);           // table 0 entry 29
Texture2D<float4> round_light_map : register(t8, space2);     // table 0 entry 100
Texture2D<uint4> shadow_tiles : register(t9, space2);         // table 0 entry 121
Texture2D<uint4> shadow_texels : register(t10, space2);       // table 0 entry 145
Texture2D<float4> fill_depths : register(t11, space2);        // table 0 entry 110
Texture2D<float4> sun_shadows : register(t12, space2);        // table 0 entry 95
Texture3D<uint4> light_grid : register(t13, space2);          // table 1 entry 10
Texture2DArray<float4> sky_slices : register(t14, space2);    // table 0 entry 72
Texture2D<float4> ripples : register(t15, space2);            // table 0 entry 155
Texture2D<float4> ripples_bend : register(t16, space2);       // table 0 entry 84
Texture2D<float4> back_pages : register(t17, space2);         // table 0 entry 93
Texture1D<float4> air_map : register(t18, space2);            // table 0 entry 153
Texture2D<uint4> stencils : register(t19, space2);            // table 0 entry 54
Texture2D<float4> water_far_b : register(t20, space2);        // table 0 entry 55
Texture2D<float4> mirrors : register(t21, space2);            // table 0 entry 57
Texture2D<uint4> wet_rows : register(t22, space2);            // table 0 entry 61
Texture2D<float4> water_far_a : register(t23, space2);        // table 0 entry 67
Texture2D<float4> gbuffer_albedo : register(t24, space2);     // table 0 entry 73
Texture2D<float4> gbuffer_shiny : register(t26, space2);      // table 0 entry 94
Texture2D<float4> sun_cover : register(t27, space2);          // table 0 entry 101
Texture2D<float4> water_near_a : register(t28, space2);       // table 0 entry 116
Texture2D<float4> cloud_map : register(t29, space2);          // table 0 entry 117
Texture2D<float4> depths_now : register(t30, space2);         // table 0 entry 124
Texture2D<float4> gbuffer_marks : register(t31, space2);      // table 0 entry 125
Texture2D<float4> sky_around : register(t32, space2);         // table 0 entry 126
Texture2D<float4> fit_map : register(t33, space2);            // table 0 entry 132
Texture2D<float4> open_directions : register(t34, space2);    // table 0 entry 134
Texture2D<float4> gbuffer_look : register(t35, space2);       // table 0 entry 146
Texture2D<float4> water_near_b : register(t36, space2);       // table 0 entry 156
Texture2D<float4> insides : register(t37, space2);            // table 0 entry 160
Texture2D<float4> fill_half : register(t39, space2);          // table 1 entry 9
Buffer<float4> sun_tiles : register(t40, space2);             // table 0 entry 4
#endif

SamplerState s0 : register(s0, space0);
SamplerState s1 : register(s1, space0);
SamplerState s2 : register(s2, space0);
SamplerState s3 : register(s3, space0);
SamplerState s4 : register(s4, space0);

static const float SMALLEST = 1.1754944e-38f;
static const float UNDER_ONE = 0.99999994f;

// ---- bindings

// Those bytes: of the view at t<n> of space 2, and of those of space 1.
uint begins(uint n) { return (SHIFTS >> (28u - 2u * n)) & 12u; }
uint scene_begins() { return (SHIFTS & 3u) << 2u; }
uint view_begins() { return SHIFTS & 12u; }
#ifdef WITHOUT_SUN
#if defined(OTHER_CARDS) && !defined(QUAD_MASK)
uint sky_begins() { return begins(6u); }
uint exposure_begins() { return (SHIFTS >> 6u) & 12u; }
static const uint SUN_POWER = 7u;
#else
uint sky_begins() { return begins(7u); }
uint exposure_begins() { return begins(6u); }
static const uint SUN_POWER = 8u;
#endif
#if defined(OTHER_CARDS) && defined(QUAD_MASK)
uint sun_begins() { return begins(5u); }
#else
uint sun_begins() { return (SHIFTS >> 4u) & 12u; }
#endif
uint rim_begins() { return (SHIFTS >> 2u) & 12u; }
#else
uint sky_begins() { return (SHIFTS >> 2u) & 12u; }
uint exposure_begins() { return begins(6u); }
uint sun_begins() { return (SHIFTS >> 4u) & 12u; }
#if defined(OTHER_CARDS) && defined(QUAD_MASK)
uint rim_begins() { return begins(5u); }
#else
uint rim_begins() { return (SHIFTS >> 6u) & 12u; }
#endif
static const uint SUN_POWER = 7u;
#endif

uint table_word(uint table, uint entry)
{
    const uint base = table == 0u ? ud[2u + zero].x : ud[2u + zero].y;
    return table_list.Load(((base >> 5u) << 2u) + (entry << 2u));
}

// A constant buffer of a table: a word with the top bit set is a place in the view of the whole heap.
float4 constants(uint word, uint row)
{
    const bool in_heap = (int)word < 0;
    ByteAddressBuffer b = ResourceDescriptorHeap[min(select(in_heap, HEAP_VIEW_SLOT, word & 0x0fffffffu), NULL_SLOT)];
    return asfloat(b.Load4(select(in_heap, word << 4u, 0u) + (row << 4u)));
}

// Rows of the camera, the clouds and the water, by the word of their table where they have no register.
#if defined(WITHOUT_SUN) || (defined(OTHER_CARDS) && !defined(QUAD_MASK))
float4 camera_row(uint word, uint row) { return camera_rows[row + zero]; }
#else
float4 camera_row(uint word, uint row) { return constants(word, row); }
#endif
#if defined(OTHER_CARDS) && !defined(QUAD_MASK) && !defined(WITHOUT_SUN)
float4 cloud_row(uint word, uint row) { return cloud_rows[row]; }
#else
float4 cloud_row(uint word, uint row) { return constants(word, row); }
#endif
#if defined(OTHER_CARDS) && !defined(QUAD_MASK) && defined(WITHOUT_SUN)
float4 water_row(uint word, uint row) { return water_rows[row]; }
#else
float4 water_row(uint word, uint row) { return constants(word, row); }
#endif

// Where the camera stands.
float3 camera() { return camera_row(table_word(1u, 12u), 12u).xyz; }

// A raw buffer of a table that has no register: its view, and by how many bytes that begins before the title's buffer.
ByteAddressBuffer table_view(uint table, uint entry)
{
    const uint word = table_word(table, entry);
    return ResourceDescriptorHeap[min(select((int)word < 0, HEAP_VIEW_SLOT, word & 0x0fffffffu), NULL_SLOT)];
}
uint table_view_begins(uint table, uint entry)
{
    const uint word = table_word(table, entry);
    return select((int)word < 0, word << 4u, (word >> 26u) & 12u);
}

// The kinds of materials, and the list that names each material's.
#if defined(OTHER_CARDS) && defined(QUAD_MASK) && !defined(WITHOUT_SUN)
ByteAddressBuffer kinds() { return table_view(0u, 7u); }
uint kinds_begin() { return table_view_begins(0u, 7u); }
uint material_ids_word(uint at) { return material_ids.Load(at + begins(4u)); }
#elif defined(OTHER_CARDS) && defined(QUAD_MASK)
ByteAddressBuffer kinds() { return materials; }
uint kinds_begin() { return begins(4u); }
uint material_ids_word(uint at) { return table_view(0u, 42u).Load(at + table_view_begins(0u, 42u)); }
#else
ByteAddressBuffer kinds() { return materials; }
uint kinds_begin() { return begins(4u); }
uint material_ids_word(uint at) { return material_ids.Load(at + begins(5u)); }
#endif

// A light's own texture: the view heap's slot in the light's record.
uint light_slot(uint i) { return min(i & 0x00ffffffu, TITLE_LIMIT); }

// ---- arithmetic

float dot3(float3 a, float3 b) { return mad(a.z, b.z, mad(a.x, b.x, a.y * b.y)); }
float luma(float3 c) { return mad(0.0721f, c.z, mad(0.2125f, c.x, 0.7154f * c.y)); }
float over(float a, float b) { return select(a == 0.0f, 0.0f, a * rcp(b)); }
float3 kept_zero(float3 a, float b) { return select(a == 0.0f, 0.0f, a * b); }
float3 unit(float3 a) { return a * rsqrt(max(dot3(a, a), SMALLEST)); }
float fraction(float x) { return min(frac(x), UNDER_ONE); }
float squared(float x) { return x * x; }
float fifth(float x) { return squared(squared(x)) * x; }
float smooth(float x) { return (x * x) * mad(-2.0f, x, 3.0f); }
uint byte_of(float x) { return (uint)(255.0f * x); }
float byte_share(uint x) { return 0.003921569f * (float)x; }
float low(uint v) { return f16tof32(v); }
float high(uint v) { return f16tof32(v >> 16u); }
float3 axis(uint xy, uint z) { return unit(float3(low(xy), high(xy), low(z))); }

// ---- the pixel

struct Pixel
{
    float3 at;       // its place as seen from the camera
    float3 n;
    float3 f0;
    float f90;
    float rough;
    float inside;
    uint marks;      // see MARK_*
    uint px;         // its place in the picture, x and y in 16 bits each
#ifdef SCATTER_LAYER
    float layer;
#endif
};

// marks: the byte of the pixel's mask against lights of other rooms, then single bits, then the material.
static const uint MARK_NO_MASK = 1u << 8u;
static const uint MARK_STENCIL = 9u;                     // three bits
static const uint MARK_GREY = 1u << 12u;
static const uint MARK_MATERIAL = 16u;

uint stencil_of(uint marks) { return (marks >> MARK_STENCIL) & 7u; }
float greyness(uint marks) { return (marks & MARK_GREY) != 0u ? pass_row(30).w : 0.0f; }
uint2 place_of(uint px) { return uint2(px & 65535u, px >> 16u); }
float3 to_pixel(Pixel p) { return p.at * rsqrt(dot3(p.at, p.at)); }
float facing(float3 n, float3 v) { return max(0.0001f, abs(dot3(v, n))); }

float3 mirrored(Pixel p)
{
    const float3 v = to_pixel(p);
    return mad(-2.0f * dot3(v, p.n), p.n, v);
}

// ---- the lobes

float3 fresnel(float3 f0, float f90, float k) { return mad(k, f90 - f0, f0); }

// The part of a rough highlight that a single bounce loses.
float lost(float a, float nl)
{
    return mad(((-1.4594f * a) * mad(mad(mad(a, 0.73343f, -2.61748f), a, 2.77203f), a, -0.20276f)) * nl,
               mad(mad(mad(mad(nl, 4.51786f, -13.70343f), nl, 15.88844f), nl, -9.11368f), nl, 3.09507f), 1.0f);
}

// A highlight without its colour. `size` is the light's angle as seen from the pixel.
float highlight(float a, float nh, float nl, float nv, float cos_h, float size)
{
    const float aa = a * a;
    const float one = mad(-a, a, 1.0f);
    const float g = mad(sqrt(mad(nl * nl, one, aa)), nv, nl * sqrt(mad(nv * nv, one, aa)));
    const float nha = a * nh;
    const float d = a * rcp(mad(nha, nha, mad(-nh, nh, 1.0f)));
    const float e = (0.001f + cos_h) * aa;
    return (((d * d) * (0.31830987f * nl)) * (rcp(g) * 0.5f)) * over(e, mad(0.25f * size, mad(3.0f, a, size), e));
}

// Rough diffuse light; `round_part` is what the layer's own lobe needs of it.
float matte(float a, float nv, float nl, float lh, float bend, out float round_part)
{
    const float v5 = fifth(1.0f - nv);
    const float l5 = fifth(1.0f - nl);
    round_part = mad(l5, bend, 1.0f) * mad(bend, v5, 1.0f);
    const float hh = (lh * lh) * (a + a);
    return mad(mad((hh - 1.0f) * v5, l5, l5 + v5), hh, round_part);
}

#ifdef SCATTER_LAYER
float layer_open(float layer) { return mad(-0.6f, saturate(layer + layer), 1.0f); }

float layer_lobe(float layer)
{
    const float thin = 0.2f * layer;
    const float e = exp2(rcp(max(0.0001f, thin)) * mad(squared(saturate(layer + layer)), 0.09137069f, -0.09617967f));
    // (In this order: whether the smallest of them are nought is asked for by `matte_of`.)
    precise const float lobe = 0.0f < thin ? (0.25f * e) * mad(e, e, 3.0f) : 0.0f;
    return lobe;
}

// What the layer sends on; `cos_v` is between the light and the view ray.
float layer_light(float layer, float lobe, float round_part, float cos_v)
{
    const float t = saturate((layer - 0.5f) * 2.0f);
    const float g = 0.9f * t;
    const float forward = mad(mad(-g, g, 1.0f), rcp(exp2(1.5f * log2(mad(1.8f * t, cos_v, mad(g, g, 1.0f))))), 2.0f);
    return (((0.31830987f * lobe) * mad(-0.8283803f, t, 1.0f)) * round_part) * forward;
}
#endif

// Light from a sphere on the surface: by the angle to it and by how much of the sky it covers.
float2 round_light_at(float nl, float share)
{
    const float r = sqrt(abs(nl));
    return round_light_map.SampleLevel(s0, float2(mad(0.0f > nl ? -r : r, 0.5f, 0.5f), share), 0.0f).xy;
}

float2 round_light_of(float nl, float share)
{
    return round_light_at(nl, sqrt(saturate(mad(rsqrt(share), 0.01010101f, -0.01010101f))));
}

// ---- one light

struct Lit
{
    float3 l;        // the way to the light, of any length
    float3 s;        // the way to the point its highlight comes from
    float near;      // one over the distance of that point
    float power;     // light that arrives, for the highlight
    float full;      // light that arrives, for the surface
    float around;    // the part of it the surface gets by its angle
    float3 picture;  // the light's own texture
    float3 stain;    // its second texture, for the highlight
    float3 stain_wide;
#ifdef SCATTER_LAYER
    float around_back;
    float cos_v;
#endif
    bool arrives;
};

// The words of a light that are read together at the start: at 16 (its colour, front and kind), 32 (its upper side
// and size) and its brightness.
struct Words
{
    uint4 set;
    uint4 turned;
    float bright;
};

// A light's cube map in the light's own axes. A direction that is not a number reads the face the title takes then.
float3 cube(TextureCube<float4> t, SamplerState s, float3 at, float mip)
{
    if (isnan(at.x)) at.x = 1.0f;
    return t.SampleLevel(s, at, mip).xyz;
}

// A light's own texture as the pixel gets it: in its colours, or its tint in the texture's strength; it fades with
// the distance.
float3 light_picture(uint at, float3 t, float d2)
{
    const uint tint = lights.Load2(at + 64u).x;
    if ((tint & 0x00ffffffu) != 0u)
        t = saturate(mad(0.003921569f, float3(tint & 255u, (tint >> 8u) & 255u, (tint >> 16u) & 255u), 1.0f - t.y)) * t.x;
    return mad(saturate(mad(low(lights.Load(at + 52u)), d2, asfloat(lights.Load(at + 100u)))), 1.0f - t, t);
}

// From a sphere's centre `l` as far towards the ray `r` as the sphere reaches.
float3 nearest_on_sphere(float3 l, float3 r, float size)
{
    const float3 d = mad(dot3(l, r), r, -l);
    return mad(saturate(size == 0.0f ? 0.0f : rsqrt(dot3(d, d)) * size), d, l);
}

float light_rough(Pixel p, uint stain) { return mad(byte_share(stain >> 24u), 1.0f - p.rough, p.rough); }
float mip_scale(uint first) { return (float)((first >> 18u) & 15u); }
float rough_mip(float rough) { return saturate(1.0869565f * (-0.08f + rough)); }

// A light's axes and its place, for its textures. They are read again (with another width, so that the compiler
// does not hold the first reading instead).
float3x3 light_axes(uint at)
{
    const uint3 front = lights.Load3(at + 20u);
    const uint2 upward = lights.Load2(at + 32u);
    const float3 f = axis(front.x, front.y), u = axis(upward.x, upward.y);
    return float3x3(cross(f, u), u, f);
}

float3 light_way(Pixel p, uint at) { return asfloat(lights.Load4(at).xyz) - p.at; }

void point_light(Pixel p, uint at, Words words, float3 l, inout Lit o)
{
    const float size = low(words.turned.w);
    const float d2 = dot3(l, l);
    const float share = over(size * size, d2);
    const float full = (words.bright * share) * o.power;
    o.l = l;
    o.arrives = 0.0f < full;
    [branch] if (o.arrives)
    {
        const float by = rsqrt(max(d2, SMALLEST));
        const float2 around = round_light_of(dot3(p.n, l) * by, share);
        o.full = full;
        o.around = around.x;
#ifdef SCATTER_LAYER
        o.around_back = around.y;
        const float3 back = -to_pixel(p);
        o.cos_v = dot3(back, unit(nearest_on_sphere(l, back, size)));
#endif
        o.s = nearest_on_sphere(l, mirrored(p), size);
        o.near = rsqrt(dot3(o.s, o.s));
        o.s = kept_zero(o.s, o.near);

        const uint picture = lights.Load(at + 48u) & 0x00ffffffu, stain = lights.Load(at + 76u);
        [branch] if ((picture | (stain & 0x00ffffffu)) != 0u)
        {
            const float rough = light_rough(p, stain);
            float3 deep = mad(l * by - o.s, rough, o.s);
            const float along = dot3(deep, l);
            deep = mad(along - sqrt(mad(along, along, size * size - d2)), deep, -l);
            float3 seen;
            {
                const float3x3 to = light_axes(at);
                seen = float3(dot3(to[0], l), -dot3(to[1], l), dot3(to[2], l));
                deep = float3(-dot3(to[0], deep), dot3(to[1], deep), -dot3(to[2], deep));
            }
            if ((stain & 0x00ffffffu) != 0u)
            {
                TextureCube<float4> t = ResourceDescriptorHeap[light_slot(stain)];
                o.stain = cube(t, s2, deep, mip_scale(words.set.x) * rough_mip(rough));
                o.stain_wide = cube(t, s2, seen, 40.0f * size);
            }
            if (picture != 0u)
            {
                TextureCube<float4> t = ResourceDescriptorHeap[light_slot(picture)];
                o.picture = light_picture(at, cube(t, s0, seen, 0.0f), d2);
            }
        }
    }
}

void spot_light(Pixel p, uint at, Words words, float3 l, inout Lit o)
{
    const float size = low(words.turned.w);
    const float set_back = byte_share(lights.Load(at + 64u) >> 24u);
    const float3 f = axis(words.set.y, words.set.z);
    const float along = dot3(f, l), d2 = dot3(l, l);
    // The light's tip lies `set_back` in front of its place.
    o.l = mad(f, set_back, l);
    const float share = over(size * size, size * size + dot3(o.l, o.l));
    const float full = (words.bright * share) * o.power;
    o.arrives = 0.0f < full;
    [branch] if (o.arrives)
    {
        const float by = rsqrt(max(d2, SMALLEST));
        const float2 around = round_light_of(dot3(p.n, l) * by, share);
        o.full = full;
        o.around = around.x;
#ifdef SCATTER_LAYER
        {
            o.around_back = around.y;
            const float3 v = to_pixel(p);
            float3 t = mad(f, -(0.001f + saturate(mad(dot3(f, v), 1.1f, 0.2f))), v);
            t = mad(t, over(-along - set_back, dot3(f, t)), -o.l);
            t = mad(t, saturate(size == 0.0f ? 0.0f : size * rsqrt(dot3(t, t))), o.l);
            const float t2 = dot3(t, t);
            o.cos_v = -(0.0001f < t2 ? dot3(v, t) * rsqrt(max(t2, SMALLEST)) : dot3(v, l) * by);
        }
#endif
        // Where the mirrored ray meets the light's face.
        float3 hit = mirrored(p);
        hit = mad(f, -(0.001f + saturate(dot3(f, hit))), hit);
        hit = mad(hit, over(dot3(f, o.l), dot3(f, hit)), -o.l);

        const uint picture = lights.Load(at + 48u) & 0x00ffffffu, stain = lights.Load(at + 76u);
        [branch] if ((picture | (stain & 0x00ffffffu)) != 0u)
        {
            float2 on_hit, on_tip, on_place;
            {
                const uint2 upward = lights.Load2(at + 32u);
                const float3 u = axis(upward.x, upward.y);
                const float3 r = cross(f, u);
                on_hit = float2(dot3(r, hit), dot3(u, hit));
                on_tip = float2(dot3(r, o.l), dot3(u, o.l));
                on_place = float2(dot3(r, l), dot3(u, l));
            }
            if ((stain & 0x00ffffffu) != 0u)
            {
                const uint2 map = lights.Load2(at + 116u);
                Texture2D<float4> t = ResourceDescriptorHeap[light_slot(stain)];
                const float2 scale = float2(low(map.x), -high(map.x)), place = float2(low(map.y), high(map.y));
                const uint by_size = scene.Load(2044u + scene_begins());
                const float mip = rough_mip(light_rough(p, stain)), sharp = sqrt(mip);
                o.stain = t.SampleLevel(s1, mad(on_hit, scale, place),
                                        mip_scale(words.set.x) * mad(saturate(mad(size, high(by_size), low(by_size))), mip - sharp, sharp)).xyz;
                const float deep = -along - set_back;
                o.stain_wide = t.SampleLevel(s1, mad(scale * -on_tip, rcp(1.0f + deep), place),
                                             mip_scale(words.set.x) * saturate(deep * low(lights.Load(at + 80u)))).xyz;
            }
            if (picture != 0u)
            {
                Texture2D<float4> t = ResourceDescriptorHeap[light_slot(picture)];
                const uint wide = lights.Load(at + 40u), map = lights.Load(at + 112u);
                const float2 across = (low(wide) * on_place) * by;
                const float straight = rcp(high(wide) * (along * by));
                o.picture = t.SampleLevel(s3, mad(float2(0.5f * low(map), -0.5f * high(map)), select(across == 0.0f, 0.0f, across * straight), 0.5f), 0.0f).xyz;
                o.picture = light_picture(at, o.picture, d2);
            }
        }
        o.s = mad(saturate(size == 0.0f ? 0.0f : size * rsqrt(dot3(hit, hit))), hit, o.l);
        o.near = rsqrt(1e-06f + dot3(o.s, o.s));
        o.s = kept_zero(o.s, o.near);
    }
}

// From the pixel to the nearest point of a tube whose end is at `c`.
float3 to_tube(float3 c, float3 tube) { return mad(saturate(over(-dot3(tube, c), dot3(tube, tube))), tube, c); }

// From the pixel to the point of the tube that lies nearest to the ray `r`.
float3 on_tube(float3 c, float3 tube, float length, float3 r)
{
    const float turn = dot3(tube, r);
    return mad(tube, saturate(over(mad(turn, dot3(c, r), -dot3(tube, c)), mad(-turn, turn, length * length))), c);
}

void tube_light(Pixel p, uint at, Words words, float3 l, inout Lit o)
{
    const float size = low(words.turned.w), length = high(words.turned.w);
    const uint stain = lights.Load(at + 76u);
    float3 c;                                            // on the tube, where its highlight comes from
    {
        const float3 f = axis(words.set.y, words.set.z);
        const float3 tube = length * f, end = l - f * (length * 0.5f);
        o.l = to_tube(end, tube);
        const float d2 = dot3(o.l, o.l);
        const float share = over(size * size, d2);
        const float full = (words.bright * share) * o.power;
        o.arrives = 0.0f < full;
        [branch] if (!o.arrives) return;
        const float by = rsqrt(d2);
        const float2 around = round_light_of(dot3(p.n, o.l) * by, share);
        o.full = full;
        o.around = around.x;
#ifdef SCATTER_LAYER
        o.around_back = around.y;
        const float3 back = -to_pixel(p);
        o.cos_v = dot3(back, unit(nearest_on_sphere(on_tube(end, tube, length, back), back, size)));
#endif
        float3 ray = mirrored(p);
        ray = mad(mad(o.l, by, -ray), squared(max(0.001f, squared(light_rough(p, stain)))), ray);
        c = on_tube(end, tube, length, ray);
        const float3 off = mad(dot3(c, ray), ray, -c);
        o.s = mad(saturate(size == 0.0f ? 0.0f : rsqrt(0.0001f + dot3(off, off)) * size), off, c);
    }
    o.near = rsqrt(0.0001f + dot3(o.s, o.s));

    const uint picture = lights.Load(at + 48u);
    [branch] if (((picture | stain) & 0x00ffffffu) != 0u)
    {
        const float rough = light_rough(p, stain);
        float3 deep = kept_zero(mad(c - o.s, rough, o.s), o.near);
        const float along = dot3(deep, c);
        float3 seen;
        {
            const float3 way = light_way(p, at);
            deep = mad(along - sqrt(mad(along, along, size * size - dot3(c, c))), deep, -way);
            seen = mad(byte_share(picture >> 24u), way - o.l, o.l);
        }
        {
            const float3x3 to = light_axes(at);
            seen = float3(dot3(to[0], seen), -dot3(to[1], seen), dot3(to[2], seen));
            deep = float3(-dot3(to[0], deep), dot3(to[1], deep), -dot3(to[2], deep));
        }
        if ((stain & 0x00ffffffu) != 0u)
        {
            TextureCube<float4> t = ResourceDescriptorHeap[light_slot(stain)];
            o.stain = cube(t, s2, deep, mip_scale(words.set.x) * rough_mip(rough));
            o.stain_wide = cube(t, s2, seen, 40.0f * size);
        }
        if ((picture & 0x00ffffffu) != 0u)
        {
            TextureCube<float4> t = ResourceDescriptorHeap[light_slot(picture)];
            o.picture = light_picture(at, cube(t, s0, seen, 0.0f), dot3(o.l, o.l));
        }
    }
    o.s = kept_zero(o.s, o.near);
}

// Half a turn less the angle whose cosine is `c`.
float turn(float c)
{
    const float x = abs(c);
    const float y = mad(mad(mad(mad(mad(-0.0043601324f, x, 0.019467467f), x, -0.045130268f), x, 0.08797309f), x, -0.21453293f), x, 1.5707964f);
    const float z = sqrt(1.0f - x);
    return -0.0f > c ? y * z : mad(-y, z, 3.1415927f);
}

// The rectangle's size as the pixel sees it (x), and the cosines of its corners in front (y) and behind (z).
// The title walks around it in the world: four corners, four planes through the pixel and an edge, the angles
// between them. In the rectangle's own axes a plane through an edge is one number.
float3 rectangle_angle(float3 l, float3 u, float3 r, float half_u, float half_r, float3 n)
{
    float4 side;
    float3 in_axes;
    float z;
    {
        // (Its front and upward sides need not be square to each other, and then the third is shorter than one.)
        const float by = rsqrt(max(dot3(r, r), SMALLEST));
        r = r * by;
        half_r = half_r * rcp(by);
        const float3 w = cross(r, u);
        z = dot3(w, l);
        const float x = dot3(r, l), y = dot3(u, l);
        side = float4(x - half_r, y + half_u, x + half_r, y - half_u);
        in_axes = float3(dot3(n, r), dot3(n, u), dot3(n, w) * z);
    }
    const float4 a = side.xxzz, b = side.wyyw;
    const float4 c = mad(a, in_axes.x, mad(b, in_axes.y, in_axes.z)) * rsqrt(max(mad(a, a, mad(b, b, z * z)), SMALLEST));
    const float4 e = side * rsqrt(max(mad(side, side, z * z), SMALLEST));
    float angle = -6.2831855f + turn(-(e.x * e.y));
    angle += turn(e.y * e.z);
    angle += turn(-(e.z * e.w));
    angle += turn(e.w * e.x);
    const float4 front = saturate(c), back = saturate(-c);
    return float3(angle, front.x + front.y + front.z + front.w, back.x + back.y + back.z + back.w);
}

float clamped(float x, float by) { return max(min(x, 0.0f - by), min(max(x, 0.0f - by), by)); }

void rectangle_light(Pixel p, uint at, Words words, float3 l, inout Lit o)
{
    const float3 u = axis(words.turned.x, words.turned.y);
    const float3 r = cross(axis(words.set.y, words.set.z), u);
    const float half_u = low(words.turned.w), half_r = high(words.turned.w);
    const float3 angle = rectangle_angle(l, u, r, half_u, half_r, p.n);
    const float full = (words.bright * o.power) * max(0.0f, angle.x);
    o.l = l;
    o.arrives = 0.0f < full;
    [branch] if (o.arrives)
    {
        const uint3 front = lights.Load3(at + 20u);     // again, not held through the angle
        const float3 f = axis(front.x, front.y);
        const float along = dot3(f, l);
        o.full = 1.0f;
        o.around = (0.039788734f * full) * mad(4.0f, saturate(dot3(p.n, unit(l))), angle.y);
#ifdef SCATTER_LAYER
        {
            o.around_back = (0.07957747f * full) * angle.z;
            const float3 v = to_pixel(p);
            float3 hit = mad(f, -(0.001f + saturate(mad(dot3(f, v), 1.1f, 0.2f))), v);
            hit = mad(hit, over(along, dot3(f, hit)), -l);
            o.cos_v = -dot3(v, unit(mad(r, clamped(dot3(r, hit), half_r), mad(u, clamped(dot3(u, hit), half_u), l))));
        }
#endif
        // Where the mirrored ray meets it.
        float2 met;
        {
            float3 hit = mirrored(p);
            hit = mad(f, -(0.001f + saturate(dot3(f, hit))), hit);
            hit = mad(hit, over(along, dot3(f, hit)), -l);
            met = float2(dot3(r, hit), dot3(u, hit));
        }
        const float2 seen = -float2(dot3(r, l), dot3(u, l));
        o.s = mad(r, clamped(met.x, half_r), mad(u, clamped(met.y, half_u), l));
        o.near = rsqrt(1e-06f + dot3(o.s, o.s));
        o.s = kept_zero(o.s, o.near);
        o.power = o.power * saturate(-dot3(f, o.s));

        const uint picture = lights.Load(at + 48u) & 0x00ffffffu, stain = lights.Load(at + 76u);
        [branch] if ((picture | (stain & 0x00ffffffu)) != 0u)
        {
            const uint3 map = lights.Load3(at + 112u);
            const uint wide = lights.Load(at + 80u);
            const float by = rcp(1.0f - along);
            if ((stain & 0x00ffffffu) != 0u)
            {
                Texture2D<float4> t = ResourceDescriptorHeap[light_slot(stain)];
                const float2 scale = float2(low(map.y), -high(map.y)), place = float2(low(map.z), high(map.z));
                o.stain = t.SampleLevel(s1, mad(met, scale, place), mip_scale(words.set.x) * rough_mip(light_rough(p, stain))).xyz;
                o.stain_wide = t.SampleLevel(s1, mad(scale * seen, by, place), mip_scale(words.set.x) * saturate((-0.5f * along) * (high(wide) + low(wide)))).xyz;
            }
            if (picture != 0u)
            {
                Texture2D<float4> t = ResourceDescriptorHeap[light_slot(picture)];
                o.picture = t.SampleLevel(s0, mad(float2(low(map.x), -high(map.x)) * (float2(high(wide), low(wide)) * seen), by * 0.5f, 0.5f), 0.0f).xyz;
                o.picture = light_picture(at, o.picture, dot3(l, l));
            }
        }
    }
}

// ---- whether a light reaches the pixel

// By distance, a spot's cone and the edges of a rectangle. `range`, `fall` and `cone` are the light's words at 12, 56 and 92.
float light_reach(uint at, uint index, float3 l, uint range, uint4 set, uint4 turned, uint2 fall, uint cone)
{
    const uint kind = set.z >> 30u;
    float d2 = dot3(l, l);
    [branch] if (kind == 2u)
    {
        const float3 f = axis(set.y, set.z);
        const float length = high(turned.w);
        const float3 to = to_tube(l - f * (length * 0.5f), length * f);
        d2 = dot3(to, to);
    }
    const float near = saturate(mad(-(low(range) * d2), low(range) * d2, 1.0f));
    float power = (near * near) * saturate(mad(low(fall.y), d2, asfloat(fall.x)));
    [branch] if (0.0f < power && (kind & 1u) != 0u)
    {
        const float3 f = axis(set.y, set.z);
        const float along = dot3(f, l);
        [branch] if (kind == 1u)
        {
            const uint narrow = lights.Load(at + 68u);
            const float end = asfloat(spot_ends.Load((index << 3u) + begins(1u)));
            const float c = saturate(mad(saturate(-(along * rsqrt(max(d2, SMALLEST)))), low(set.w), high(set.w)));
            const float cc = c * c;
            power = -along <= end ? (power * c) * mad(cc * cc, mad(-c, c, mad(-c, c, 3.0f)), mad(c, -c, c)) : 0.0f;
            const float3 aside = mad(f, along, -l);
            const float t = saturate(max(0.0f, -along - high(cone)) * low(cone));
            const float x = saturate(mad(low(narrow) - high(narrow), smooth(t), high(narrow)) * sqrt(dot3(aside, aside)));
            power = power * (1.0f - smooth(x));
        }
        else [branch] if (along < 0.0f)
        {
            const float3 u = axis(turned.x, turned.y);
            const float3 r = cross(f, u);
            const float up = -dot3(u, l), right = -dot3(r, l);
            const float half_u = low(turned.w), half_r = high(turned.w);
            float3 e = mad(-(0.0f <= up ? half_u : 0.0f - half_u), u, mad(-right, r, -l));
            float c = dot3(u, e) * rsqrt(max(dot3(e, e), SMALLEST));
            power = power * smooth(saturate(mad(0.0f <= up ? -c : c, low(set.w), high(set.w))));
            e = mad(-(0.0f <= right ? half_r : 0.0f - half_r), r, mad(-up, u, -l));
            c = dot3(r, e) * rsqrt(max(dot3(e, e), SMALLEST));
            power = power * smooth(saturate(mad(0.0f <= right ? -c : c, low(turned.z), high(turned.z))));
        }
        else power = 0.0f;
    }
    return power;
}

// Marks for rooms, and the planes that cut a light off.
float light_mask(Pixel p, uint at, uint set, uint planes, float3 l)
{
    const bool one = (stencil_of(p.marks) & 3u) == 1u;
    const bool any = (set & 0x20000u) == 0u;
    [branch] if (!(any || one) || ((set & 0x4000000u) != 0u && (!any || one))) return 0.0f;
    const float mask = byte_share(p.marks & 255u);
    float w = (p.marks & MARK_NO_MASK) != 0u ? 1.0f : (set & 0x800000u) != 0u ? 1.0f - mask : (set & 0x400000u) != 0u ? mask : 1.0f;
    if ((set & 0x100000u) != 0u) w = w * p.inside;
    if ((set & 0x200000u) != 0u) w = w * (1.0f - p.inside);
    [branch] if ((set & 0x1000000u) != 0u)
    {
        // Two at a time, so that one wait serves both.
        planes = min(planes, 128u);
        float open = 1.0f;
        [loop] for (uint i = 0u; i < planes && open != 0.0f; i += 2u)
        {
            const float4 a = asfloat(lights.Load4(at + 160u + (i << 5u))), b = asfloat(lights.Load4(at + 192u + (i << 5u)));
            open = squared(saturate(a.w - dot3(l, a.xyz))) * open;
            if (i + 1u < planes) open = squared(saturate(b.w - dot3(l, b.xyz))) * open;
        }
        w = ((set & 0x8000000u) != 0u ? 1.0f - open : open) * w;
    }
    return w;
}

// The light's shadow at the pixel, worked out before for the whole screen: a tile's value, or its texels.
float light_shadow(uint index, uint2 px)
{
    [branch] if (index == 511u) return 1.0f;
    const int2 to = (int2)(shadow_slots.Load2((index << 3u) + begins(3u)) + px);
    const uint tile = shadow_tiles.Load(int3(to / 8, 0)).x;
    const uint two = asuint(pass_row(8).z) & 1u;             // two pixels a texel, four bits each
    [branch] if (tile <= 255u) return (float)tile * rcp(two != 0u ? 15.0f : 255.0f);
    const uint across = asuint(pass_row(5).x);
    const uint row = (tile - 256u) / across;
    const uint column = (tile - 256u) - row * across;
    const uint2 texel = uint2(((px.x >> two) & (7u >> two)) + (8u >> two) * column, (row << 3u) | (px.y & 7u));
    const uint v = shadow_texels.Load(int3(texel, 0)).x;
    return two == 0u ? byte_share(v) : 0.06666667f * (float)((px.x & 1u) != 0u ? (v >> 4u) & 15u : v & 15u);
}

// ---- one light's share of the pixel

struct Sums
{
    float3 shine;
    float3 matte;
    float2 through;  // light that goes through: all of it, and the part the surface's mirror takes at the grazing end
};

float4 water_picture(Texture2D<float4> near, Texture2D<float4> far, float2 at_near, float2 at_far, float k)
{
    const float4 c = near.SampleLevel(s0, at_near, 0.0f);
    return mad(k, far.SampleLevel(s0, at_far, 0.0f) - c, c);
}

// What the water at the pixel leaves of the light, a colour.
float3 water_takes(Pixel p, uint at)
{
    const uint how = asuint(frame_row(115).w);
    float3 a = frame_row(115).xyz, b = frame_row(116).xyz;
    [branch] if ((how & 8u) != 0u)
    {
        // Two pictures around the camera, one near and one far.
        float2 at_near, at_far;
        float k;
        {
            const uint word = table_word(0u, 180u);
            const float2 from_camera = p.at.xy - camera().xy;
            const float4 far = water_row(word, 0u);
            at_far = from_camera - far.xy;
            at_far = float2(over(at_far.x, far.z), mad(-at_far.y, rcp(far.w), 1.0f));
            const float4 near = water_row(word, 1u);
            at_near = from_camera - near.xy;
            at_near = float2(over(at_near.x, near.z), mad(-at_near.y, rcp(near.w), 1.0f));
            const float2 half_size = near.zw * 0.5f;
            const float2 off = abs((from_camera - half_size) - near.xy);
            k = smooth(saturate(5.0000005f * (-0.8f + max(saturate(over(off.x, half_size.x)), saturate(over(off.y, half_size.y))))));
        }
        const float4 one = water_picture(water_near_a, water_far_a, at_near, at_far, k);
        a = one.xyz * one.w;
        const float4 two = water_picture(water_near_b, water_far_b, at_near, at_far, k);
        b = two.xyz * two.w;
    }
    if ((how & 40u) == 40u)
    {
        a = frame_row(115).xyz * a;
        b = frame_row(116).xyz * b;
    }
    if ((how & 16u) != 0u)
    {
        a = mad(frame_row(112).w, frame_row(112).xyz - a, a);
        b = mad(frame_row(112).w, frame_row(113).xyz - b, b);
    }
    const float3 l = light_way(p, at);
    const float d2 = dot3(l, l);
    const float up = max(-(l.z * rsqrt(max(d2, SMALLEST))), 0.0f);
    return ((up * up) * up) * exp2((-1.442695f * max(b, a)) * sqrt(d2));
}

// The surface's answer to matte light, without the light's own colour and angle.
float matte_of(Pixel p, float a, float nv, float nl, float lh
#ifdef SCATTER_LAYER
               , float lobe, float cos_v, out float layer
#endif
               )
{
    float round_part;
#ifdef SCATTER_LAYER
    float m = mad(-0.10750864f, a, 0.31830987f) * matte(a, nv, nl, lh, lobe == 0.0f ? mad(a, 0.5f, -1.0f) : -0.5f, round_part);
    layer = 0.0f;
    if (0.0f < lobe)
    {
        m = m * layer_open(p.layer);
        layer = layer_light(p.layer, lobe, round_part, cos_v);
    }
    return m;
#else
    return mad(-0.10750864f, a, 0.31830987f) * matte(a, nv, nl, lh, mad(a, 0.5f, -1.0f), round_part);
#endif
}

void add_light(Pixel p, uint index, inout Sums sums)
{
    const uint at = (index << 9u) + begins(0u);
    Lit o;
    uint first;
    {
        Words words;
        uint shadow;
        float w;
        float3 l;
        {
            const uint4 place = lights.Load4(at);
            words.set = lights.Load4(at + 16u);
            words.turned = lights.Load4(at + 32u);
            const uint2 fall = lights.Load2(at + 56u);
            const uint4 more = lights.Load4(at + 84u);            // its shadow, brightness, cone and how dark the shadow is
            l = asfloat(place.xyz) - p.at;
            words.bright = asfloat(more.y);
            // One value for what is used after the reach: the shadow's number, the planes, how dark the shadow is.
            shadow = mad(fall.y >> 24u, 65536u, more.x & 511u) + (more.w & 0xff000000u);
            o.power = light_reach(at, index, l, place.w, words.set, words.turned, fall, more.z);
            [branch] if (!(0.0f < o.power)) return;
            w = light_mask(p, at, words.set.z, (shadow >> 16u) & 255u, l);
        }
        [branch] if (!(w < 0.0f || w > 0.0f)) return;
        w = mad(0.003921569f * (-1.0f + light_shadow(shadow & 511u, place_of(p.px))), (float)(shadow >> 24u), 1.0f) * w;
        o.power = o.power * w;
        [branch] if (!(abs(o.power) > 0.0f)) return;

        o.picture = 1.0f;
        o.stain = 1.0f;
        o.stain_wide = 1.0f;
        o.full = 0.0f;
        o.around = 0.0f;
        first = words.set.x;
        const uint kind = words.set.z >> 30u;
        [branch] if (kind == 3u) rectangle_light(p, at, words, l, o);
        else [branch] if (kind == 1u) spot_light(p, at, words, l, o);
        else [branch] if (kind == 2u) tube_light(p, at, words, l, o);
        else point_light(p, at, words, l, o);
        [branch] if (!o.arrives) return;
    }

    // Its colour on the way: its pictures, the water.
    const uint share = lights.Load2(at + 84u).x, flags = lights.Load3(at + 24u).x;
    float through = 0.33333334f * ((o.picture.x + o.picture.y) + o.picture.z);
    float3 shine_tint = o.picture * o.stain;
    float3 matte_tint = o.picture * mad(byte_share((share >> 9u) & 255u), -1.0f + o.stain_wide, 1.0f);
    const float cosine = o.full * o.around;
#ifdef SCATTER_LAYER
    const float from_back = o.full * o.around_back;
#endif
    [branch] if ((flags & 0x40000u) != 0u)
    {
        const float3 water = water_takes(p, at);
        shine_tint *= water;
        matte_tint *= water;
    }
    const uint4 shape = lights.Load4(at + 64u);
    const float4 color = asfloat(light_colors.Load4(((first & 511u) << 4u) + begins(2u)));
    through *= low(32736u & (shape.z << 5u));

    // What the surface makes of it.
    const float a = max(0.001f, squared(light_rough(p, shape.w)));
    const float3 v = to_pixel(p);
    const float nv = facing(p.n, v);
    float k;
    {
        const float3 half_way = unit(o.s - v);
        const float cos_h = saturate(dot3(o.s, half_way));
        const float nl = saturate(dot3(p.n, o.s));
        const float g = highlight(a, saturate(dot3(p.n, half_way)), nl, nv, cos_h, high(shape.z) * o.near) * ((o.near * o.near) * o.power);
        k = fifth(1.0f - cos_h);
        const float gain = -1.0f + rcp(lost(a, nl));
        float3 c = (color.xyz * color.w) * shine_tint;
        c = mad(luma(c) - c, greyness(p.marks), c);
        sums.shine = mad(c, (fresnel(p.f0, p.f90, k) * g) * mad(gain, p.f0, 1.0f), sums.shine);
    }
    const float3 l = unit(o.l);
    const float lh = saturate(dot3(l, unit(l - v)));
#ifdef SCATTER_LAYER
    float layer;
    const float m = matte_of(p, a, nv, saturate(dot3(p.n, l)), lh, layer_lobe(p.layer), o.cos_v, layer) * cosine;
    layer = layer * ((float)((lights.Load(at + 60u) >> 16u) & 255u) * (0.003921569f * from_back));
    sums.matte = mad(mad(1.0f - fresnel(p.f0, p.f90, k), m, layer), (color.xyz * color.w) * matte_tint, sums.matte);
#else
    const float m = matte_of(p, a, nv, saturate(dot3(p.n, l)), lh) * cosine;
    sums.matte = mad((1.0f - fresnel(p.f0, p.f90, k)) * m, (color.xyz * color.w) * matte_tint, sums.matte);
#endif
    through = (color.w * cosine) * through;
    sums.through += float2(through, k * through);
}

// ---- parts of the whole
//
// Outside the loop over the lights a pixel mostly waits for what it reads. So what can be read together is read
// together, before what needs it, and small choices are made without branches.

#ifndef WITHOUT_SUN
// The sun's shadow at the pixel; where its tile says so, the mean of the pixels around at its depth.
float sun_shadow(uint2 px, float shadow, float tile, float raw_depth)
{
    [branch] if (asuint(pass_row(3).x) == 0u) return 0.0f;
    float sum = squared(shadow);
    [branch] if (((asuint(tile) >> 14u) & 1u) != 0u)
    {
        static const int2 around[12] = { int2(-1, -1), int2(1, -1), int2(-1, 1), int2(1, 1), int2(-2, 0), int2(2, 0),
                                         int2(0, -2), int2(0, 2), int2(-4, 0), int2(4, 0), int2(0, -4), int2(0, 4) };
        const float near = 0.00275f * raw_depth;
        float s[12], d[12];
        uint i;
        [unroll] for (i = 0u; i < 12u; ++i)
        {
            const int3 to = int3((int2)px + around[i], 0);
            s[i] = sun_shadows.Load(to).x;
            d[i] = fill_depths.Load(to).x;
        }
        float count = 1.0f;
        [unroll] for (i = 0u; i < 12u; ++i)
        {
            const bool same = abs(d[i] - raw_depth) < near;
            sum = select(same, mad(s[i], s[i], sum), sum);
            count = select(same, 1.0f + count, count);
        }
        sum = over(sum, count);
    }
    return sum;
}
#endif

// Sunlight after the air at a height: where the picture of it is read, and what it is multiplied with.
float air_at(float height) { return exp2(0.25f * log2(0.000125f * height)); }
float3 sun_power_of() { return asfloat(sun_power.Load(84u + begins(SUN_POWER))) * asfloat(sun.Load3(300u + sun_begins())); }

// The marks: which lights of other rooms may light the pixel, and its material. `kind` and `rooms` are of the material's kind.
uint marks_of(uint stencil, uint material, uint kept, uint options, uint kind, uint rooms)
{
    const uint three = stencil & 7u;
    const uint mask = select(three == 2u, ((kept >> 7u) & 1u) * 255u, select((stencil & 3u) == 1u || three == 0u, rooms & 255u, 0u));
    // Joined by a sum that the compiler does not take apart again: it would hold the parts as well.
    return mad(material, 1u << MARK_MATERIAL, (three << MARK_STENCIL) | select((options & 0x200000u) == 0u, MARK_NO_MASK, mask)
                                              | select(material != 65535u && (kind & 4u) != 0u, MARK_GREY, 0u));
}

#ifndef WITHOUT_SUN
// The sun and the sky's light around it.
void add_sun(inout Pixel p, float shadow, uint stencil, uint material, uint kept, uint options, uint kind, uint rooms, inout Sums sums)
{
    // Read first what the pictures are read with, last what only the end needs.
    const uint rows = table_word(1u, 11u), camera_word = table_word(1u, 12u);
    const uint at_sky = sky_begins(), at_sun = sun_begins();
    const float3 map = asfloat(sky.Load3(1996u + at_sky));
    const float3 d = asfloat(sky.Load3(236u + at_sky));
    const float4 how = asfloat(sky.Load4(264u + at_sky));             // two roughnesses, then two strengths
    const float bright = asfloat(exposure.Load(8u + exposure_begins()));
    p.marks = marks_of(stencil, material, kept, options, kind, rooms);

    // The sky's light from the sun's side is made of harmonics in seven slices.
    const float2 at_slices = mad(map.z, p.at.xy, map.xy);
    const float4 across = cloud_row(rows, 33u), down = cloud_row(rows, 34u), deep = cloud_row(rows, 35u);
    const float height = p.at.z - camera_row(camera_word, 12u).z;
    const float4 h0 = sky_slices.SampleLevel(s0, float3(at_slices, 0.0f), 0.0f);
    const float4 h1 = sky_slices.SampleLevel(s0, float3(at_slices, 1.0f), 0.0f);
    const float4 h2 = sky_slices.SampleLevel(s0, float3(at_slices, 2.0f), 0.0f);
    float3 light = 0.88622755f * h0.xyz;
    light = mad(1.0233277f * d.z, h2.xyz, light);
    light = mad(1.0233277f * d.y, h1.xyz, light);
    light = mad(1.0233277f * d.x, float3(h0.w, h1.w, h2.w), light);

    // With the rest of them the clouds' shadow, the air, a picture over the whole screen, and the sun's light by its angle.
    const float2 uv = float2(across.w + mad(across.z, p.at.z, mad(across.y, p.at.y, across.x * p.at.x)),
                             down.w + mad(down.z, p.at.z, mad(down.y, p.at.y, down.x * p.at.x)));
    const float to_clouds = deep.w + mad(deep.z, p.at.z, mad(deep.y, p.at.y, deep.x * p.at.x));
    const float2 edge = abs(mad(uv, 2.0f, -1.0f));
    const bool off = edge.y > 1.0f || edge.x > 1.0f;
    const float3 from = -asfloat(sun.Load3(272u + at_sun));
    const float2 texel = asfloat(view.Load2(76u + view_begins()));
    const float4 h3 = sky_slices.SampleLevel(s0, float3(at_slices, 3.0f), 0.0f);
    const float4 h4 = sky_slices.SampleLevel(s0, float3(at_slices, 4.0f), 0.0f);
    const float4 h5 = sky_slices.SampleLevel(s0, float3(at_slices, 5.0f), 0.0f);
    const float3 h6 = sky_slices.SampleLevel(s0, float3(at_slices, 6.0f), 0.0f).xyz;
    const float3 clouds = select(off, 0.0f, cloud_map.SampleLevel(s0, uv, 1.0f).xyz);
    const float3 in_air = air_map.SampleLevel(s0, air_at(height), 0.0f).xyz;
    light = mad(0.8580852f * (d.z * d.y), h4.xyz, light);
    light = mad(0.8580852f * (d.z * d.x), h3.xyz, light);
    light = mad(0.8580852f * (d.x * d.y), h5.xyz, light);
    light = mad(mad(0.7431249f, d.z * d.z, -0.24770829f), h6, light);
    light = mad(0.4290426f * (d.x * d.x - d.y * d.y), float3(h3.w, h4.w, h5.w), light);
    light = how.z * max(0.0f, bright * light);

    const float3 cover = sun_cover.SampleLevel(s1, texel * (0.5f + (float2)place_of(p.px)), 0.0f).xyz;
    const float nl = dot3(from, p.n);
    const float2 around = round_light_at(nl, 1.0f);
    const float2 limits = asfloat(sky.Load2(580u + at_sky));
    const float2 round = asfloat(sky.Load2(280u + at_sky));           // the sun's size
    const float3 power = sun_power_of() * in_air;
    const float3 cover_by = asfloat(sun.Load3(328u + at_sun));
    float cloud;
    {
        const float out_by = select(off, 1.0f, saturate(10.0f * (-0.9f + max(edge.x, edge.y))));
        const float open = saturate(exp2(-1.442695f * min(clouds.z, max(0.0f, mad(clouds.y, to_clouds, -clouds.x)))) + limits.y);
        cloud = mad(limits.x - open, out_by, open);
    }
    float3 c = mad(how.w * (1.0f - cloud), light * rcp(max(0.001f, cloud)) - power, power) * shadow;
    c = c * cover;
    c = c * mad(cover_by + -1.0f, p.inside, 1.0f);

    float3 s = mirrored(p);
    {
        const float cos_r = saturate(dot3(from, s));
        const float3 e = mad(-from, cos_r, s);
        s = select(round.y > cos_r, unit(mad(round.x * e, rsqrt(dot3(e, e)), from)), s);
    }
    const float3 v = to_pixel(p);
    const float a = max(0.001f, squared(mad(max(mad(how.x - how.y, cloud, how.y), 0.0f), 1.0f - p.rough, p.rough)));
    const float nv = facing(p.n, v);
    float k;
    {
        const float3 half_way = unit(s - v);
        const float cos_h = saturate(dot3(s, half_way));
        const float ns = saturate(dot3(p.n, s));
        const float g = highlight(a, saturate(dot3(p.n, half_way)), ns, nv, cos_h, round.x);
        k = fifth(1.0f - cos_h);
        const float gain = -1.0f + rcp(lost(a, ns));
        sums.shine = mad(luma(c) - c, greyness(p.marks), c) * ((fresnel(p.f0, p.f90, k) * g) * mad(gain, p.f0, 1.0f));
    }
    const float lh = saturate(dot3(from, unit(from - v)));
#ifdef SCATTER_LAYER
    float layer;
    const float m = matte_of(p, a, nv, saturate(nl), lh, layer_lobe(p.layer), -dot3(v, from), layer) * around.x;
    sums.matte = mad(1.0f - fresnel(p.f0, p.f90, k), m, layer * around.y) * c;
#else
    const float m = matte_of(p, a, nv, saturate(nl), lh) * around.x;
    sums.matte = ((1.0f - fresnel(p.f0, p.f90, k)) * m) * c;
#endif
}
#endif

// Sunlight that comes back up from water below.
float3 ground_light(float3 n, float strength, float height)
{
    const float3 power = sun_power_of();
    const float3 d = asfloat(sun.Load3(272u + sun_begins()));
    const float x = 1.0f - abs(d.z);
    const float by = mad(0.98f * x, squared(squared(x)), 0.02f)
                   * ((0.31830987f * strength) * saturate(dot3(float3(-d.xy, d.z), n)));
    return (power * air_map.SampleLevel(s0, air_at(height), 0.0f).xyz) * by;
}

// One of four pixels of the half size picture: it counts by its place and by whether it has the pixel's depth.
void fill_texel(float raw, float share, uint bits, float depth, float2 planes, inout float4 sum)
{
    const float deep = mad(planes.y * planes.x, rcp(mad(planes.y - planes.x, raw, planes.x)), -depth);
    share = select(abs(deep) < 0.125f * max(1e-05f, depth), share, 0.0f);
    const uint3 parts = uint3(bits & 63u, (bits >> 6u) & 31u, (bits >> 11u) & 31u);
    sum = mad(float4(saturate((float3)parts * float3(0.015873017f, 0.032258064f, 0.032258064f)), 1.0f), share, sum);
}

// Light from the sky (x) and from water below (y) at a pixel, from a picture of half the size.
float2 fill_light(float3 n, uint2 px, uint2 four, float2 size, float depth, float2 planes, float2 from_camera, float height)
{
    const float2 power = pass_row(29).zw;
    [branch] if ((power.x <= 0.0f && power.y <= 0.0f) || ((four.x | four.y) & 0xffc0ffc0u) == 0u) return 0.0f;
    const float2 whole = (float2)px;
    const uint at_scene = scene_begins();
    const uint frame_number = scene.Load(1520u + at_scene);
    const float seconds = asfloat(scene.Load(1544u + at_scene));
    float4 sum = 0.0f;
    {
        const uint2 last = (uint2)(size + -1.0f);
        const uint2 a = min(last, px & 0xfffffffeu), b = min(last, 2u + (px & 0xfffffffeu));
        const float2 k = float2(fraction(0.5f * whole.x), fraction(0.5f * whole.y));
        const float raw0 = fill_depths.Load(int3(b, 0)).x, raw1 = fill_depths.Load(int3(a.x, b.y, 0)).x;
        const float raw2 = fill_depths.Load(int3(a, 0)).x, raw3 = fill_depths.Load(int3(b.x, a.y, 0)).x;
        fill_texel(raw0, k.y * k.x, four.x >> 16u, depth, planes, sum);
        fill_texel(raw1, (1.0f - k.x) * k.y, four.x, depth, planes, sum);
        fill_texel(raw2, (1.0f - k.y) * (1.0f - k.x), four.y >> 16u, depth, planes, sum);
        fill_texel(raw3, (1.0f - k.y) * k.x, four.y, depth, planes, sum);
    }
    sum.xyz = select(sum.xyz == 0.0f, 0.0f, sum.xyz * rcp(sum.w));
    const float closed = saturate(sum.x);
    const float open = saturate(1.0f - sum.x);
    const float bent = mad(pass_row(30).z, mad(rcp(squared(0.2f + closed)), 0.04f, -0.0286f) - open, open);
    float2 fill = float2(power.y * (open * saturate(sum.z)), (power.x * saturate(sum.y)) * bent);
    [branch] if (0.0f < fill.x || 0.0f < fill.y)
    {
        // Rippled as by water, on the side of the world the surface faces, chosen by a dither.
        // (Exact, for a last bit in here is another side for the pixel.)
        precise const float step = 5.588238f * (float)(frame_number & 63u);
        const float time = 0.023873242f * seconds;
        precise const float dither = fraction(52.982918f * fraction(mad(0.06711056f, step + whole.x, 0.00583715f * (step + whole.y))));
        const float3 side = saturate((abs(n) + -0.5f) * 2.0f);
        const float two = side.x + side.y;
        const float pick = (two + side.z) * dither;
        const float upright = select(height == 0.0f, 0.0f, exp2(mad(-pass_row(30).y, closed, -0.5f)) * height);
        const float along_y = select(pick < side.x || pick < two, upright, from_camera.y);
        const float along_x = select(pick < side.x, from_camera.y, from_camera.x);
        const float zoom = frame_row(118).y;
        const float2 bend = ripples_bend.SampleLevel(s2, float2(0.075f * (zoom * along_x), 0.075f * mad(zoom, along_y, time)), 0.0f).yz;
        const float mip = max(0.0f, log2(mad(frame_row(172).w * closed, frame_row(118).w, 1.0f)));
        const float one = ripples.SampleLevel(s2, float2((mad(zoom, along_x, 0.5f) - time) - bend.x, mad(zoom, along_y, 0.5f) - bend.y), mip).z;
        const float other = ripples.SampleLevel(s2, float2(mad(zoom, along_x, time) + bend.x, mad(zoom, along_y, bend.y)), mip).z;
        fill = (frame_row(117).w * ((one + other) * 0.5f)) * fill;
    }
    return fill;
}

struct PixelOut
{
    float4 color : SV_Target0;
    uint matte : SV_Target1;    // the matte light alone, 10 bits a colour
};

// The words of the pixel's cell. The pixels of a wave go through them together, so each light is read once for all.
void add_lights(Pixel p, uint words, inout Sums sums)
{
    [branch] if (words == 0xffffffffu) return;
    // Word n lies in slice n + 1.
    const uint first = WaveActiveMin(words & 65535u) + 1u;
    const uint last = min(WaveActiveMax(words >> 16u) + 1u, first + 127u);
    [loop] for (uint slice = first; slice <= last; ++slice)
    {
        // `slice >> 31` is 0; with it the cell is worked out here and not held through the loop.
        const uint by = 3u + (slice >> 31u);
        const uint own = light_grid.Load(int4((p.px >> by) & 8191u, p.px >> (16u + by), slice, 0)).x;
        uint all = WaveActiveBitOr(own);
        [loop] while (all != 0u)
        {
            const uint bit = firstbitlow(all);
            all &= all - 1u;
            [branch] if (((own >> bit) & 1u) != 0u) add_light(p, (slice << 5u) + bit - 32u, sums);
        }
    }
}

uint material_id(uint material) { return (material_ids_word(material * 48u + 12u) >> 16u) << 5u; }

PixelOut main(noperspective float4 pos : SV_Position)
{
    zero = ZERO;
#ifdef QUAD_MASK
    if (((ud[3u + zero].w >> ((uint(pos.x) & 1u) | ((uint(pos.y) & 1u) << 1u))) & 1u) == 0u) discard;
#endif
    Pixel p;
    Sums sums = (Sums)0;
    {
        // What needs nothing read before.
        const uint2 px = (uint2)pos.xy;
        const int3 to = int3(px, 0);
        const uint at_view = view_begins(), at_scene = scene_begins();
        const float4 m0 = asfloat(view.Load4(16u + at_view)), m1 = asfloat(view.Load4(32u + at_view)), m2 = asfloat(view.Load4(48u + at_view));
        const float4 size = asfloat(view.Load4(68u + at_view));    // and one over it
        const float3 soft_by = asfloat(scene.Load3(1588u + at_scene));
        const uint2 tiles = scene.Load2(900u + at_scene);
        const uint options = scene.Load(1804u + at_scene);

        // The title's pictures of the surfaces, the sun's shadow and the lights' cell.
        const float raw_depth = abs(depths_now.Load(to).x);
        const float4 look = gbuffer_look.Load(to);
        const float4 mark = gbuffer_marks.Load(to);
        const float4 shiny = gbuffer_shiny.Load(to);
        const float kept = gbuffer_albedo.Load(to).w;
        const uint stencil = asuint(stencils.Load(to).y);
        const float inside = insides.Load(to).x;
        const uint wet = wet_rows.Load(int3(min(tiles + 0xffffffffu, uint2(px.x, px.y >> 4u)), 0)).x;
        const uint words = light_grid.Load(int4(px >> 3u, 0, 0)).x;
#ifndef WITHOUT_SUN
        // While the sun is off these two read nothing.
        const bool sunny = asuint(pass_row(3).x) != 0u;
        const uint across = ((uint)size.x + 15u) >> 4u;
        const uint sun_tile = min((across * (px.y >> 4u) + (px.x >> 4u)) + ((((uint)size.y + 15u) >> 4u) * across << 1u), 0x7ffffffu);
        const float tile = sun_tiles.Load(select(sunny, sun_tile, 0xffffffffu)).x;
        const float shadow_here = sun_shadows.Load(int3(select(sunny, px, 0xffffu), 0)).x;
#endif

        p.px = mad(px.y, 65536u, px.x);
        // A material names a kind, a kind says more.
        const uint material = (byte_of(mark.w) << 8u) | byte_of(mark.z);
        const uint kind_at = material_id(material) + kinds_begin();
        // The normal, folded into a square of 12 bits a side.
        {
            const uint bits = (byte_of(look.z) << 8u) | byte_of(look.y);
            const float2 o = mad(0.0004884005f, (float2)uint2(bits & 4095u, (((byte_of(look.w) << 16u) | bits) >> 12u) & 4095u), -1.0f);
            const float z = (1.0f - abs(o.x)) - abs(o.y);
            const float fold = saturate(-z);
            p.n = unit(float3(select(0.0f <= o, -fold, fold) + o, z));
            const float soft = saturate((1.0f - look.x) + soft_by.x);
            p.rough = mad(soft_by.z, soft_by.y - soft, soft);
        }
        // Its place: the view ray by the depth.
        {
            const float2 u = mad(1.0f + 2.0f * (float2)px, float2(size.z, -size.w), float2(-1.0f, 1.0f));
            const float both = m2.z * m2.y;
            const float depth = over(both, mad(m2.z - m2.y, raw_depth, m2.y));
            p.at = depth * mad(float3(m0.x, m0.w, m1.z), u.x, mad(float3(m0.y, m1.x, m1.w), u.y, float3(m0.z, m1.y, m2.x)));
        }
        p.inside = max(select((stencil & 8u) != 0u, 1.0f, 0.0f), inside);
        // The highlight's colour. Water darkens it.
        {
            const float3 f0 = (shiny.xyz * shiny.xyz) * mad(-shiny.xyz, shiny.xyz, 2.0f);
            p.f90 = saturate(mad(16.5f, f0.z, mad(16.5f, f0.x, 16.5f * f0.y)));
            const float3 r = sqrt(f0);
            const float3 t = mad(2.33f, r, -0.33000004f);
            const float3 q = saturate(select(t == 0.0f, 0.0f, t * rcp(mad(-0.33000004f, r, 2.33f))));
            p.f0 = select((wet & (1u << (px.y & 15u))) != 0u, q * q, f0);
        }
#ifdef SCATTER_LAYER
        p.layer = saturate(select((byte_of(kept) & 31u) == 27u, 0.06666667f * (float)((byte_of(shiny.w) >> 4u) & 15u), shiny.w) * (1.0f - mark.y));
#endif
        const uint kind = kinds().Load(kind_at + 4u), rooms = kinds().Load(kind_at + 24u);

#ifndef WITHOUT_SUN
        const float shadow = sun_shadow(px, shadow_here, tile, raw_depth);
        [branch] if (0.0f < shadow) add_sun(p, shadow, stencil, material, byte_of(kept), options, kind, rooms, sums);
        else
#endif
        p.marks = marks_of(stencil, material, byte_of(kept), options, kind, rooms);
        add_lights(p, words, sums);
    }

    // Again what needs nothing read before, then the pictures.
    const uint2 px = place_of(p.px);
    const uint material = p.marks >> MARK_MATERIAL;
    float3 shine, matte, from_camera, albedo, back, back_next, back_by;
    float2 bright, planes, size;
    float depth;
    uint2 four;                 // two texels each
    uint kind, kind_at;
    {
        const int3 to = int3(px, 0);
        const uint at_view = view_begins();
        planes = asfloat(view.Load2(52u + at_view));
        const float4 whole = asfloat(view.Load4(68u + at_view));
        size = whole.xy;
        bright = asfloat(exposure.Load2(exposure_begins()));
        const float shut = asfloat(sky.Load(552u + sky_begins()));
        kind_at = material_id(material) + kinds_begin();

        const float nv = facing(p.n, to_pixel(p));
        const float2 uv = whole.zw * (0.5f + (float2)px);
        const float raw_depth = abs(depths_now.Load(to).x);
        albedo = gbuffer_albedo.Load(to).xyz;
        const float3 fit = fit_map.SampleLevel(s1, float2(nv, p.rough), 0.0f).xyz;
        const float3 mirror = mirrors.SampleLevel(s4, uv, 0.0f).xyz;
        const float3 around = sky_around.SampleLevel(s0, uv, 0.0f).xyz;

        // The sky's light and the rim.
        depth = over(planes.y * planes.x, mad(planes.y - planes.x, raw_depth, planes.x));
        shine = bright.x * mirror;
        shine = mad(luma(shine) - shine, greyness(p.marks), shine);
        const float gain = -1.0f + rcp(fit.y);
        [unroll] for (uint i = 0u; i < 3u; ++i)
        {
            shine[i] = (mad(gain, p.f0[i], 1.0f) * mad(fit.x, p.f90 - p.f0[i], fit.y * p.f0[i])) * shine[i];
            matte[i] = bright.x * ((mad(-fit.x, p.f90 - p.f0[i], mad(-fit.y, p.f0[i], 1.0f)) * fit.z) * around[i]);
        }
        back_by = mad(p.f0 - p.f90, sums.through.y, (1.0f - p.f0) * sums.through.x);

        // Asked for before the rim, which waits for its own numbers.
        const uint4 texels = asuint(fill_half.GatherRed(s0, whole.zw * (1.0f + (float2)px)));
        four = mad(texels.yw, 65536u, texels.xz & 65535u);
        const float3 opened = open_directions.Load(int3((uint2)((float2)asuint(pass_row(33).xy) * uv), 0)).xyz;
        from_camera = p.at - camera();
        kind = select(material == 65535u, 0u, kinds().Load(kind_at + 4u));
        [branch] if ((stencil_of(p.marks) & 3u) == 1u || (kind & 2u) != 0u)
        {
            const uint at_rim = rim_begins();
            float part;
            {
                const float4 deep = asfloat(rim.Load4(144u + at_rim));
                const float3 turned = asfloat(rim.Load3(164u + at_rim));
                // (Whether the exponent is nought is asked of its bits. A question of numbers is `fast` here, a driver may leave it out, and where the surface is
                // seen straight on the logarithm is endless: nought times that is no number. What is too small to be normal is nought, as the cards take it,
                // and so is minus nought.)
                const bool flat = (asuint(deep.w) & 0x7f800000u) == 0u;
                const float at_edge = mad(turned.y - turned.x, exp2(select(flat, 0.0f, deep.w * log2(saturate(1.0f - nv)))), turned.x);
                part = (saturate(turned.z + p.n.z) * mad(deep.z - deep.y, saturate(over(depth, deep.x)), deep.y)) * at_edge;
            }
            const float3 more = asfloat(rim.Load3(at_rim)) * (asfloat(rim.Load(24u + at_rim)) * part);
            shine = mad(more, shine, shine);
            matte = mad(more, matte, matte);
        }
        shine = shine + sums.shine;

        // The surface's own colour for light from behind; used further down.
        {
            const float page = max(0.0f, 15.0f * albedo.z);
            const float2 at = float2(mad(albedo.x, 0.05859375f, 0.001953125f), mad(albedo.y, 0.9375f, 0.03125f));
            back = back_pages.SampleLevel(s1, float2(mad(0.0625f, floor(page), at.x), at.y), 0.0f).xyz;
            back_next = back_pages.SampleLevel(s1, float2(mad(0.0625f, 1.0f + floor(page), at.x), at.y), 0.0f).xyz;
        }

        // Highlights where the surface is shut in, from the open direction and its width.
        [branch] if (!(shut <= 0.0f || stencil_of(p.marks) == 6u))
        {
            const float3 b = mad(opened, 2.0f, -1.0f);
            const float bb = dot3(b, b);
            const float wide = saturate(sqrt(bb));
            [branch] if (1.0f > wide)
            {
                const float i = rsqrt(bb);
                const float3 open = unit(mad(mad(-i, b, p.n), wide, kept_zero(b, i)));
                const float r = max(0.1f, p.rough);
                const float apart = abs(r - wide);
                // The mirrored ray is worked out again (`p.px >> 31` is 0), not held from above.
                Pixel again = p;
                again.at = asfloat(asuint(p.at) + (p.px >> 31u));
                const float t = dot3(open, mirrored(again)) * rcp(max(0.0001f, wide));
                const float q = -mad(mad(t * t, -0.698131f, -0.872664f), t, mad(apart, -3.1415927f, 1.5707964f));
                const float seen = saturate(select(q == 0.0f, 0.0f, q * rcp(mad(3.1415927f, r + wide, mad(-3.1415927f, apart, -0.0f)))) + 1.0f);
                const float by = rcp(pass_row(4).w - pass_row(4).z);
                shine = mad(max(0.0f, mad(-pass_row(4).y, p.rough, shut)), -1.0f + saturate(select(isinf(by), abs(by), by) * (seen - pass_row(4).z)), 1.0f) * shine;
            }
        }
    }

    const float2 fill = fill_light(p.n, px, four, size, depth, planes, from_camera.xy, from_camera.z);
    [branch] if (0.0f < fill.y) sums.matte += ground_light(p.n, fill.y, from_camera.z);
    matte = mad(matte, fill.x, matte + sums.matte);

    // What came through from behind.
    {
        back = 0.31830987f * mad(back_next - back, fraction(max(0.0f, 15.0f * albedo.z)), back);
#ifdef SCATTER_LAYER
        back = select(0.0f < layer_lobe(p.layer), layer_open(p.layer), 1.0f) * back;
#endif
        shine = mad(back, back_by, shine);
    }

    // Materials that glow in waves.
    const float glow = select(material == 65535u, 0.0f, (1.0f - pass_row(30).w) * byte_share(kind >> 24u));
    [branch] if (asuint(glow) != 0u)
    {
        const float phase = asfloat(kinds().Load(kind_at + 20u));
        const float seconds = asfloat(scene.Load(1544u + scene_begins()));
        const float near = mad(pass_row(13).x, depth, pass_row(13).y);
        const float turns = mad(pass_row(11).x, seconds, phase + from_camera.x);
        const float part = mad(turns, 0.15915494f, -trunc(0.15915494f * turns));
        const float wave = abs(sin((part - round(part)) * 6.2831855f));
        const float up = wave * rcp(max(0.01f, mad(wave, 1.0f - pass_row(13).z, pass_row(13).z)));
        const float3 hue = pass_row(14u + ((kind >> 2u) & 14u)).xyz;
        shine = mad(pass_row(11).w * (((hue * glow) * up) * saturate(smooth(near))), max(0.2f, luma(matte)), shine);
    }

    PixelOut o;
    matte = bright.y * mad(luma(matte) - matte, greyness(p.marks), matte);
    shine = bright.y * shine;
    o.color = float4(mad(matte, albedo, shine), luma(mad(pass_row(4).x, matte, shine)));
    const uint3 packed = (f32tof16(min(65504.0f, matte)) >> 5u) & 1023u;
    o.matte = (packed.x << 22u) | (packed.y << 12u) | (packed.z << 2u);
    return o;
}
