// common.hlsl - what the passes for the raw reflections share (crate::rr::raw::passes): their bindings, the title's
// packed light, and which view of the title's a dispatch was for.

#define ROOT "RootConstants(num32BitConstants=16, b0), DescriptorTable(SRV(t0, numDescriptors=6), UAV(u0, numDescriptors=5))"

// The constants the title's own program had bound: the frame's, and the two exposures.
ByteAddressBuffer t_frame : register(t4);
ByteAddressBuffer t_exposures : register(t5);

// Whether the title's program was run for a view of `size` pixels: the frame's constants have the size of each layer's
// `screen_at` bytes in. (A mirror's or a portrait's is another's.)
bool of_the_scene(uint2 size, uint screen_at)
{
    return all(abs(asfloat(t_frame.Load2(screen_at)) - float2(size)) <= 1.0);
}

// How the title keeps the light it gathers, which its own programs ask the same word for: packed in 32 bits in one
// texture, or as it is in another.
bool keeps_it_packed()
{
    return t_frame.Load(0x2a0) != 0u;
}
// Which of the two are bound here.
#define PACKED 1u
#define PLAIN 2u

// The largest half: what is given for a ray that found nothing.
static const float FAR = 65504.0;

// A sample's light: none where it is no number or below 0. An infinite one is a very bright one and stays the brightest
// there is; taken for none, it was a black spot in the middle of a bright reflection.
float3 light_of(float3 kept)
{
    return min(max(kept, 0.0), FAR);
}

// The title's light in 32 bits: nine of each colour and a shared exponent, as its own programs round it.
uint packed_light(float3 light)
{
    // (`>` and not max(): what is no number goes to 0.)
    light = float3(light.r > 0.0 ? min(light.r, 65408.0) : 0.0,
                   light.g > 0.0 ? min(light.g, 65408.0) : 0.0,
                   light.b > 0.0 ? min(light.b, 65408.0) : 0.0);
    float most = max(asfloat(0x37800000u), max(light.r, max(light.g, light.b)));
    // A power of two so far above the brightest that adding it leaves the nine bits at the end of the sum.
    uint above = (asuint(most) + 0x07804000u) & 0x7f800000u;
    precise float3 sum = light + asfloat(above);
    uint3 nine = asuint(sum) & 511u;
    return nine.r | (nine.g << 9u) | (nine.b << 18u) | ((above << 4u) + 0x10000000u);
}

// How far a ray went, by what the title keeps: zero where there was none, and for one that found nothing -1 as the ray
// left it or 10000 behind the title's own filter, which turns the sign of the others for reasons of its own.
float ray_went(float kept)
{
    float went = kept == -1.0 || abs(kept) >= 9999.0 ? FAR : abs(kept);
    return isfinite(kept) ? went : 0.0;
}
