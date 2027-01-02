// For the tests of what is kept beside a structure for rays (structures_tests.rs): the question the title asks of a triangle that was hit, answered once from the
// three corners as they were kept and once from the one word that stands for them. Behind `kept_normal.hlsli`, which the test puts in front of this.
//
// The sums are those of the six programs (`08e50a381bf0a55d` and the others in `pack/shaders/replace`): two edges from the first corner, each of length 1, their
// cross of length 1, turned by the instance's matrix, and the side the ray came from. Does that point along the ray, by a tenth at least?
#define ROOT "RootConstants(num32BitConstants = 4, b0), UAV(u0), UAV(u1), SRV(t0), UAV(u2)"
RWByteAddressBuffer corners_kept : register(u0);
RWByteAddressBuffer words_kept : register(u1);
ByteAddressBuffer questions : register(t0);
RWByteAddressBuffer answers : register(u2);
cbuffer Asking : register(b0) { uint many, corners_at, words_at, begin; };

// (As the title finds a triangle in what is kept today.)
uint corners_of(RWByteAddressBuffer pool, uint copy, uint geometry, uint primitive)
{
    uint geometries = pool.Load(copy);
    if (geometry >= geometries) return 0xffffffff;
    uint2 first = pool.Load2(copy + 4 + 4 * geometry);
    if (primitive >= first.y - first.x) return 0xffffffff;
    return copy + 4 * (geometries + 2) + 36 * (first.x + primitive);
}

float3 facing(float3 a, float3 b, float3 c)
{
    precise float3 u = b - a, w = c - a;
    precise float uu = u.x * u.x + u.y * u.y + u.z * u.z, ww = w.x * w.x + w.y * w.y + w.z * w.z;
    precise float3 e = u * rsqrt(uu), f = w * rsqrt(ww);
    precise float3 n = float3(e.y * f.z - e.z * f.y, e.z * f.x - e.x * f.z, e.x * f.y - e.y * f.x);
    precise float nn = n.x * n.x + n.y * n.y + n.z * n.z;
    precise float3 one = n * rsqrt(nn);
    return one;
}

// A question: three rows of the instance's matrix, the ray's way, the side; which geometry and which triangle of it. An answer: what was found (1, 2: a place in
// what is kept either way; 4, 8: yes, from the corners and from the word; 16: an old reader finds a place among the words; 32, 64: path tracing finds a direction
// either way, 128: and the two are not the same), both numbers, and how far the two directions lie apart (the sine; above 1: they point to opposite sides, 9: one of
// them is none).
[RootSignature(ROOT)]
[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    uint n = id.x + begin;
    if (n >= many) return;
    float3 rows[3] = { asfloat(questions.Load3(64 * n)), asfloat(questions.Load3(64 * n + 12)), asfloat(questions.Load3(64 * n + 24)) };
    float3 way = asfloat(questions.Load3(64 * n + 36));
    float side = asfloat(questions.Load(64 * n + 48));
    uint2 which = questions.Load2(64 * n + 52);
    uint from = corners_of(corners_kept, corners_at, which.x, which.y), word = kept_at(words_kept, words_at, which.x, which.y);
    uint found = (from != 0xffffffff ? 1 : 0) | (word != 0xffffffff ? 2 : 0) | (corners_of(words_kept, words_at, which.x, which.y) != 0xffffffff ? 16 : 0);
    float3 normal[2] = { float3(0, 0, 0), float3(0, 0, 0) };
    if (found & 1) normal[0] = facing(asfloat(corners_kept.Load3(from)), asfloat(corners_kept.Load3(from + 12)), asfloat(corners_kept.Load3(from + 24)));
    if (found & 2)
    {
        float3x3 c = kept_corners(words_kept.Load(word));
        normal[1] = facing(c[0], c[1], c[2]);
    }
    float along[2];
    for (uint i = 0; i < 2; ++i)
    {
        precise float3 turned = side * float3(dot(rows[0], normal[i]), dot(rows[1], normal[i]), dot(rows[2], normal[i]));
        precise float sum = turned.x * way.x + turned.y * way.y + turned.z * way.z;
        along[i] = sum;
        // (By the bits: what is no number says no, whatever a compiler makes of a comparison.)
        bool number = (asuint(sum) & 0x7fffffff) <= 0x7f800000;
        if (number && 0.100000001490116119384765625f <= sum) found |= 4u << i;
    }
    bool2 is = bool2(all((asuint(normal[0]) & 0x7fffffff) < 0x7f800000) && any(normal[0] != 0), all((asuint(normal[1]) & 0x7fffffff) < 0x7f800000) && any(normal[1] != 0));
    float apart = is.x != is.y ? 9 : !is.x ? 0 : length(cross(normal[0], normal[1])) + (dot(normal[0], normal[1]) < 0 ? 2 : 0);
    float3 either[2];
    bool2 there = bool2(kept_direction(corners_kept, corners_at, which.x, which.y, either[0]), kept_direction(words_kept, words_at, which.x, which.y, either[1]));
    for (uint j = 0; j < 2; ++j)
    {
        // (As it goes on with them: by their length, if they have one.)
        float len = length(either[j]);
        if (!there[j] || !(len > 1e-20) || asuint(len) >= 0x7f800000) continue;
        found |= 32u << j;
        either[j] /= len;
    }
    if ((found & 97) == 97)
    {
        // (It multiplies the edges as they are, the word comes of edges of length 1. Of two that lie nearly in a line the cross has little left, and four steps of a
        // float in what it was made of turn it by so much more.)
        float3 a = asfloat(corners_kept.Load3(from)), u = asfloat(corners_kept.Load3(from + 12)) - a, w = asfloat(corners_kept.Load3(from + 24)) - a;
        float left = length(cross(u, w)) / (length(u) * length(w));
        if (!(dot(either[0], either[1]) > 0 && length(cross(either[0], either[1])) < 1.5e-4 + 2.4e-7 / left)) found |= 128;
    }
    answers.Store4(16 * n, uint4(found, asuint(along[0]), asuint(along[1]), asuint(apart)));
}
