// mvfg.hlsl - leonida's own frame generation from the title's motion vectors and depth (crate::mvfg). Ported from the
// PS5 frame generator of the same title (ps5-mvfg fork, native/m3b3/mvfg.comp); the rules and their numbers were tuned
// there against real frames. One source, compiled once per pass with PASS defined.
//
// Convention: motion vectors in render pixels after the title's scale, pointing from frame B (the newer, t = 1) to
// frame A (the older, t = 0): A(p + m(p)) = B(p). Depth is kept as rz, 1 at the near plane and 0 at the far one
// (the title's own depth where it is inverted, else 1 - depth), so "farther" is "smaller" in every comparison.
//
// passes: 1 prep (B's motion dilated by nearest depth), 0 clear (keys and level 0, before each generated frame),
// 2 scatter keys (B's texels to time t, 2x2 footprint, the nearest wins), 3 scatter motion (the winners),
// 4 pyramid down (farthest valid child), 5 pyramid up (holes take the parent), 6 resolve at the picture's size;
// 7 the title's interface put back over a frame generated from pictures without it (crate::mvfg::interface).

cbuffer Constants : register(b0)
{
    uint2 rsz;      // the size of B's motion and depth in use (render pixels)
    uint2 rszA;     // A's
    uint2 osz;      // the picture's size
    float2 vscale;  // B's motion vectors to render pixels
    float2 vscaleA; // A's
    float t;        // this generated frame's time, 0 (A) to 1 (B)
    uint level;     // passes 4 and 5: the finer level of the two
    uint flags;
    float nearp;    // the near and far plane distances
    float farp;
    uint pad0;
    uint2 dsz;      // the part of B's depth in use: rsz, or less where the vectors are at the output's size
    uint2 dszA;     // A's
};

// flags
#define F_DEPTH_INVERTED 1u
#define F_HDR 2u       // the picture is linear scRGB (half float), not display-encoded
#define F_SHOW_B 4u    // no history (first frame, reset): the generated frame is B
#define F_NOGAP 8u
#define F_NOEDGE 16u
#define F_NOSHADE 32u
#define F_NOCORE 64u
#define F_NOBOTH 128u
#define F_MVFLIP 256u  // the title's vectors point the other way
#define F_NODEPTH 512u
#define F_NOLEFT 1024u
#define F_NOLOOSE 2048u
#define F_MATCH 4096u  // where A and B contradict the title's motion, one close by under which they agree
#define F_NOLIGHT 16384u
#define F_NOFRINGE 0x80000000u

Texture2D<float4> frameA : register(t0);
Texture2D<float4> frameB : register(t1);
Texture2D<float4> depthB : register(t2);
Texture2D<float4> mvB : register(t3);
Texture2D<float4> depthA : register(t4);
Texture2D<float4> mvA : register(t5);
RWTexture2D<float4> dil : register(u0);
RWBuffer<uint> keys : register(u1);
RWTexture2D<float4> lvl[7] : register(u2);
RWTexture2D<float4> outImg : register(u9);
SamplerState linearClamp : register(s0);

float rz_of(float d) { return (flags & F_DEPTH_INVERTED) != 0u ? d : 1.0 - d; }
float meters(float rz)
{
    const float n = min(nearp, farp), f = max(nearp, farp);
    const float far_inf = n / max(rz, 1e-9);
    const float finite = n * f / (n + max(rz, 0.0) * (f - n));
    return rz <= 0.0 ? 1e5 : ((f > 1e6 || f <= n) ? far_inf : finite);
}
float2 mv_of(Texture2D<float4> tex, int2 q, float2 s)
{
    const float2 m = tex.Load(int3(q, 0)).xy * s;
    return (flags & F_MVFLIP) != 0u ? -m : m;
}
// The depth's texel under the middle of texel `q` of the motion vectors' grid (`q` itself where both are as large).
int3 in_depth(int2 q, uint2 grid, uint2 size)
{
    const uint2 c = uint2(clamp(q, int2(0, 0), int2(grid) - 1));
    // (The usual case, spared the divisions.)
    if (all(grid == size)) return int3(int2(c), 0);
    return int3(int2((c * 2u + 1u) * size / (grid * 2u)), 0);
}
float rzB(int2 q) { return rz_of(depthB.Load(in_depth(q, rsz, dsz)).x); }
float rzA(int2 q) { return rz_of(depthA.Load(in_depth(q, rszA, dszA)).x); }
float2 mB(int2 q) { return mv_of(mvB, clamp(q, int2(0, 0), int2(rsz) - 1), vscale); }
float2 mA(int2 q) { return mv_of(mvA, clamp(q, int2(0, 0), int2(rszA) - 1), vscaleA); }
// How much of its way from B back to A (`m`, from B's texel `q` with depth `rz`) a thing has at time t. What comes
// nearer at an even speed moves ever faster on the screen, so that is not 1 - t: its place is the mean of the two,
// each weighted with its time and its distance. Where A does not show the same thing (it moves otherwise there, or is
// much nearer or farther), 1 - t.
float back_to_A(float2 q, float2 m, float rz)
{
    const float2 a = (q + 0.5 + m) * float2(rszA) / float2(rsz);
    if ((flags & F_NODEPTH) != 0u || rz <= 0.0 || any(a < 0.0) || any(a >= float2(rszA)))
        return 1.0 - t;
    const float zA = meters(rzA(int2(a))), zB = meters(rz);
    if (zA > zB * 2.0 || zB > zA * 2.0 || length(mA(int2(a)) - m) > 0.5 * length(m) + 2.0)
        return 1.0 - t;
    return (1.0 - t) * zA / ((1.0 - t) * zA + t * zB);
}

#if PASS == 1 // ---------------- prep: dilate B's motion by nearest depth ----------------
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    const int2 o = int2(id.xy);
    if (o.x >= int(rsz.x) || o.y >= int(rsz.y))
        return;
    float bd = -1.0;
    float2 bm = float2(0.0, 0.0);
    for (int dy = -1; dy <= 1; ++dy)
        for (int dx = -1; dx <= 1; ++dx)
        {
            const int2 q = o + int2(dx, dy);
            const float d = rzB(q);
            if (d > bd)
            {
                bd = d;
                bm = mB(q);
            }
        }
    // An object's edge texels carry a mix of its motion and the background's; they scattered half-way into the gap
    // beside it as a streak in the object's color. Where something clearly farther is within 2 texels, take, of the
    // texels about as near as the nearest, the one whose motion differs most from that farther thing's.
    if (bd > 0.0 && (flags & F_NOEDGE) == 0u)
    {
        const int2 DIRS[8] = { int2(1, 0), int2(1, 1), int2(0, 1), int2(-1, 1), int2(-1, 0), int2(-1, -1), int2(0, -1), int2(1, -1) };
        float2 ms[17];
        float ds[17];
        float fd = 1e30;
        float2 fm = float2(0.0, 0.0);
        for (int i = 0; i < 17; ++i)
        {
            const int2 q = o + (i == 0 ? int2(0, 0) : DIRS[(i - 1) & 7] * (1 + ((i - 1) >> 3)));
            ms[i] = mB(q);
            ds[i] = rzB(q);
            if (i > 0 && max(ds[i], 0.0) < fd)
            {
                fd = max(ds[i], 0.0);
                fm = ms[i];
            }
        }
        const float zn = meters(bd), zf = meters(fd);
        if (zf > zn * 1.2 + 0.1)
        {
            float best = -1.0;
            for (int j = 0; j < 17; ++j)
                if (ds[j] > bd * 0.9)
                {
                    const float e = length(ms[j] - fm);
                    if (e > best)
                    {
                        best = e;
                        bm = ms[j];
                    }
                }
        }
    }
    dil[o] = float4(bm, max(bd, 0.0), 1.0);
}
#elif PASS == 0 // ---------------- clear: keys and level 0 ----------------
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    const int2 o = int2(id.xy);
    if (o.x >= int(rsz.x) || o.y >= int(rsz.y))
        return;
    keys[uint(o.y) * rsz.x + uint(o.x)] = 0u;
    lvl[0][o] = float4(0.0, 0.0, 0.0, 0.0);
}
#elif PASS == 2 || PASS == 3 // ---------------- scatter: B's texels to their place at time t ----------------
// The nearest texel wins a place, but depth is B's, and the road just behind a car has come nearer since the time
// being generated: depths within 20 % tie (log steps), and of those the slower texel wins - what stands still on
// screen is what was in front.
uint key_of(float4 v)
{
    if (v.z <= 0.0)
        return 1u; // the sky (depth 0) still counts
    const int q = max(int(floor((log2(v.z) + 40.0) * 3.8018)), 0); // 1 / log2(1.2)
    return ((uint(q) << 8) | uint(255 - min(int(length(v.xy)), 255))) + 1u;
}
void splat(float2 pos, uint key, float4 v)
{
    const int2 f = int2(floor(pos));
    for (int j = 0; j < 4; ++j)
    {
        const int2 q = f + int2(j & 1, j >> 1);
        if (q.x < 0 || q.y < 0 || q.x >= int(rsz.x) || q.y >= int(rsz.y))
            continue;
        const uint i = uint(q.y) * rsz.x + uint(q.x);
#if PASS == 2
        uint was;
        InterlockedMax(keys[i], key, was);
#else
        if (keys[i] == key)
            lvl[0][q] = v;
#endif
    }
}
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    const int2 o = int2(id.xy);
    if (o.x >= int(rsz.x) || o.y >= int(rsz.y))
        return;
    // What leaves the frame between A and B is in no texel of B: a post passing at the side was gone in every generated
    // frame. A's texels, moved on as they moved before A: those that are past the frame's edge by B, and at time t
    // still stand in front of what B shows there. Not where B has a thing as near on that way: it stopped, or slowed.
    if ((flags & F_NOLEFT) == 0u)
    {
        const int2 a = int2((float2(o) + 0.5) * float2(rszA) / float2(rsz));
        const float2 am = mA(a) * float2(rsz) / float2(rszA), gone = float2(o) - am, now = float2(o) - t * am;
        const float az = rzA(a);
        if (az > 0.0 && (any(gone < 0.0) || any(gone >= float2(rsz))) && all(now >= 0.0) && all(now < float2(rsz))
            && meters(rzB(int2(now))) > meters(az) * 1.2 + 0.1)
        {
            bool still = false;
            for (int k = 0; k <= 8 && !still; ++k)
            {
                const float2 q = float2(o) - am * (float(k) / 8.0);
                if (any(q < 0.0) || any(q >= float2(rsz)))
                    break;
                const float zq = meters(rzB(int2(q)));
                still = zq < meters(az) * 1.2 + 0.1 && meters(az) < zq * 1.2 + 0.1;
            }
            const float4 left = float4(am, az, 2.0 - t);
            if (!still)
                splat(now, key_of(left), left);
        }
    }
    const float4 v = dil[o];
    if (v.w < 0.5)
        return;
    // (The levels' fourth value: 0 for none, else 1 and the way back to A.)
    const float back = back_to_A(float2(o), v.xy, v.z);
    splat(float2(o) + back * v.xy, key_of(v), float4(v.xy, v.z, 1.0 + back));
}
#elif PASS == 4 // ---------------- pyramid down: each cell = its farthest valid child ----------------
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    uint sw, sh, dw, dh;
    lvl[level].GetDimensions(sw, sh);
    lvl[level + 1].GetDimensions(dw, dh);
    const int2 o = int2(id.xy);
    if (o.x >= int(dw) || o.y >= int(dh))
        return;
    float4 best = float4(0.0, 0.0, 0.0, 0.0);
    float bd = 1e30;
    for (int j = 0; j < 4; ++j)
    {
        const int2 q = o * 2 + int2(j & 1, j >> 1);
        if (q.x >= int(sw) || q.y >= int(sh))
            continue;
        const float4 v = lvl[level][q];
        if (v.w > 0.5 && v.z < bd)
        {
            bd = v.z;
            best = v;
        }
    }
    lvl[level + 1][o] = best;
}
#elif PASS == 5 // ---------------- pyramid up: a hole takes its parent ----------------
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    uint fw, fh, pw, ph;
    lvl[level].GetDimensions(fw, fh);
    lvl[level + 1].GetDimensions(pw, ph);
    const int2 o = int2(id.xy);
    if (o.x >= int(fw) || o.y >= int(fh))
        return;
    if (lvl[level][o].w > 0.5)
        return;
    if ((flags & F_MATCH) != 0u)
    {
        // Between the four parents around (one motion for all of a coarse cell showed as a block), of those about as far
        // away as the farthest: the motion of something nearer has no place in a gap.
        const float2 at = (float2(o) + 0.5) * 0.5 - 0.5;
        const int2 first = int2(floor(at));
        const float2 k = at - float2(first);
        float4 four[4];
        float farthest = 1e30;
        for (int j = 0; j < 4; ++j)
        {
            four[j] = lvl[level + 1][clamp(first + int2(j & 1, j >> 1), int2(0, 0), int2(pw, ph) - 1)];
            if (four[j].w > 0.5)
                farthest = min(farthest, four[j].z);
        }
        float4 sum = float4(0.0, 0.0, 0.0, 0.0);
        float all_of_it = 0.0;
        for (int i = 0; i < 4; ++i)
            if (four[i].w > 0.5 && four[i].z <= farthest * 1.5 + 1e-6)
            {
                const float part = max(((i & 1) != 0 ? k.x : 1.0 - k.x) * ((i >> 1) != 0 ? k.y : 1.0 - k.y), 1e-3);
                sum += four[i] * part;
                all_of_it += part;
            }
        if (all_of_it > 0.0)
            lvl[level][o] = sum / all_of_it;
        return;
    }
    const float4 p = lvl[level + 1][min(o / 2, int2(pw, ph) - 1)];
    if (p.w > 0.5)
        lvl[level][o] = p;
}
#elif PASS == 6 // ---------------- resolve: the generated frame at time t ----------------
// Colors are worked on in "8-bit units", 0..255 of a display encoding (as stored for the title's 8-bit pictures, PQ
// for a linear HDR one), so every threshold means what it meant on the PS5.
float3 pq_encode(float3 lin)
{
    const float3 y = pow(max(lin * (80.0 / 10000.0), 0.0), 0.1593017578);
    return pow((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y), 78.84375);
}
float3 pq_decode(float3 e)
{
    const float3 p = pow(max(e, 0.0), 1.0 / 78.84375);
    return pow(max(p - 0.8359375, 0.0) / (18.8515625 - 18.6875 * p), 1.0 / 0.1593017578) * (10000.0 / 80.0);
}
float4 enc(float4 c) { return (flags & F_HDR) != 0u ? float4(pq_encode(c.rgb) * 255.0, c.a) : c * 255.0; }
float4 fetch(Texture2D<float4> s, int2 q) { return enc(s.Load(int3(clamp(q, int2(0, 0), int2(osz) - 1), 0))); }
float4 bilinear(Texture2D<float4> s, float2 q) { return enc(s.SampleLevel(linearClamp, q / float2(osz), 0.0)); }
float3 lp5(Texture2D<float4> s, float2 q)
{
    const int2 c = int2(q);
    float3 a = float3(0.0, 0.0, 0.0);
    for (int k = 0; k < 5; ++k)
    {
        const int2 off = k == 0 ? int2(0, 0) : int2((k & 1) != 0 ? 8 : -8, k > 2 ? 8 : -8);
        a += fetch(s, c + off).rgb;
    }
    return a / 5.0;
}
float4 out_of(float3 c, float a)
{
    if ((flags & F_HDR) != 0u)
        return float4(pq_decode(c / 255.0), a);
    return float4(saturate(c / 255.0), a / 255.0);
}
// is a texel next to this one clearly nearer than zP? (a background sample taken right beside something nearer
// carries its color: soft edges)
bool near_edge(bool inA_, int2 q, float zP)
{
    for (int k = 0; k < 4; ++k)
    {
        const int2 n = q + (k == 0 ? int2(1, 0) : k == 1 ? int2(-1, 0) : k == 2 ? int2(0, 1) : int2(0, -1));
        if (meters(inA_ ? rzA(n) : rzB(n)) < zP * 0.8 - 0.1)
            return true;
    }
    return false;
}
static const int2 AROUND[8] = { int2(1, 0), int2(-1, 0), int2(0, 1), int2(0, -1), int2(1, 1), int2(-1, -1), int2(1, -1), int2(-1, 1) };
// How far A and B are from showing the same thing at c if it moves by mm (output pixels, B to A) and has `back` of that
// way back to A left: the largest difference of a color, over five texels.
float differs(float2 c, float2 mm, float back)
{
    const float2 a = c + (1.0 - back) * mm, b = c - back * mm, lim = float2(osz);
    if (!(all(a >= float2(0.0, 0.0)) && all(a < lim) && all(b >= float2(0.0, 0.0)) && all(b < lim)))
        return 1e6;
    float sum = 0.0;
    for (int j = 0; j < 5; ++j)
    {
        const float2 off = j == 4 ? float2(0.0, 0.0) : float2((j & 1) * 2 - 1, (j >> 1) * 2 - 1) * 3.0;
        const float3 d = abs(bilinear(frameA, a + off).rgb - bilinear(frameB, b + off).rgb);
        sum += max(d.r, max(d.g, d.b)) * (j == 4 ? 2.0 : 1.0);
    }
    return sum / 6.0;
}
// What lies around a place, its grain aside, by three texels.
float3 around(Texture2D<float4> s, float2 q)
{
    const int2 i = int2(floor(q));
    return (fetch(s, i).rgb + fetch(s, i + int2(4, 2)).rgb + fetch(s, i + int2(-4, -2)).rgb) * (1.0 / 3.0);
}
float most(float3 d)
{
    d = abs(d);
    return max(d.r, max(d.g, d.b));
}
// How far a frame at b is from what both show at c itself, as differs().
float unlike_still_in(Texture2D<float4> s, float2 c, float2 b)
{
    float sum = 0.0;
    for (int j = 0; j < 5; ++j)
    {
        const float2 off = j == 4 ? float2(0.0, 0.0) : float2((j & 1) * 2 - 1, (j >> 1) * 2 - 1) * 3.0;
        const float3 d = abs((bilinear(frameA, c + off).rgb + bilinear(frameB, c + off).rgb) * 0.5 - bilinear(s, b + off).rgb);
        sum += max(d.r, max(d.g, d.b)) * (j == 4 ? 2.0 : 1.0);
    }
    return sum / 6.0;
}
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    const int2 p = int2(id.xy);
    if (p.x >= int(osz.x) || p.y >= int(osz.y))
        return;
    if ((flags & F_SHOW_B) != 0u)
    {
        outImg[p] = frameB.Load(int3(p, 0));
        return;
    }
    const float2 sc = float2(osz) / float2(rsz);
    const float2 scA = float2(osz) / float2(rszA);
    const int2 r = clamp(int2(float2(p) / sc), int2(0, 0), int2(rsz) - 1);
    float4 v = lvl[0][r];
    // no motion found at any pyramid level (a band wider than the coarsest cell where the scene enters the frame while
    // turning): B's own motion here
    if (v.w < 0.5)
        v = float4(mB(r), rzB(r), 2.0 - t);
    const bool hole = keys[uint(r.y) * rsz.x + uint(r.x)] == 0u;
    const bool matching = (flags & F_MATCH) != 0u;
    const float4 filled = v;
    // So far is background, in a gap whose fill is that far. (From 15 m on all of it is: where the ground meets the sky the fill is often the sky, and the
    // ground is as good. A post at the roadside left blocks of sky on the field behind it.)
    const float behind = min(meters(filled.z), 15.0) * 0.8 - 0.1;
    // A gap because B's part has left the frame, not because something covers it (at speed: a line and a box along the
    // bottom and right): B's own motion continued past the frame edge, followed back to the last place inside the frame.
    bool offB = false;
    if (hole && (flags & F_NOCORE) == 0u)
    {
        float2 M = v.xy;
        const float2 pr = (float2(p) + 0.5) / sc, rlim = float2(rsz);
        float share = 1.0 - t;
        for (int it = 0; it < 4 && !offB; ++it)
        {
            const float2 d = share * M;
            float2 q = pr - d;
            const bool out_ = !(all(q >= float2(0.0, 0.0)) && all(q < rlim));
            if (out_)
            {
                // (By the edge itself, not the middle of its texels: a place in the outer half of one, moving along the
                // edge, would not go anywhere.)
                float s = 1.0;
                if (q.x < 0.0)
                    s = min(s, pr.x / d.x);
                if (q.x > rlim.x)
                    s = min(s, (pr.x - rlim.x) / d.x);
                if (q.y < 0.0)
                    s = min(s, pr.y / d.y);
                if (q.y > rlim.y)
                    s = min(s, (pr.y - rlim.y) / d.y);
                q = pr - s * d;
            }
            const int2 iq = clamp(int2(q), int2(0, 0), int2(rsz) - 1);
            const float2 n = mB(iq);
            if (out_ && length(n - M) < 0.25 * length(M) + 2.0)
            {
                offB = true;
                v = float4(n, rzB(iq), 1.0 + back_to_A(float2(iq), n, rzB(iq)));
            }
            M = n;
            if (matching)
                share = back_to_A(float2(iq), n, rzB(iq));
        }
    }
    // A gap (nothing of B lands here: it was hidden in B, so it is background). The pyramid's fill often hands it the
    // motion of the object that left, a block-shaped ghost beside the character on camera turns. Candidates: that fill,
    // then A's own motion followed to this place; a candidate is valid when A, where it lands, moves the way it
    // assumes; of the valid ones the farthest wins.
    if (hole && !offB && (flags & F_NOGAP) == 0u)
    {
        float2 cm = v.xy;
        float3 best = v.xyz, near_ = v.xyz;
        float best_z = -1.0, near_r = 1e30;
        for (int it = 0; it < 5; ++it)
        {
            const float2 q = ((float2(p) + 0.5) / sc + t * cm) * (sc / scA);
            const bool in_ = all(q >= float2(0.0, 0.0)) && all(q < float2(rszA));
            const int2 iq = clamp(int2(q), int2(0, 0), int2(rszA) - 1);
            const float2 am = mA(iq);
            const float ad = rzA(iq);
            const float rr = length(am - cm);
            if (in_ && rr < near_r)
            {
                near_r = rr;
                near_ = float3(cm, ad);
            }
            if (in_ && rr < max(2.0, 0.25 * length(cm)) && meters(ad) > best_z)
            {
                best_z = meters(ad);
                best = float3(cm, ad);
            }
            cm = am;
        }
        if (matching) // (no candidate that is nearer than the fill: it shows a piece of who left)
            v = float4(best_z >= behind ? best : filled.xyz, 2.0 - t);
        else
            v = float4(best_z >= 0.0 ? best : near_, 2.0 - t);
    }
    const float2 m = v.xy * sc;
    float2 c = float2(p) + 0.5;
    const float to_B = (flags & F_NODEPTH) != 0u ? 1.0 - t : v.w - 1.0;
    // A gap where A, too, shows something nearer (between an arm and the body it swings before): neither frame has this
    // place. The closest one A has the background of, not a piece of who stands before it.
    if (matching && hole && !offB)
    {
        if (meters(rzA(int2((c + t * m) / scA))) < behind)
        {
            int reach = 2;
            for (int k = 0; k < 40; ++k)
            {
                if (k > 0 && (k & 7) == 0)
                    reach = reach * 3 / 2 + 1;
                const float2 at = c + float2(AROUND[k & 7] * reach) * sc;
                const float2 q = (at + t * m) / scA;
                if (all(q >= float2(0.0, 0.0)) && all(q < float2(rszA)) && meters(rzA(int2(q))) >= behind)
                {
                    c = at;
                    break;
                }
            }
        }
    }
    const float2 qA = c + (1.0 - to_B) * m;
    const float2 qB = c - to_B * m;
    const float4 cA = bilinear(frameA, qA);
    const float4 cB = bilinear(frameB, qB);
    const float2 lim = float2(osz);
    const bool inA = all(qA >= float2(0.0, 0.0)) && all(qA < lim);
    const bool inB = all(qB >= float2(0.0, 0.0)) && all(qB < lim);
    bool visA = inA;
    float softA = 1.0; // A's share, lowered step by step as A's own motion disagrees (a hard switch showed as outlines)
    float2 mA_land = float2(1e4, 1e4); // A's own motion where the A sample lands (unknown: huge)
    const bool visB0 = !hole && inB;
    if (visA)
    {
        // is the point hidden in A by something nearer, or did A show something much farther there?
        const int2 ra = clamp(int2(qA / scA), int2(0, 0), int2(rszA) - 1);
        mA_land = mA(ra);
        const float zA = meters(rzA(ra)), zP = meters(v.z);
        // the far limit grows with the motion: a road rushing at the camera is 2-3 m farther in A than in B
        const float far_k = (flags & F_NOCORE) == 0u ? length(m) / 150.0 : 0.0;
        visA = zA > zP * 0.97 - 0.05 && zA < zP * (1.3 + far_k) + 1.0;
        // a car's bumper and the road under it are almost equally far: compare A's own motion there too
        if (visA && visB0)
        {
            const float lim_m = max(4.0, 0.6 * length(v.xy));
            softA = 1.0 - saturate((length(mA_land - v.xy) - lim_m) / (0.5 * lim_m));
        }
    }
    const float dA0 = rzA(int2(float2(p) / scA));
    bool visB = visB0;
    // the character's outline as a hairline in the sky on both sides on camera turns: one sample lands right beside
    // the character in its frame and carries the soft edge; the other frame has a clean sample: use that one alone
    if (visA && visB && (flags & F_NOFRINGE) == 0u)
    {
        const float zE = meters(v.z);
        const bool eA = near_edge(true, int2(qA / scA), zE);
        const bool eB = near_edge(false, int2(qB / sc), zE);
        if (eA && !eB)
            visA = false;
        else if (eB && !eA)
            visB = false;
    }
    // near the edge of the frame a sample fades out, so the line where one frame stops having the scene does not show
    const float few = (flags & F_NOCORE) == 0u ? 200.0 : 48.0;
    const float fA = saturate(min(min(qA.x, lim.x - qA.x), min(qA.y, lim.y - qA.y)) / few);
    const float fB = saturate(min(min(qB.x, lim.x - qB.x), min(qB.y, lim.y - qB.y)) / few);
    const float shA = visA ? (1.0 - t) * softA * max(fA, 0.02) : 0.0;
    const float shB = visB ? t * max(fB, 0.02) : 0.0;
    // neither usable: if only one of the two samples is inside the frame, take that one
    const float wNone = inA != inB ? (inA ? 1.0 : 0.0) : 1.0 - t;
    const float wA = (shA + shB) > 0.0 ? shA / (shA + shB) : wNone;
    float4 o = cA * wA + cB * (1.0 - wA);
    // The two frames contradict what the motion says is the same thing: a shadow, which has the ground's motion and goes
    // with who throws it or hangs on the camera; the soft edge of an arm. A mix of both shows it twice, half there. Tried
    // are no motion and those close by, and the one they agree best under is taken, the more so the clearer it is. (It
    // does what the rules for shading, text and overlays below do, which had this wrong for who walks.)
    const float3 apart = abs(cA.rgb - cB.rgb);
    const bool fast = length(m) > osz.y / 30.0; // (the ground under a car, not beside who walks)
    const bool covered = matching && fast && !hole && inA && inB && visB && wA <= 0.05 && length(mA_land) * sc.x < 16.0;
    // Light that goes with the camera over ground that does not (a car's lamps on the road by night). About its middle the ground's motion leads to one edge of it in A and to the other in
    // B, as dark as each other: the two agree, and a dark band went through it. A bit further on along that motion and a bit back they do not, where one edge has become brighter and the
    // other darker, while the place itself has the same in both. Then the light is the place's own, and the ground's grain goes with the ground.
    if (matching && (flags & F_NOLIGHT) == 0u && fast && !hole && visA && visB && inA && inB)
    {
        const float3 hereA = around(frameA, c), hereB = around(frameB, c), thereA = around(frameA, qA), thereB = around(frameB, qB);
        const float3 off = hereA * (1.0 - t) + hereB * t - (thereA * wA + thereB * (1.0 - wA));
        float still = most(hereA - hereB), moved = 0.0;
        // (Beside something else, the car itself, what lies around says nothing of the ground.)
        const float whole = saturate((20.0 - max(most(thereA - cA.rgb), most(thereB - cB.rgb))) / 10.0);
        if (whole > 0.0 && most(off) > 3.0)
        {
            for (int s = -1; s <= 1; s += 2)
            {
                const float2 by = m * (0.25 * s);
                const float4 w = lvl[0][clamp(r + int2(round(by / sc)), int2(0, 0), int2(rsz) - 1)];
                const float2 its = w.xy * sc;
                const float back = (flags & F_NODEPTH) != 0u ? 1.0 - t : w.w - 1.0;
                if (w.w > 0.5)
                {
                    moved = max(moved, most(around(frameA, c + by + (1.0 - back) * its) - around(frameB, c + by - back * its)));
                    still = max(still, most(around(frameA, c + by) - around(frameB, c + by)));
                }
            }
            o.rgb = clamp(o.rgb + whole * saturate((0.7 * moved - 5.0 - still) / 10.0) * off, 0.0, 255.0);
        }
    }
    if (matching && !hole && inA && inB && (visA || visB) && (covered || max(apart.r, max(apart.g, apart.b)) > 14.0))
    {
        const float said = covered ? unlike_still_in(frameB, c, qB) : differs(c, m, to_B);
        if (said > 10.0)
        {
            float2 mm = float2(0.0, 0.0), last = m;
            float back = 1.0 - t, least = differs(c, mm, back);
            int reach = 6;
            for (int k = 0; k < 24 && !covered; ++k)
            {
                if (k > 0 && (k & 7) == 0)
                    reach *= 4;
                const float4 w = lvl[0][clamp(r + AROUND[k & 7] * reach, int2(0, 0), int2(rsz) - 1)];
                const float2 other = w.xy * sc;
                if (w.w < 0.5 || length(other - m) < 1.0 || length(other - last) < 0.5)
                    continue;
                last = other;
                const float its = (flags & F_NODEPTH) != 0u ? 1.0 - t : w.w - 1.0;
                const float e = differs(c, other, its) + 0.5;
                if (e < least)
                {
                    least = e;
                    mm = other;
                    back = its;
                }
            }
            const float sure = saturate((0.7 * said - 5.0 - least) / 16.0);
            if (sure > 0.0 && ((visA && visB) || covered || least < 8.0))
                o = lerp(o, bilinear(frameA, c + (1.0 - back) * mm) * (1.0 - t) + bilinear(frameB, c - back * mm) * t, sure);
        }
    }
    const float4 a0 = fetch(frameA, p), b0 = fetch(frameB, p);
    const float3 dd = abs(a0.rgb - b0.rgb);
    const float du = max(dd.r, max(dd.g, dd.b));
    // Shading that stays in place on screen while the ground under it moves (the car's shadow, its contact strip): the
    // title's motion is the ground's, so the warp carries lit road into the shadow and the dark strip down the road.
    // Where only one frame gives the sample, or the two disagree, and the same place is about equally bright in both
    // real frames, take that place itself. (With F_MATCH in a gap alone: the ground a car has just bared was behind its
    // shadow in A, which showed there a second time. Elsewhere what F_MATCH finds is nearer the truth.)
    if ((!matching || hole) && (flags & F_NOSHADE) == 0u)
    {
        bool want = false;
        float kdis = 1.0;
        if (visA && visB && wA > 0.05 && wA < 0.95 && (flags & (F_NOCORE | F_NOBOTH)) == 0u)
        {
            const float3 dw3 = abs(cA.rgb - cB.rgb);
            kdis = saturate((max(dw3.r, max(dw3.g, dw3.b)) - 10.0) / 10.0);
            if (min(fA, fB) < 1.0)
                kdis = max(kdis, saturate((abs(wA - 0.5) * 2.0 - 0.1) / 0.8));
            want = kdis > 0.0;
        }
        else if (wA <= 0.05 && !hole && inA && inB)
            want = length(mA_land) * sc.x < 16.0;
        else if (wA >= 0.95 && hole && inA)
        {
            want = !inB;
            if (inB)
            {
                const float2 mBq = mB(int2(qB / sc));
                want = length(mBq - v.xy) < 0.35 * length(v.xy) + 2.0;
                // B moves faster there than the guess: followed with B's own motion, this place is past the frame edge
                if (!want && (flags & F_NOCORE) == 0u)
                {
                    const float2 u = c - (1.0 - t) * mBq * sc;
                    want = !(all(u >= float2(0.0, 0.0)) && all(u < lim));
                }
            }
        }
        if (want)
        {
            const float3 A0 = lp5(frameA, float2(p)), B0 = lp5(frameB, float2(p));
            const float3 d0 = abs(A0 - B0);
            // (Where B's part is past the frame edge there is A alone, the shadow in it: about equally bright beside how
            // much darker that is, for the ground's own grain is more than 6 apart.)
            const float3 off = max(A0 * (1.0 - t) + B0 * t - o.rgb, 0.0);
            const float even = !offB || (flags & F_NOLOOSE) != 0u ? 6.0 : max(6.0, 0.2 * max(off.r, max(off.g, off.b)));
            const float kst = kdis * (1.0 - saturate((max(d0.r, max(d0.g, d0.b)) - even) / even));
            if (kst > 0.0 && (flags & F_NOCORE) == 0u)
                o.rgb = lerp(o.rgb, a0.rgb * (1.0 - t) + b0.rgb * t, kst);
            else if (kst > 0.0)
            {
                const float3 Aw = lp5(frameA, qA), Bw = lp5(frameB, qB);
                o.rgb = clamp(o.rgb + kst * ((A0 * (1.0 - t) + B0 * t) - (Aw * wA + Bw * (1.0 - wA))), 0.0, 255.0);
            }
        }
    }
    // (a near thing that has left the frame by B, a post at the side: A alone has it, and B shows what is behind it)
    const bool left = (flags & F_NOLEFT) == 0u && !hole && !inB && meters(v.z) * 1.2 + 0.1 < meters(rzB(r));
    // B's part is past the frame edge and A, where the sample lands, shows something that stands still on screen (the
    // car): neither frame has this place, so the same place in both
    // (With F_MATCH also where B's part is off by less than a texel.)
    if ((offB || (matching && !hole && !inB && !left)) && inA && length(mA_land) * sc.x < 24.0 && length(mA_land - v.xy) > 0.6 * length(v.xy))
        o = a0 * (1.0 - t) + b0 * t;
    // (Or what A shows there, on the ground itself, stays on the screen as well: the car's shadow.)
    else if (matching && fast && (hole || !inB) && !left && inA)
    {
        // (Darker, that is: a line on the road that is no longer in B is A's alone to tell of.)
        const float3 stays = lp5(frameA, c) * (1.0 - t) + lp5(frameB, c) * t, shown = lp5(frameA, qA);
        if (dot(stays - shown, float3(1.0, 1.0, 1.0)) > 0.0)
        {
            const float least = differs(c, float2(0.0, 0.0), 1.0 - t);
            o = lerp(o, a0 * (1.0 - t) + b0 * t, saturate((unlike_still_in(frameA, c, qA) - least - 2.0) / 8.0));
        }
    }
    // a thin near thing (a pole, a wire) passing between its places in A and B, or one that has left the frame by B:
    // both frames show the far background
    const float z0 = min(meters(dA0), meters(rzB(r)));
    const bool thin = visA && (left || (visB && z0 > 15.0 && meters(v.z) < z0 * 0.9));
    // text that is not in the title's interface plane (subtitles): the place and at least three of its four neighbors
    // 2 px away unchanged between A and B
    bool text_here = false;
    if (!matching && du < 2.5 && length(m) > 2.0 && !thin)
    {
        int ns = 0;
        for (int k = 0; k < 4; ++k)
        {
            const int2 n = p + (k == 0 ? int2(2, 0) : k == 1 ? int2(-2, 0) : k == 2 ? int2(0, 2) : int2(0, -2));
            const float3 dn = abs(fetch(frameA, n).rgb - fetch(frameB, n).rgb);
            ns += max(dn.r, max(dn.g, dn.b)) < 2.5 ? 1 : 0;
        }
        text_here = ns >= 3;
    }
    if (text_here)
        o = (a0 + b0) * 0.5;
    // overlays the vectors do not describe: both warped samples valid but clearly disagreeing while the same place
    // barely changed -> the same place
    else if (!matching && visA && visB && !thin)
    {
        const float3 dwv = abs(cA.rgb - cB.rgb);
        const float dw = max(dwv.r, max(dwv.g, dwv.b));
        if (du < 0.25 * dw && du < 24.0 && dw > 48.0)
            o = a0 * (1.0 - t) + b0 * t;
    }
    outImg[p] = out_of(o.rgb, b0.a);
}
#elif PASS == 7 // ---------------- interface: the title's interface over a generated frame ----------------
// (crate::mvfg::interface) frameA the title's picture, frameB the same without its interface (crate::hudless): the
// generated frame was made from pictures without it, so where the two differ the interface is put back from the
// picture, unmoved, in proportion to the difference (its edges and translucent parts partly).
[numthreads(8, 8, 1)] void main(uint3 id : SV_DispatchThreadID)
{
    const int2 p = int2(id.xy);
    if (p.x >= int(osz.x) || p.y >= int(osz.y))
        return;
    const float4 shown = frameA.Load(int3(p, 0));
    const float3 bare = frameB.Load(int3(p, 0)).rgb;
    const float3 d = abs(shown.rgb - bare);
    float w = max(d.r, max(d.g, d.b));
    if ((flags & F_HDR) != 0u)
        w /= max(1.0, max(max(shown.r, max(shown.g, shown.b)), max(bare.r, max(bare.g, bare.b))));
    w = saturate(w * 64.0);
    if (w > 0.0)
        outImg[p] = lerp(outImg[p], shown, w);
}
#endif
