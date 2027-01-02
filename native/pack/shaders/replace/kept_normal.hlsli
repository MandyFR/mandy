// kept_normal.hlsli - which way a triangle of a structure for rays faces, in one word.
//
// A program that hit a triangle looks its three corners up beside the structure, in the pool all such programs share. Six of the title's do, the reflections, and
// all they make of them is the direction the triangle faces (followed value by value at all 18 places). So the renderer can keep that in the corners' place, 4
// bytes for 36 (`faces` in its `rays.hlsl`), and this file is both sides of it: `kept_word` folds, `kept_at` finds, `kept_corners` unfolds.
//
// The word: two numbers of 16 bits with a sign, the direction laid onto a square (an octahedron unfolded). Its largest error is 0.004 degrees, less than one
// step of a float in the corners does to a thin triangle. Where no direction is, because the corners lie in a line or one of them is no number, it is a word
// that no direction has (KEPT_NONE), and the three corners made of it are one place: what a program makes of those is no number either, as of the real ones.
//
// What is kept: a word that is nought (who looks for corners finds no geometry here), how many geometries, the first triangle of each and behind them how many
// there are in all, then a word a triangle.
#ifndef KEPT_NORMAL_HLSLI
#define KEPT_NORMAL_HLSLI

static const uint KEPT_NONE = 0x80008000u;

// Whether the square of a length is one that can be divided by: no nought, nothing endless and no number. By the bits, whatever a compiler takes floats for.
bool kept_is_length(float square) { return asuint(square) - 0x00800000u < 0x7F000000u; }

// The direction of a triangle with these corners: as the programs work it out, two edges from the first corner, each of length 1, and their cross.
uint kept_word(float3 a, float3 b, float3 c)
{
    precise float3 u = b - a, w = c - a;
    precise float uu = u.x * u.x + u.y * u.y + u.z * u.z, ww = w.x * w.x + w.y * w.y + w.z * w.z;
    if (!kept_is_length(uu) || !kept_is_length(ww)) return KEPT_NONE;
    precise float3 e = u * rsqrt(uu), f = w * rsqrt(ww);
    precise float3 n = float3(e.y * f.z - e.z * f.y, e.z * f.x - e.x * f.z, e.x * f.y - e.y * f.x);
    precise float nn = n.x * n.x + n.y * n.y + n.z * n.z;
    if (!kept_is_length(nn)) return KEPT_NONE;
    precise float2 p = n.xy / (abs(n.x) + abs(n.y) + abs(n.z));
    if (n.z < 0) p = (1 - abs(p.yx)) * select(p >= 0, float2(1, 1), float2(-1, -1));
    int2 q = int2(round(clamp(p, -1, 1) * 32767));
    return (uint(q.x) & 0xFFFFu) | (uint(q.y) << 16u);
}

// The direction a word stands for, of length 1. (Not of KEPT_NONE.)
float3 kept_normal(uint word)
{
    precise float2 p = float2(int2(int(word << 16u), int(word)) >> 16) / 32767;
    precise float3 n = float3(p, 1 - abs(p.x) - abs(p.y));
    precise float fold = max(-n.z, 0);
    n.xy += select(n.xy >= 0, float2(-fold, -fold), float2(fold, fold));
    n *= rsqrt(n.x * n.x + n.y * n.y + n.z * n.z);
    return n;
}

// Three corners that face that way: the first at nought, the others at right angles, one unit from it. Of none: the same place three times.
float3x3 kept_corners(uint word)
{
    if (word == KEPT_NONE) return (float3x3)0;
    precise float3 n = kept_normal(word);
    precise float s = n.z >= 0 ? 1 : -1, t = -1 / (s + n.z), b = n.x * n.y * t;
    return float3x3(0, 0, 0, 1 + s * n.x * n.x * t, s * b, -s * n.x, b, s + n.y * n.y * t, -n.y);
}

// Where the word of triangle `primitive` of geometry `geometry` is, in what is kept at `copy`; all ones: nothing is kept there, or no such triangle.
uint kept_at(RWByteAddressBuffer pool, uint copy, uint geometry, uint primitive)
{
    if (copy == 0xFFFFFFFFu) return 0xFFFFFFFFu;
    uint geometries = pool.Load(copy + 4u);
    if (geometry >= geometries) return 0xFFFFFFFFu;
    uint2 first = pool.Load2(copy + 8u + 4u * geometry);
    if (primitive >= first.y - first.x) return 0xFFFFFFFFu;
    return copy + 4u * (geometries + 3u) + 4u * (first.x + primitive);
}

// The direction of that triangle for a program that runs whichever is kept, three corners or a word (path tracing's own): the first word says which. Of no certain
// length. False: no such triangle, or a word that says it faces nowhere.
bool kept_direction(RWByteAddressBuffer pool, uint copy, uint geometry, uint primitive, out float3 n)
{
    n = 0;
    uint geometries = pool.Load(copy);
    if (geometries == 0u)
    {
        uint at = kept_at(pool, copy, geometry, primitive);
        uint word = at == 0xFFFFFFFFu ? KEPT_NONE : pool.Load(at);
        if (word == KEPT_NONE) return false;
        n = kept_normal(word);
        return true;
    }
    if (geometry >= geometries) return false;
    uint at = pool.Load(copy + 4u * (geometry + 1u)) + primitive;
    if (at >= pool.Load(copy + 4u * (geometries + 1u))) return false;
    uint corner = copy + 4u * (geometries + 2u) + 36u * at;
    float3 a = asfloat(pool.Load3(corner)), b = asfloat(pool.Load3(corner + 12u)), c = asfloat(pool.Load3(corner + 24u));
    n = cross(b - a, c - a);
    return true;
}

// How the six read a corner's numbers (`at`: 12 bytes a corner, as they lie where all three are kept) at the place their own `rt_triangle` found. With
// LEONIDA_NATIVE_ONE_WORD, which the renderer's build says for its own forms of them (`render/renewed.rs`), from the word; without, as the pack's maker compiles
// them, from the pool as ever. RT_CORNERS stands once in front of the reads of a place.
#ifdef LEONIDA_NATIVE_ONE_WORD
#define RT_CORNERS(tri) float3x3 rt_corners = kept_corners(rt_pool.Load(tri));
#define RT_CORNER(tri, at) asuint(rt_corners[(at) / 12u][(at) % 12u / 4u])
#define RT_CORNER3(tri, at) asuint(rt_corners[(at) / 12u])
#else
#define RT_CORNERS(tri)
#define RT_CORNER(tri, at) rt_pool.Load(tri + at)
#define RT_CORNER3(tri, at) rt_pool.Load3(tri + at)
#endif

#endif
