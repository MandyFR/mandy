// Takes lone dots, which one kind of card makes, out of the fog in the picture the engine has just traced (src/render/smooth/dots.rs). (Origin: NOTICE.md.)
//
//   dxc -T cs_6_0 -E main -Gis -Fo fog_dots.dxil fog_dots.hlsl
//
// The engine traces its fog in tiles of 8 by 4 points, and there one of the first points of a tile comes out far too blue: the third of them was seen, and a card
// may take four in a row together or two by two. What comes next spreads every point over those around it and keeps a part for the next frame, and then a dot
// looks like a light. Here it still has an edge, and one knows where to look: nothing but the first four by two points of a tile is ever written.
//
// A dot is many times as blue, by its green, as every one of the 16 points around those eight. It gets the light, and what is seen through it, of the one of
// them that is as far away as itself. What goes on beyond the eight is among those around them, and stays to the bit: a beam, or light that fades out. (Red is
// not asked for: in the one picture there is of them most dots are redder than what is beside them too. So all that has hardly any green goes, pink as well.)
#define RS "RootConstants(num32BitConstants=1, b0), DescriptorTable(SRV(t0, flags=DESCRIPTORS_VOLATILE|DATA_VOLATILE))," \
           "DescriptorTable(UAV(u0, flags=DESCRIPTORS_VOLATILE)), DescriptorTable(UAV(u1, flags=DESCRIPTORS_VOLATILE))"
cbuffer Constants : register(b0) {
    // Not nought: the second number of `depths` says how far away a point is, else the first.
    uint second;
};
Texture2D<float4> depths : register(t0);
// (In place: what is read of other points is never one of those that are written.)
RWTexture2D<float4> light : register(u0);
RWTexture2D<float4> clear : register(u1);

// The dots seen are hundreds of times too blue. The sun and the sky do not make one point eight times as blue as all those around it.
static const float TIMES = 8.0;
// So far away it is the sky, wherever it is.
static const float SKY = 1e7;

// (By its bits: a compiler may suppose that there is no such number.)
bool is_number(float v) {
    return (asuint(v) & 0x7fffffffu) <= 0x7f800000u;
}

// Light that has an end.
bool is_lit(float3 c) {
    return all((asuint(c) & 0x7fffffffu) < 0x7f800000u);
}

float far(int2 p) {
    float2 d = depths[p].xy;
    return second != 0 ? d.y : d.x;
}

// How blue light is, by its green. (Black is 1.)
float hue(float3 c) {
    return (c.b + 1e-4) / (c.g + 1e-4);
}

[RootSignature(RS)]
[numthreads(4, 2, 1)]
void main(uint2 tile : SV_GroupID, uint2 lane : SV_GroupThreadID) {
    uint2 size;
    light.GetDimensions(size.x, size.y);
    int2 first = int2(tile) * int2(8, 4), p = first + int2(lane), from = p;
    // (Where there is no distance nothing was traced.)
    if (any(p >= int2(size)) || !is_number(far(p))) return;
    float own = min(far(p), SKY), bluest = 0.0, off = 1e9, beside = 1e9;
    for (int y = -1; y <= 2; ++y) {
        for (int x = -1; x <= 4; ++x) {
            int2 q = first + int2(x, y);
            if ((x >= 0 && x < 4 && y >= 0 && y < 2) || any(q < 0) || any(q >= int2(size)) || !is_number(far(q))) continue;
            float3 lit = light[q].rgb;
            if (!is_lit(lit)) continue;
            bluest = max(bluest, hue(lit));
            // The one that is about as far away, and of several the nearest.
            float apart = abs(min(far(q), SKY) - own);
            float2 way = float2(q - p);
            if (apart < off || (apart == off && dot(way, way) < beside)) {
                off = apart;
                beside = dot(way, way);
                from = q;
            }
        }
    }
    float3 lit = light[p].rgb;
    // (Light that is no number or has no end does not stay either.)
    if (all(from == p) || (is_lit(lit) && hue(lit) <= TIMES * bluest)) return;
    light[p] = light[from];
    clear[p] = clear[from];
}
