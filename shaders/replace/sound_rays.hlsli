// sound_rays.hlsli - put ahead of a replacement that traces, for the builds a Radeon takes (`exact/`) and those an Intel card takes,
// and a Radeon under Wine (`sound-rays/`; all made by apps/leonida/build.rs): a ray whose origin or direction has an infinity or
// a NaN in it, or that goes nowhere, meets nothing, and the card is given one that is sound in its place. The title traces some
// where it sorts its reflections' rays, and Radeon cards were lost there at times, by reports of other ports; Direct3D does not
// say what a card is to do with one. The translated programs do likewise (`LEONIDA_RAY_SOUND`). No source includes this file.
// Adapted: see native/NOTICE.md.
//
// The console meets nothing with one either, by its ray instruction as `crates/leonida-shader/src/bvh.rs` has it: behind an
// instance's matrix every edge of a triangle is no number. (But for a direction all of whose numbers are denormal, if the
// console keeps those: then what it meets is more than a million units away.)

#ifdef SOUND_ENDS
// For builds whose floats are fast, where a compiler may take it that no number is none: there the ends are told by the bits
// too, which the sources ask by `<`. Of the rest it asks what the form below asks, in fewer steps.

// (-0 is 0. What is below 0, or no number, comes behind infinity.)
uint end_bits(float end)
{
    uint bits = asuint(end);
    return bits == 0x80000000u ? 0u : bits;
}

// (A ray that begins before its place begins at it, at 0 and not at -0. The sources see to that themselves as a rule, by `max(near, 0.0f)`:
// for -0 a card may give back either; Windows' software card gave -0 for the two the other way round. -0 to -infinity.)
uint near_bits(float end)
{
    uint bits = asuint(end);
    return bits - 0x80000000u <= 0x7F800000u ? 0u : bits;
}

bool ends_are_sound(RayDesc ray)
{
    uint last = end_bits(ray.TMax);
    return near_bits(ray.TMin) <= last && last <= 0x7F800000u;
}

bool ray_is_sound(RayDesc ray)
{
    uint3 place = asuint(ray.Origin) & 0x7FFFFFFFu;
    uint3 way = asuint(ray.Direction) & 0x7FFFFFFFu;
    uint longest = max(max(way.x, way.y), way.z);
    uint largest = max(max(max(place.x, place.y), place.z), longest);
    return largest < 0x7F800000u && longest >= 0x00800000u && ends_are_sound(ray);
}

// (Ends that are sound stay: a program may read the far one of a ray that met nothing.)
RayDesc sound_ray(RayDesc ray)
{
    if (!ray_is_sound(ray))
    {
        ray.Origin = 0.0f;
        ray.Direction = float3(0.0f, 0.0f, 1.0f);
    }
    if (!ends_are_sound(ray))
    {
        ray.TMin = 0.0f;
        ray.TMax = 0.0f;
    }
    if (asuint(ray.TMin) - 0x80000000u <= 0x7F800000u) // -0 and below: from -0 an RTX 3090 meets nothing
        ray.TMin = 0.0f;
    return ray;
}
#else
// The Radeons' builds have no fast floats, so what the sources ask of the ends holds there. (Another word in the code of this
// part, and every one of them makes its programs again.)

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
#endif

// (No instance is of mask 0. A macro is not taken again inside itself, so this is the query's own method.)
#define TraceRayInline(structure, flags, mask, ray) \
    TraceRayInline(structure, flags, ray_is_sound(ray) ? uint(mask) : 0u, sound_ray(ray))
