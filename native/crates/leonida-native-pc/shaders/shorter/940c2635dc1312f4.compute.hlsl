// 940c2635dc1312f4, compute: the light a point gets from the probes on the screen round it, with the sky's share, and what it mirrors of them, for the
// surfaces light goes through: leaves, cloth, skin (origin: NOTICE.md).
//
// Every value comes from the same operations in the same order as the game's (mad() where it multiplies and adds in one step). What is laid out
// differently from the pack's translation:
// - the walk over the probes, there three times (the four round the point, then one and one more where those give nothing), is one loop;
// - so is the light of the up to four probes that are kept, and what a point mirrors is one function for both of its layers;
// - a material's kind is a bit in a number, not a chain of comparisons; a buffer the game reads for some of them and makes nothing of is left alone.
//
// The console's product, by which nought times anything is nought, stands (Zero) where a factor can be endless or no number; the rest are plain ones.

cbuffer UserData : register(b0, space0) { uint4 ud[2]; };
cbuffer GatherCb : register(b128, space1) { uint4 gatherCb[4096]; };
cbuffer SceneCb : register(b129, space1) { uint4 sceneCb[4096]; };
cbuffer CameraCb : register(b130, space1) { uint4 cameraCb[4096]; };

ByteAddressBuffer frameBuf : register(t128, space1);
ByteAddressBuffer worldBuf : register(t129, space1);
ByteAddressBuffer exposureBuf : register(t130, space1);
ByteAddressBuffer viewBuf : register(t131, space1);

ByteAddressBuffer probeBuf : register(t0, space2);
ByteAddressBuffer lightBuf : register(t1, space2);
ByteAddressBuffer profileBuf : register(t2, space2);
Texture2D<float4> normalTex : register(t3, space2);
Buffer<float4> behindBuf : register(t4, space2);
Texture2D<float4> glossTex : register(t5, space2);
Texture2D<float4> depthTex : register(t6, space2);
Texture2D<float4> otherDepthTex : register(t7, space2);
Buffer<float4> openBuf : register(t9, space2);
Buffer<float4> noiseBuf : register(t10, space2);
Texture2D<float4> heightTex : register(t11, space2);
Texture2D<uint4> holeTex : register(t12, space2);
Texture2D<uint4> kindTex : register(t13, space2);
Texture2D<float4> modelTex : register(t14, space2);
Texture2D<float4> thinTex : register(t15, space2);
Texture2D<float4> skyTex : register(t16, space2);
Texture2D<float4> thickTex : register(t17, space2);
Texture2D<float4> coverTex : register(t18, space2);
Texture2D<float4> profileTex : register(t19, space2);
Buffer<float4> distanceBuf : register(t20, space2);
Buffer<float4> tileBuf : register(t21, space2);
Texture2D<float4> surfaceTex : register(t22, space2);
Texture2D<uint4> markTex : register(t23, space2);
// (Of this one the pack has no register: it is found by the title's table.)
ByteAddressBuffer lists : register(t252, space1);
static Texture2D<float4> coatTex = ResourceDescriptorHeap[lists.Load(((ud[1].y + 320u) >> 5u) << 2u) & 0x0fffffffu];

RWTexture2D<float4> plainOut : register(u0, space2);
RWTexture2D<float4> packedOut : register(u1, space2);
RWTexture2D<float4> coatOut : register(u2, space2);
RWTexture2D<float4> openOut : register(u3, space2);
RWTexture2D<float4> glossOut : register(u4, space2);
RWTexture2D<float4> distanceOut : register(u5, space2);

SamplerState clampSamp : register(s0, space0);
SamplerState skySamp : register(s1, space0);

#define MOST 3.40282347e+38
#define NOWHERE 33554431

uint Nudge(uint i) { return ((ud[1].w >> (i << 1)) & 3) << 2; }

#define FRAME(o) (Nudge(0) + (o))
#define WORLD(o) (Nudge(1) + (o))
#define EXPOSURE(o) (Nudge(2) + (o))
#define VIEW(o) (Nudge(3) + (o))
#define PROBE_NUDGE ((ud[1].w >> 28) & 12)
#define LIGHT_NUDGE ((ud[1].w >> 26) & 12)
#define PROFILE_NUDGE ((ud[1].w >> 24) & 12)

float4 Gather(uint row) { return asfloat(gatherCb[row]); }
float4 Scene(uint row) { return asfloat(sceneCb[row]); }

float Half(uint x) { return f16tof32(x); }

// The console's product: nought times anything is nought, what is endless or no number too.
float Zero(float a, float b) { return or(a == 0.0, b == 0.0) ? 0.0 : a * b; }
float3 Zero(float a, float3 b) { return select(or(a == 0.0, b == 0.0), 0.0, a * b); }
float3 Zero(float3 a, float3 b) { return select(or(a == 0.0, b == 0.0), 0.0, a * b); }

struct Eye
{
    float4 a;
    float4 b;
    float3 c;
};

float3 Ray(Eye e, float x, float y)
{
    return float3(mad(e.a.z, x, mad(e.a.w, y, e.b.x)), mad(e.b.y, x, mad(e.b.z, y, e.b.w)), mad(e.c.x, x, mad(y, e.c.y, e.c.z)));
}

float DepthAt(uint2 p)
{
    if ((gatherCb[20].y & 1) == 0)
        return depthTex.Load(int3(p, 0)).x;
    return abs(otherDepthTex.Load(int3(p, 0)).x);
}

float3 Unfold(uint bits)
{
    float x = mad(0.000488400517, float(bits & 4095), -1.0);
    float y = mad(0.000488400517, float((bits >> 12) & 4095), -1.0);
    float z = (1.0 - abs(x)) - abs(y);
    float t = saturate(-z);
    y = (y >= 0.0 ? -t : t) + y;
    x = (x >= 0.0 ? -t : t) + x;
    float k = rsqrt(mad(z, z, mad(x, x, y * y)));
    return float3(x * k, y * k, k * z);
}

float3 Direction(float4 texel)
{
    return Unfold((uint(255.0 * texel.y) << 8 | uint(255.0 * texel.x)) | uint(255.0 * texel.z) << 16);
}

struct Basis
{
    float flat;
    float x;
    float y;
    float z;
    float xy;
    float xz;
    float yz;
    float xx;
    float zz;
};

Basis Lobe(float3 n, float s)
{
    Basis o;
    float s2 = s * s;
    float one = mad(-s, s, 1.0);
    float k = 0.488602519 * mad(-s2, s, 1.0);
    float q = mad(3.0, mad(-s2, s2, 1.0), -(one + one));
    float ax = 0.858085513 * n.x;
    o.flat = 0.886227012 * one;
    o.x = (2.09439516 * n.x) * k;
    o.y = (2.09439516 * n.y) * k;
    o.z = (2.09439516 * n.z) * k;
    o.xz = (ax * n.z) * q;
    o.xy = (ax * n.y) * q;
    o.yz = ((0.858085513 * n.y) * n.z) * q;
    o.xx = (0.429042757 * mad(n.x, n.x, -(n.y * n.y))) * q;
    o.zz = mad(n.z * n.z, 0.743123889, -0.247707963) * q;
    return o;
}

float3 Light(uint probe, Basis b)
{
    uint at = probe * 56 + LIGHT_NUDGE;
    uint4 p = lightBuf.Load4(at);
    uint4 q = lightBuf.Load4(at + 16);
    uint4 r = lightBuf.Load4(at + 32);
    uint2 s = lightBuf.Load2(at + 48);
    float3 c;
    c.x = Half(p.x) * b.flat;
    c.x = mad(Half(p.y >> 16), b.x, c.x);
    c.x = mad(Half(p.z), b.y, c.x);
    c.x = mad(Half(q.x), b.z, c.x);
    c.x = mad(Half(q.z), b.xz, c.x);
    c.x = mad(Half(q.w >> 16), b.xx, c.x);
    c.x = mad(Half(r.x), b.yz, c.x);
    c.x = mad(Half(r.z), b.xy, c.x);
    c.x = mad(Half(s.x), b.zz, c.x);
    c.y = Half(p.x >> 16) * b.flat;
    c.y = mad(Half(p.z >> 16), b.y, c.y);
    c.y = mad(Half(p.w >> 16), b.x, c.y);
    c.y = mad(Half(q.x >> 16), b.z, c.y);
    c.y = mad(Half(q.z >> 16), b.xz, c.y);
    c.y = mad(Half(r.x >> 16), b.yz, c.y);
    c.y = mad(Half(r.y >> 16), b.xx, c.y);
    c.y = mad(Half(r.z >> 16), b.xy, c.y);
    c.y = mad(Half(s.x >> 16), b.zz, c.y);
    c.z = Half(p.y) * b.flat;
    c.z = mad(Half(p.w), b.y, c.z);
    c.z = mad(Half(q.y), b.z, c.z);
    c.z = mad(Half(q.y >> 16), b.x, c.z);
    c.z = mad(Half(q.w), b.xz, c.z);
    c.z = mad(Half(r.y), b.yz, c.z);
    c.z = mad(Half(r.w), b.xy, c.z);
    c.z = mad(Half(r.w >> 16), b.xx, c.z);
    c.z = mad(Half(s.y), b.zz, c.z);
    return max(0.0, c);
}

float Signed(float v, float s) { return asfloat(asuint(v) ^ (asuint(s) & 0x80000000)); }

float3 Gloss(uint probe, float2 texel, float3 r, float alpha)
{
    uint w = probeBuf.Load(probe * 12 + 8 + PROBE_NUDGE);
    float3 n = mad(0.00784313772, float3(w & 255, (w >> 8) & 255, (w >> 16) & 255), -1.0);
    float k = rsqrt(mad(n.z, n.z, mad(n.x, n.x, n.y * n.y)));
    float z = n.z * k;
    float x = k * n.x;
    float y = k * n.y;
    float s = z >= 0.0 ? 1.0 : -1.0;
    float sx = s * x;
    float a = 1.0 / mad(n.z, k, s);
    float ya = y * a;
    float yax = ya * x;
    float u = mad(sx, r.z, mad(s * yax, r.y, mad(a * x, sx, -1.0) * r.x));
    float v = mad(y, r.z, mad(mad(ya, y, -s), r.y, yax * r.x));
    float t = mad(z, r.z, mad(y, r.y, x * r.x));
    float root = sqrt(1.0 - abs(t));
    float q = min(abs(u), abs(v)) * (1.0 / (5.42101086e-20 + max(abs(u), abs(v))));
    float p = mad(mad(mad(mad(mad(q, -0.0251390971, 0.0419038832), q, 0.08817707), q, -0.247333735), q, 0.00615720171), q, 0.636226535);
    float angle = abs(u) < abs(v) ? mad(-p, q, 0.999995947) : mad(p, q, 4.06758545e-06);
    float first = mad(root, -angle, root);
    float second = angle * root;
    bool below = 0.0 > t;
    float cv = Signed(below ? 1.0 - first : second, v);
    float cu = Signed(below ? mad(-angle, root, 1.0) : first, u);
    float2 place = float2(mad(cv + cu, 0.5, 0.5), mad(cu - cv, 0.5, 0.5));
    float level = min(2.0, log2(mad(8.0, max(0.0, mad(Gather(16).y, alpha, -0.125)), 1.0)));
    float low = floor(level);
    float scale = float(1u << uint(low));
    float size = 8.0 / scale;
    float2 c0 = mad(clamp(place * size, 0.5, -0.5 + size), scale, texel);
    size = 0.5 * size;
    float2 c1 = mad(clamp(place * size, 0.5, -0.5 + size), scale + scale, texel);
    float2 inv = asfloat(frameBuf.Load2(FRAME(1812)));
    float3 g0 = glossTex.SampleLevel(clampSamp, inv * c0, low).xyz;
    float3 g1 = glossTex.SampleLevel(clampSamp, inv * c1, 1.0 + low).xyz;
    return mad(g1 - g0, frac(level), g0);
}

struct Thin
{
    bool on;
    float soak;
    float3 through;
};

float Pass(float e) { return (0.25 * e) * mad(e, e, 3.0); }

Thin Through(uint2 cell, uint kinds)
{
    Thin o;
    uint model = 31 & uint(255.0 * modelTex.Load(int3(cell, 0)).w);
    float wet = thinTex.Load(int3(cell, 0)).w;
    o.on = ((0x181C00A0u >> model) & 1) != 0 || (((0x181Cu >> model) & 1) != 0 && 0.0 < wet);
    o.on = o.on && ((0x32u >> (kinds & 7)) & 1) == 0;
    o.soak = 0.0;
    o.through = 0.0;
    if (o.on) {
        if (model == 19) {
            float2 which = profileTex.Load(int3(cell, 0)).zw;
            uint listed = worldBuf.Load(32767 < (uint(255.0 * which.y) << 8) + uint(255.0 * which.x) ? WORLD(1504) : WORLD(1508));
            uint at = min(listed, NOWHERE) * 48 + PROFILE_NUDGE;
            float3 body = 0.00100000005 * asfloat(profileBuf.Load3(at + 16));
            o.soak = wet;
            if (0.0 < body.x || 0.0 < body.y || 0.0 < body.z) {
                float3 curve = asfloat(profileBuf.Load3(at + 36));
                float k = -0.48089835 * mad(curve.z - curve.y, exp2(curve.x * max(log2(1.0 - wet), -MOST)), curve.y);
                float3 e = exp2(k * (1.0 / max(9.99999975e-05, body)));
                o.through = float3(Pass(e.x), Pass(e.y), Pass(e.z));
            }
        } else {
            if (model == 27)
                wet = 0.0666666701 * float((uint(255.0 * wet) >> 4) & 15);
            o.soak = saturate((1.0 - thickTex.Load(int3(cell, 0)).y) * wet);
            float depth = 0.200000003 * o.soak;
            if (0.0 < depth) {
                float d = saturate(o.soak + o.soak);
                o.through = Pass(exp2((1.0 / max(9.99999975e-05, depth)) * mad(d * d, 0.0913706869, -0.0961796716)));
            }
        }
    }
    o.through = 0.954929531 * o.through;
    return o;
}

[numthreads(8, 4, 1)]
void main(uint3 group : SV_GroupID, uint3 local : SV_GroupThreadID)
{
    uint slot = group.x + ud[1].z;
    bool checkered = gatherCb[31].z != 0;
    float4 view = asfloat(viewBuf.Load4(VIEW(68)));
    uint place = slot >> (checkered ? 2 : 3);
    place += ((uint(view.y) + 15) >> 4) * ((uint(view.x) + 15) >> 4);
    uint tile = asuint(tileBuf.Load(min(place, 134217727)).x);
    uint across = ((slot << 3) & 8) + local.x;
    uint down = (((checkered ? 2 : 6) & slot) << 1) + local.y;
    uint2 pixel;
    pixel.x = (tile & 65535) + across;
    pixel.y = (tile >> 16) + (checkered ? ((tile + across) & 1) + (down << 1) : down);
    float4 screen = Gather(1);
    float2 at = float2(pixel);
    if (screen.y + -1.0 < at.y || screen.x + -1.0 < at.x)
        return;
    bool shown = depthTex.Load(int3(pixel, 0)).x != 0.0;
    if (shown && sceneCb[157].w != 0 && sceneCb[157].z != 0)
        shown = holeTex.Load(int3(pixel >> 4, 0)).x == 0;
    if (!shown) {
        if (gatherCb[2].w == 0)
            plainOut[pixel] = float4(0.0, 0.0, 0.0, 0.0);
        else
            packedOut[pixel] = float4(0.0, 0.0, 0.0, 0.0);
        return;
    }

    Eye eye;
    eye.a = asfloat(viewBuf.Load4(VIEW(8)));
    eye.b = asfloat(viewBuf.Load4(VIEW(24)));
    eye.c = asfloat(viewBuf.Load3(VIEW(40)));
    float2 spot = view.xy * saturate((0.5 + at) * screen.zw);
    uint2 cell = uint2(spot);
    float stepX = view.z + view.z;
    float stepY = -(view.w + view.w);
    float3 ray = Ray(eye, mad(stepX, 0.5 + float(cell.x), -1.0), mad(stepY, 0.5 + float(cell.y), 1.0));
    float unit = eye.a.y + 1.0;
    float z = eye.a.x * (1.0 / (unit - DepthAt(cell)));
    float3 pos = float3(ray.x == 0.0 ? 0.0 : z * ray.x, ray.y == 0.0 ? 0.0 : z * ray.y, ray.z == 0.0 ? 0.0 : z * ray.z);
    float3 rel = pos - asfloat(cameraCb[12].xyz);
    float4 surface = surfaceTex.Load(int3(pixel, 0));
    float3 n = Direction(surface);
    float plane = mad(-pos.z, n.z, -mad(pos.x, n.x, pos.y * n.y));
    bool endless = isinf(z);
    float ahead = endless ? 0.0 : z;
    float rz = 1.0 / z;
    float rz1 = 1.0 / max(9.99999975e-06, z);

    uint noise = asuint(noiseBuf.Load((((pixel.y << 7) & 16256) | (pixel.x & 127)) | ((gatherCb[2].z << 14) & 114688)).x);
    float reach = Gather(6).z;
    uint3 lattice = frameBuf.Load3(FRAME(1796));
    float spacing = float(lattice.z);
    float2 jitter = reach * ((0.00390625 * (0.5 + float2(noise & 255, (noise >> 8) & 255))) * 2.0 + -1.0);
    uint2 other = uint2(spacing * jitter + spot);
    float3 ray1 = Ray(eye, mad(stepX, 0.5 + float(other.x), -1.0), mad(stepY, 0.5 + float(other.y), 1.0));
    float z1 = eye.a.x * (1.0 / (unit - DepthAt(other)));
    float3 pos1 = float3(ray1.x == 0.0 ? 0.0 : z1 * ray1.x, ray1.y == 0.0 ? 0.0 : z1 * ray1.y, ray1.z == 0.0 ? 0.0 : z1 * ray1.z);
    float off1 = endless ? 0.0 : abs(mad(pos1.x, n.x, mad(pos1.y, n.y, mad(pos1.z, n.z, plane)))) * rz;
    float2 want = mad(mad(exp2(-10000.0 * (off1 * off1)), 0.75, 0.25), jitter, spot * (1.0 / spacing));

    if (endless)
        plane = 0.0;
    int layers = int(gatherCb[31].y);
    int2 last = int2(lattice.xy) - 1;
    float2 extent = float2(lattice.xy);
    uint seed = asuint(0.00390625 * (0.5 + float((noise >> 16) & 255)));
    float sum = 0.0;
    float4 weight = 0.0;
    int4 index = -1;
    int chosen = -1;
    int nearest = -1;
    float nearness = 0.0;
    if (layers >= 1) {
        int2 low = int2(-0.5 + want);
        int2 p0 = clamp(low, 0, last);
        int2 p1 = clamp(low + 1, 0, last);
        uint corner = lattice.x * p0.y + p0.x;
        uint rise = lattice.x * (p1.y - p0.y);
        uint aside = p1.x - p0.x;
        uint storey = lattice.x * lattice.y;
        uint probe = corner;
        uint visit = 0;
        int layer = 0;
        [loop] while (true) {
            uint3 head = probeBuf.Load3(probe * 12 + PROBE_NUDGE);
            float zp = asfloat(head.y);
            bool more = false;
            if (!(0.0 > zp)) {
                float3 pn = mad(0.00784313772, float3(head.z & 255, (head.z >> 8) & 255, (head.z >> 16) & 255), -1.0);
                float2 uv = view.zw * (0.5 + float2(head.x & 8191, (head.x >> 13) & 8191));
                float3 rayp = Ray(eye, mad(uv.x, 2.0, -1.0), mad(uv.y, -2.0, 1.0));
                float2 apart = mad(extent, uv, -want);
                float k = rsqrt(mad(pn.z, pn.z, mad(pn.x, pn.x, pn.y * pn.y)));
                float3 at3 = Zero(zp, rayp);
                float off = abs(mad(at3.x, n.x, mad(at3.y, n.y, mad(at3.z, n.z, plane))));
                off = Zero(off, rz);
                float facing = max(0.0, mad(pn.z * k, n.z, mad(k * pn.x, n.x, (k * pn.y) * n.y)));
                float gap = abs(zp - ahead);
                float w = (facing * facing) * exp2(-2.88539004 * mad(apart.x, apart.x, apart.y * apart.y));
                w = Zero(w, exp2(-500000.0 * (off * off)));
                w = w * saturate(1.33333337 * -Zero(gap, rz1) + 1.0);
                float close = max(0.5, facing) * (1.0 / (gap + 1.0));
                nearest = close > nearness ? probe : nearest;
                nearness = max(close, nearness);
                if (0.0 < w) {
                    sum = w + sum;
                    uint h = ((probe + seed) & 16777215) * 12616645 + 1013904223;
                    h = (((h >> 12) ^ h) & 16777215) * 12616645 + 1289706101;
                    h = (((h >> 12) ^ h) & 16777215) * 12616645 + 1640531513;
                    float draw = 5.96046448e-08 * float(((h >> 12) ^ h) & 16777215);
                    chosen = draw < w * (1.0 / sum) ? probe : chosen;
                    bool b1 = weight.y < weight.x;
                    float least = b1 ? weight.y : weight.x;
                    bool b2 = weight.z < least;
                    least = b2 ? weight.z : least;
                    bool b3 = weight.w < least;
                    least = b3 ? weight.w : least;
                    if (exp2(log2(draw) * (1.0 / w)) > least) {
                        if (b3) { weight.w = w; index.w = probe; }
                        else if (b2) { weight.z = w; index.z = probe; }
                        else if (b1) { weight.y = w; index.y = probe; }
                        else { weight.x = w; index.x = probe; }
                    }
                }
                more = int(head.x) < 0;
            }
            layer++;
            if (more && layer < layers) {
                probe += storey;
                continue;
            }
            layer = 0;
            visit++;
            probe = corner + ((visit & 1) != 0 ? rise : 0) + ((visit & 2) != 0 ? aside : 0);
            if (visit >= 4) {
                if (visit == 6 || sum != 0.0)
                    break;
                int2 here = int2(want);
                float2 turn = (0.5 - want) + floor(want);
                int2 beside = here + int2(0.0 < turn) - int2(0.0 > turn);
                here = visit == 4 ? int2(beside.x, here.y) : int2(here.x, beside.y);
                here = clamp(here, 0, last);
                probe = lattice.x * here.y + here.x;
            }
        }
    }
    uint single = min(uint(chosen != -1 ? chosen : endless ? -1 : nearest), NOWHERE);

    float3 n1 = mad(normalTex.Load(int3(int2(pixel) + int2(1, 0), 0)).xyz, 2.0, -1.0);
    float3 n2 = mad(normalTex.Load(int3(int2(pixel) + int2(-1, 0), 0)).xyz, 2.0, -1.0);
    float3 n3 = mad(normalTex.Load(int3(int2(pixel) + int2(0, 1), 0)).xyz, 2.0, -1.0);
    float3 n4 = mad(normalTex.Load(int3(int2(pixel) + int2(0, -1), 0)).xyz, 2.0, -1.0);
    float3 n0 = mad(normalTex.Load(int3(int2(pixel), 0)).xyz, 2.0, -1.0);
    float w1 = 0.0 < mad(n.z, n1.z, mad(n.x, n1.x, Zero(n.y, n1.y))) ? 0.800000012 : 0.0;
    float w2 = 0.0 < mad(n.z, n2.z, mad(n.x, n2.x, Zero(n.y, n2.y))) ? 0.800000012 : 0.0;
    float w3 = 0.0 < mad(n.z, n3.z, mad(n.x, n3.x, Zero(n.y, n3.y))) ? 0.800000012 : 0.0;
    float w4 = 0.0 < mad(n.z, n4.z, mad(n.x, n4.x, Zero(n.y, n4.y))) ? 0.800000012 : 0.0;
    float share = 1.0 / (w4 + (w3 + (w2 + (w1 + 1.0))));
    float3 mean = mad(w4, n4, mad(w3, n3, mad(w2, n2, mad(w1, n1, n0))));
    mean = Zero(share, mean);
    float size = sqrt(mad(n0.z, n0.z, mad(n0.x, n0.x, n0.y * n0.y)));
    size = mad(w1, sqrt(mad(n1.z, n1.z, mad(n1.x, n1.x, n1.y * n1.y))), size);
    size = mad(w2, sqrt(mad(n2.z, n2.z, mad(n2.x, n2.x, n2.y * n2.y))), size);
    size = mad(w3, sqrt(mad(n3.z, n3.z, mad(n3.x, n3.x, n3.y * n3.y))), size);
    size = mad(w4, sqrt(mad(n4.z, n4.z, mad(n4.x, n4.x, n4.y * n4.y))), size);
    size = Zero(share, size);
    mean = Zero(rsqrt(mad(mean.z, mean.z, mad(mean.x, mean.x, mean.y * mean.y))), Zero(size, mean));
    float openness = sqrt(mad(mean.z, mean.z, mad(mean.x, mean.x, mean.y * mean.y)));

    uint kinds = kindTex.Load(int3(cell, 0)).y;
    bool foliage = ((kinds >> 3) & 1) != 0;
    float strength = Gather(13).w;
    Thin thin = Through(cell, kinds);
    if (thin.on)
        strength = mad(Gather(15).z - strength, saturate(thin.soak + thin.soak), strength);
    float3 bent = n;
    float seen = openness;
    float narrow = -1.0;
    if (1.0 > openness) {
        float4 cone = Gather(14);
        float grow = saturate((view.y * (0.0500000007 * asfloat(cameraCb[5].y))) * rz);
        seen = exp2(Zero(mad((foliage ? cone.y : Gather(31).w) - cone.x, grow, cone.x), log2(openness)));
        float keep = mad(strength, -1.0 + seen, 1.0);
        narrow = saturate(1.0 - keep);
        if (0.0 < keep) {
            float rs = 1.0 / seen;
            bent = mad(mad(rs, -mean, n), keep, Zero(rs, mean));
            bent = Zero(rsqrt(mad(bent.z, bent.z, mad(bent.x, bent.x, bent.y * bent.y))), bent);
        }
    }

    Basis lobe = Lobe(bent, narrow);
    float bright = 1.0;
    if (!(0.0 < weight.x)) {
        bright = asfloat(0x7F800000);
        weight.x = 1.0;
        index.x = single;
    }
    float whole = 0.0;
    float3 light = 0.0;
    float3 behind = 0.0;
    uint turns = 0;
    [loop] do {
        float3 c = Light(index.x, lobe);
        whole = weight.x + whole;
        light = mad(float3(bright < c.x ? sqrt(c.x) : c.x, bright < c.y ? sqrt(c.y) : c.y, bright < c.z ? sqrt(c.z) : c.z), weight.x, light);
        if (thin.on) {
            uint x = asuint(behindBuf.Load(index.x).x);
            behind = mad(exp2(float(int(x >> 27) - 24)) * weight.x, float3(x & 511, (x >> 9) & 511, (x >> 18) & 511), behind);
        }
        weight = float4(weight.yzw, 0.0);
        index.xyz = index.yzw;
    } while (++turns < 4 && 0.0 < weight.x);
    light = max(light * (1.0 / whole), 0.0);
    light = float3(bright < light.x ? light.x * light.x : light.x, bright < light.y ? light.y * light.y : light.y, bright < light.z ? light.z * light.z : light.z);
    float2 exposure = asfloat(exposureBuf.Load2(EXPOSURE(0)));
    light = exposure.x * (0.318309873 * light);
    if (thin.on)
        light = mad(exposure.x, (behind * (1.0 / whole)) * thin.through, light);

    float4 range = Gather(26);
    float nearFade = saturate(mad(z, range.x, range.y));
    float fade = mad(Gather(29).z, saturate(mad(z, range.z, range.w)) - nearFade, nearFade);
    if (foliage)
        light = mad(asfloat(frameBuf.Load3(FRAME(2016))), fade, light);
    float skyScale = asfloat(frameBuf.Load(FRAME(1860)));
    if (!(skyScale <= 0.0)) {
        float haze = exp2(asfloat(frameBuf.Load(FRAME(1868))) * max(log2(saturate(mad(rel.z, Gather(27).x, Gather(27).y))), -MOST));
        float4 dome = Scene(139);
        float3 sky = skyTex.SampleLevel(skySamp, mad(dome.zw, rel.xy, dome.xy), Scene(138).w * saturate(1.0 - haze)).xyz;
        float under = 0.100000001 - n.z;
        float lift = mad(saturate(1.0 - under), haze, saturate(under));
        sky = Zero(lift, Zero(asfloat(worldBuf.Load3(WORLD(1276))), mad(sky, Zero(skyScale, Zero(fade, seen)), Scene(180).yzw)));
        float4 rim = Scene(141);
        float edge = 1.0;
        if (rim.z != -1.0) {
            float2 d = rel.xy - rim.xy;
            float t = saturate(mad(rim.z, sqrt(mad(d.x, d.x, d.y * d.y)), -rim.w) * (1.0 / (1.0 - rim.w)));
            edge = mad(t * t, -2.0 * t + 3.0, 9.99999975e-05);
        }
        light = mad(sky, edge, light);
    }

    float2 origin = asfloat(worldBuf.Load2(WORLD(1772)));
    float3 slope = asfloat(worldBuf.Load3(WORLD(1756)));
    float ground = asfloat(worldBuf.Load(WORLD(1744)));
    float2 above = mad(slope.yz, rel.xy, origin);
    float height = heightTex.SampleLevel(clampSamp, above, 0.0).x;
    float cover = coverTex.SampleLevel(clampSamp, above, 0.0).x;
    float4 wet = asfloat(frameBuf.Load4(FRAME(1944)));
    float3 dry = asfloat(frameBuf.Load3(FRAME(1960)));
    float3 soaked = asfloat(frameBuf.Load3(FRAME(1972)));
    float level = asfloat(frameBuf.Load(FRAME(1988)));
    float under1 = mad(-wet.z, cover, mad(-(slope.x - ground), height, rel.z - ground) - level);
    float rw = 1.0 / wet.z;
    rw = isinf(rw) ? abs(rw) : rw;
    float depthIn = saturate(rw * under1);
    float amount = saturate(cover * wet.w);
    float3 tone = mad(soaked - dry, max(0.0, (1.0 - (foliage ? 1.0 : 0.0)) - saturate(mad(z, wet.x, wet.y))), dry);
    float3 tint = mad(mad(1.0 - tone, depthIn, -1.0 + tone), amount, 1.0);
    light = Zero(light, tint);
    if (gatherCb[2].w == 0) {
        plainOut[pixel] = float4(Zero(exposure.y, light), 0.0);
    } else {
        float3 c = min(max(Zero(exposure.y, light), 0.0), 65408.0);
        float e = asfloat(2139095040 & (125845504 + asuint(max(max(max(1.52587891e-05, c.x), c.y), c.z))));
        uint bits = ((asuint(e + c.z) << 18 | ((asuint(e) << 4) + 268435456)) | asuint(e + c.y) << 9) | (511 & asuint(e + c.x));
        packedOut[pixel] = asfloat(bits).xxxx;
    }

    float hidden = max(log2(mad(-0.00392156886, float(asuint(openBuf.Load(single).y)), 1.0)), -MOST);
    float cosine = saturate(1.17647052 * mad(Zero(bent.z, openness), n.z, mad(Zero(bent.x, openness), n.x, Zero(Zero(bent.y, openness), n.y))));
    openOut[pixel] = float4(asfloat((uint(15.0 * exp2(Gather(8).x * hidden)) | (sum == 0.0 ? 128 : 0)) | uint(7.0 * cosine) << 4), 0.0, 0.0, 0.0);

    uint marks = markTex.Load(int3(pixel, 0)).y;
    float3 toward = ray * rsqrt(mad(ray.z, ray.z, mad(ray.x, ray.x, ray.y * ray.y)));
    float2 texel = float2((single << 3) & 2040, (single >> 5) & 134217720);
    if ((marks & 4) == 0) {
        coatOut[pixel] = float4(0.0, 0.0, 0.0, 0.0);
    } else {
        float4 coat = coatTex.Load(int3(pixel, 0));
        float3 m = Direction(coat);
        float turn = -(mad(toward.z, m.z, mad(toward.x, m.x, toward.y * m.y)) * 2.0);
        float3 c = Gloss(single, texel, mad(m, turn, toward), max(0.00100000005, coat.w * coat.w));
        float x = min(10.0, 0.0199999996 * z);
        float up = exp2(1.44269502 * x);
        float dn = exp2(mad(-1.44269502, x, 0.0));
        float th = saturate((up - dn) * (1.0 / (up + dn)));
        float2 fresnel = Gather(14).zw;
        if (thin.on && (kinds & 7) == 3)
            fresnel = Gather(15).xy;
        float power = max(fresnel.x, fresnel.y * (th * th));
        coatOut[pixel] = float4(Zero(exp2(Zero(max(log2(cosine), -MOST), power)), c), 0.0);
    }
    if ((marks & 8) != 0) {
        float rough = 0.00787401572 * float(127 & uint(255.0 * surface.w));
        float turn = -(mad(toward.z, n.z, mad(toward.x, n.x, toward.y * n.y)) * 2.0);
        glossOut[pixel] = float4(Gloss(single, texel, mad(turn, n, toward), max(0.00100000005, rough * rough)), 0.0);
    }
    if (((pixel.x | pixel.y) & 1) == 0) {
        uint2 head = probeBuf.Load2(single * 12 + PROBE_NUDGE);
        uint far = asuint(distanceBuf.Load(single).x);
        float most = Scene(172).w;
        float2 there = float2(mad(stepX, 0.5 + float(head.x & 8191), -1.0), mad(stepY, 0.5 + float((head.x >> 13) & 8191), 1.0));
        float d = mad(-mad(eye.c.x, there.x, mad(there.y, eye.c.y, eye.c.z)), asfloat(head.y), pos.z);
        d = mad(most, saturate(0.0158730168 * float(far & 63)), d);
        uint bits = (uint(31.0 * saturate(0.0322580636 * float((far >> 6) & 31))) << 6 | uint(63.0 * saturate(d * (1.0 / most)))) | uint(31.0 * saturate(0.0322580636 * float((far >> 11) & 31))) << 11;
        distanceOut[(pixel + 1) >> 1] = asfloat(bits).xxxx;
    }
}
