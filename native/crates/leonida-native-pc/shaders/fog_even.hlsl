// Evens out the pattern of the engine's fog and smoke (src/render/smooth/fog.rs). (Origin: NOTICE.md.)
//
// The engine traces one point in four of its fog in a frame and takes the others from the frames before. Where the light in it moves, new and old
// differ in a pattern that comes again every four points. Five points in a row with these shares have it no more. Run twice: along a row, then
// down a column. A point far before or behind counts for nothing, so the edges of what stands in the fog stay.
//
// Without a direction (`along` is nought) every point stays what it is, but for what `around` does to it.
cbuffer Constants : register(b0) {
    int2 along;
    // Not nought: a point is no brighter or darker than all those so far around it that are about as far away, for lone dots that some cards make.
    int around;
};
Texture2D<uint> light : register(t0);
Texture2D<float4> clear : register(t1);
Texture2D<float> depths : register(t2);
RWTexture2D<uint> light_out : register(u0);
RWTexture2D<float4> clear_out : register(u1);

static const float SHARES[5] = { 0.125, 0.25, 0.25, 0.25, 0.125 };
// How far a point may be before or behind, as a part of how far away it is, and at least (metres).
static const float FURTHER = 0.1;
static const float LEAST = 0.05;
// So far away it is the sky, wherever it is.
static const float SKY = 1e4;

// R9G9B9E5, as the engine has it.
float3 unpacked(uint p) {
    return float3((uint3(p, p >> 9, p >> 18)) & 511u) * asfloat(((p >> 27) + 103u) << 23);
}

uint packed(float3 c) {
    c = clamp(c, 0.0, 65408.0);
    float peak = max(asfloat(0x37800000u), max(c.r, max(c.g, c.b)));
    uint bias = (asuint(peak) + 0x07804000u) & 0x7f800000u;
    precise float3 mantissa = c + asfloat(bias);
    uint3 m = asuint(mantissa) & 511u;
    return m.r | (m.g << 9) | (m.b << 18) | ((bias << 4) + 0x10000000u);
}

// Whether two things are about as far away. (One whose distance is no number is like nothing, not like the sky either. That is asked by its bits: a
// compiler may suppose that there is no such number.)
bool alike(float there, float depth) {
    if (max(asuint(there) & 0x7fffffffu, asuint(depth) & 0x7fffffffu) > 0x7f800000u) return false;
    return abs(there - depth) < max(depth * FURTHER, LEAST) || (there > SKY && depth > SKY);
}

// What is at a point, held to those around it if that is asked for. (Those that are far before or behind it say nothing of it: a dot on a wall would
// stay as bright as the fog behind, and something small before the fog would get that.)
void at(int2 p, int2 last, out float3 lit, out float3 through) {
    lit = unpacked(light[p]);
    through = clear[p].rgb;
    if (around == 0) return;
    float depth = depths[p];
    float3 least = 65504.0, most = 0.0, thinnest = 1.0, clearest = 0.0, brightest = -1.0;
    for (int y = -1; y <= 1; ++y) {
        for (int x = -1; x <= 1; ++x) {
            int2 q = p + int2(x, y) * around;
            // (Not the nearest at the edge instead: that may be the dot itself.)
            if ((x == 0 && y == 0) || any(q < 0) || any(q > last)) continue;
            float3 l = unpacked(light[q]);
            brightest = max(brightest, l);
            if (!alike(depths[q], depth)) continue;
            float3 c = clear[q].rgb;
            least = min(least, l);
            most = max(most, l);
            thinnest = min(thinnest, c);
            clearest = max(clearest, c);
        }
    }
    // None of them is, as with something small: it is only no brighter than the brightest around it, whatever that is.
    if (any(least > most)) {
        if (brightest.r >= 0.0) lit = min(lit, brightest);
        return;
    }
    lit = clamp(lit, least, most);
    through = clamp(through, thinnest, clearest);
}

[numthreads(8, 8, 1)]
void main(uint2 id : SV_DispatchThreadID) {
    uint2 size;
    light.GetDimensions(size.x, size.y);
    if (any(id >= size)) return;
    int2 q = int2(id), last = int2(size) - 1;
    float depth = depths[q];
    float4 own = clear[q];
    if (all(along == 0)) {
        float3 l, c;
        at(q, last, l, c);
        light_out[q] = packed(l);
        clear_out[q] = float4(c, own.a);
        return;
    }
    float3 lit = 0.0, through = 0.0;
    float total = 0.0;
    [unroll] for (int i = -2; i <= 2; ++i) {
        int2 p = clamp(q + along * i, int2(0, 0), last);
        if (i != 0 && !alike(depths[p], depth)) continue;
        float3 l, c;
        at(p, last, l, c);
        lit += SHARES[i + 2] * l;
        through += SHARES[i + 2] * c;
        total += SHARES[i + 2];
    }
    light_out[q] = packed(lit / total);
    // (The last number says how sure the engine is of a point, and is its own.)
    clear_out[q] = float4(through / total, own.a);
}
