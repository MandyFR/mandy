// What the window shows (src/render/screen.rs): the engine's picture, and its interface over it.
//
//   dxc -T vs_6_6 -E corner -Fo screen_corner.dxil screen.hlsl
//   dxc -T ps_6_6 -E texel -Fo screen_texel.dxil screen.hlsl
//   dxc -T ps_6_6 -E pane -Fo screen_pane.dxil screen.hlsl
//
// The interface has a size of its own, and its colours are multiplied by how much they cover. On a screen in HDR the engine makes its picture for
// that (PQ, BT.2020), but not its interface: that is brought there, its white as bright as `white` says (nits).
cbuffer C : register(b0) {
    // Of `what`: the lowest byte is what there is to do, the rest `shines`.
    uint under, over, what;
    float white;
    float2 size;
    // What the light of the picture is multiplied by; 1: it stays as it is.
    float times;
    // How the interface lies on the picture (`Wanted::places` in src/render/laid.rs): how much of its width it takes, in the middle; how large the
    // radar is, 0: it stays where it is; where the radar's left end is.
    float fit, radar, edge;
    // Where the picture begins on the buffer (src/render/canvas.rs); `size` is how large it is there, and black is around it.
    float2 origin;
    // How many of the picture's texels go into a pixel across.
    float by_across;
    // How much of the height is black, from above and from below, in 65535ths: beside the interface (the lower half), and from edge to edge under it
    // (the upper half: a cutscene's bars, where the window has them).
    uint blacks;
    // How much lighter its dark parts get, as `lifted` has it (origin: NOTICE.md).
    float lift;
    // As `by_across`, down: another number where the window stretches its buffers (`Canvas::within`).
    float by_down;
    // What its red, green and blue are multiplied by besides, for how warm it is (`Wanted::tint`); 1 each: they stay as they are.
    float3 tint;
};
SamplerState stretch : register(s0);

static const float2 texels = float2(by_across, by_down);
static const float beside = (blacks & 0xffff) / 65535.0, bars = (blacks >> 16) / 65535.0;
static const uint COVERED = 1, UNDER_IS_PLAIN = 2, OVER_IS_PLAIN = 4;
// On a screen in HDR, for an interface that is added to the picture as light: how bright its white is (nits). 0: the colours the screen gets are mixed.
static const float shines = (what >> 8) / 16.0;

float4 corner(uint i : SV_VertexID) : SV_Position {
    return float4(float2(i & 1, i >> 1) * 4.0 - 1.0, 0.0, 1.0);
}

float3 pq(float3 nits) {
    float3 p = pow(saturate(nits / 10000.0), 0.1593017578125);
    return pow((0.8359375 + 18.8515625 * p) / (1.0 + 18.6875 * p), 78.84375);
}

float3 nits_of(float3 c) {
    float3 p = pow(saturate(c), 1.0 / 78.84375);
    return 10000.0 * pow(max(p - 0.8359375, 0.0) / (18.8515625 - 18.6875 * p), 1.0 / 0.1593017578125);
}

// BT.709 to BT.2020.
float3 widened(float3 l) {
    return float3(
        dot(l, float3(0.6274039, 0.3292830, 0.0433131)),
        dot(l, float3(0.0690973, 0.9195404, 0.0113623)),
        dot(l, float3(0.0163914, 0.0880133, 0.8955953)));
}

float4 brought(float4 c, float white) {
    float covers = saturate(c.a);
    float3 l = pow(saturate(c.rgb / max(covers, 1e-4)), 2.2);
    return float4(pq(widened(l) * white) * covers, covers);
}

// The radar and what belongs to it lie in this corner of the interface: left of the one, below the other.
// It is widest in a car: a player's picture has its map end at 0.233, and the signs on its frame at 0.242 and from 0.752 down.
static const float2 CORNER = float2(0.25, 0.74);

bool in_corner(float2 p) {
    return p.x >= 0.0 && p.x < CORNER.x && p.y > CORNER.y;
}

// The interface at a place of the picture (0 to 1).
float4 interface_at(Texture2D<float4> laid, float2 p) {
    float2 own = p;
    if (fit != 1.0)
        own.x = (p.x - (1.0 - fit) * 0.5) / fit;
    float4 c = own.x < 0.0 || own.x > 1.0 ? 0.0 : laid.SampleLevel(stretch, own, 0.0);
    if (radar > 0.0) {
        if (in_corner(own))
            c = 0.0;
        float2 by = 1.0 / float2(fit * radar, radar);
        float2 from = float2((p.x - edge) * by.x, 1.0 - (1.0 - p.y) * by.y);
        if (in_corner(from)) {
            // (Smaller than it was drawn: a texel for each quarter of the pixel.)
            float2 q = 0.25 * by / size;
            float4 r = laid.SampleLevel(stretch, from + q, 0.0) + laid.SampleLevel(stretch, from - q, 0.0)
                + laid.SampleLevel(stretch, from + float2(q.x, -q.y), 0.0) + laid.SampleLevel(stretch, from + float2(-q.x, q.y), 0.0);
            r *= 0.25;
            c = r + c * (1.0 - r.a);
        }
    }
    return c;
}

// What is on the picture under a pixel that takes several of its texels: their mean, each as much as is under the pixel, as light.
float3 mean(Texture2D<float4> picture, float2 p, bool bright) {
    float2 first = (p - 0.5) * texels, last = first + texels;
    float2 most = size * texels - 1.0;
    float3 sum = 0.0;
    float parts = 0.0;
    for (float y = floor(first.y); y < last.y; y++) {
        for (float x = floor(first.x); x < last.x; x++) {
            float2 t = float2(x, y);
            float2 there = min(last, t + 1.0) - max(first, t);
            float part = max(there.x, 0.0) * max(there.y, 0.0);
            float3 c = picture.Load(int3(clamp(t, 0.0, most), 0)).rgb;
            sum += part * (bright ? nits_of(c) : pow(max(c, 0.0), 2.2));
            parts += part;
        }
    }
    sum /= max(parts, 1e-6);
    return bright ? pq(sum) : pow(sum, 1.0 / 2.2);
}

// The engine's picture under a pixel of the part of the buffer it lies on, as the screen takes its colours.
float4 picture_at(float2 at) {
    Texture2D<float4> picture = ResourceDescriptorHeap[under];
    float4 c = float4(all(texels == 1.0) ? picture.Load(int3(at, 0)).rgb : mean(picture, at, white > 0.0 && !(what & UNDER_IS_PLAIN)), 1.0);
    if (what & UNDER_IS_PLAIN)
        c = brought(c, white);
    return c;
}

// The dark parts of the picture, lighter. On a screen in HDR their light is multiplied: by up to four times below half a nit and by less and less up to
// `LIT` nits, from where on the picture stays to the bit. So black stays black, and colours keep their hue.
static const float LIT = 40.0;

float3 lifted(float3 c) {
    if (lift > 0.0 && white > 0.0) {
        float3 nits = nits_of(c);
        float y = dot(nits, float3(0.2627, 0.6780, 0.0593));
        if (y > 0.0 && y < LIT)
            c = pq(nits * (1.0 + 10.0 * lift * (1.0 - smoothstep(-1.0, log2(LIT), log2(y)))));
    } else if (lift > 0.0) {
        float dark = saturate(1.0 - 2.0 * max(c.r, max(c.g, c.b)));
        c += lift * dark * dark;
    }
    return c;
}

// The interface over the picture's colour there, if there is one, and a cutscene's bars between the two.
float4 with_interface(float3 c, float2 at) {
    float deep = min(at.y, size.y - at.y);
    if (deep < bars * size.y)
        c = 0.0;
    if (what & COVERED) {
        Texture2D<float4> laid = ResourceDescriptorHeap[over];
        // (Two pixels of the black are under the interface's edge.)
        if (abs(at.x / size.x - 0.5) * 2.0 > fit - 4.0 / size.x && deep < beside * size.y)
            c = 0.0;
        float4 i = interface_at(laid, at / size);
        if (shines > 0.0) {
            // (As the engine does it in its own picture. Where there is nothing of it the picture stays to the bit. origin: NOTICE.md)
            if (any(i != 0.0))
                c = pq(widened(pow(saturate(i.rgb), 2.2)) * shines + (1.0 - pow(saturate(i.a), 0.65)) * nits_of(c));
            return float4(c, 1.0);
        }
        if (what & OVER_IS_PLAIN)
            i = brought(i, white);
        c = c * (1.0 - i.a) + i.rgb;
    }
    return float4(c, 1.0);
}

float4 texel(float4 pixel : SV_Position) : SV_Target {
    float2 at = pixel.xy - origin;
    if (any(at < 0.0) || any(at >= size))
        return float4(0.0, 0.0, 0.0, 1.0);
    float4 c = picture_at(at);
    float3 more = times * tint;
    if (any(more != 1.0))
        c.rgb = white > 0.0 ? pq(nits_of(c.rgb) * more) : pow(saturate(pow(max(c.rgb, 0.0), 2.2) * more), 1.0 / 2.2);
    return with_interface(lifted(c.rgb), at);
}

// A panel of ours over it, texel for texel: from where it begins on, row by row, blue in the lowest byte.
//
// This runs for pixels beside the panel as well: they are drawn four at a time, and at its edge some of the four lie outside. Nobody sees what
// comes of them, but they read too, and the card does not know how long the buffer is.
cbuffer P : register(b0) {
    uint2 begins, extent;
    float nits;
    // The sheet is one texel, the colour of all of the panel.
    uint one;
    // How solid all of it is, 1: as it was painted.
    float solid;
};
ByteAddressBuffer sheet : register(t0);

float4 pane(float4 at : SV_Position) : SV_Target {
    uint2 p = min(uint2(at.xy) - begins, extent - 1);
    uint c = sheet.Load(one ? 0 : 4 * (p.y * extent.x + p.x));
    float4 t = float4(c >> 16 & 255, c >> 8 & 255, c & 255, c >> 24) / 255.0;
    return (nits > 0.0 ? brought(t, nits) : t) * solid;
}
