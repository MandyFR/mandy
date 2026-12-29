// sound_rays.hlsli - put ahead of a replacement that traces, for the builds a Radeon takes (`exact/`, made by
// apps/leonida/build.rs): a ray whose origin or direction has an infinity or a NaN in it, or that goes nowhere, meets
// nothing, and the card is given one that is sound in its place. The title traces some where it sorts its reflections'
// rays, and Radeon cards were lost there at times, by reports of other ports. The translated programs do likewise
// (`LEONIDA_RAY_SOUND`). No source includes it.
// Adapted: see native/NOTICE.md.

// Told by the bits: a compiler may take a float to be a number. A direction so small that a card may take it for zero
// goes nowhere too.
bool ray_is_sound(RayDesc ray)
{
    uint3 origin = asuint(ray.Origin) & 0x7FFFFFFFu;
    uint3 direction = asuint(ray.Direction) & 0x7FFFFFFFu;
    return all(origin < 0x7F800000u) && all(direction < 0x7F800000u) && any(direction >= 0x00800000u);
}

RayDesc sound_ray(RayDesc ray)
{
    if (!ray_is_sound(ray))
    {
        ray.Origin = 0.0f;
        ray.Direction = float3(0.0f, 0.0f, 1.0f);
    }
    return ray;
}

// (No instance is of mask 0. A macro is not taken again inside itself, so this is the query's own method.)
#define TraceRayInline(structure, flags, mask, ray) \
    TraceRayInline(structure, flags, ray_is_sound(ray) ? uint(mask) : 0u, sound_ray(ray))
