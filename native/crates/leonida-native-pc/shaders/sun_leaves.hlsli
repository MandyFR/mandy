// Stands in the place of `sun_uv_alpha.hlsli`, the test that cuts leaves out of their cards in the sun's ray traced shadows, in the forms of
// `LEONIDA_NATIVE_SUN_LEAVES` (`render/renewed.rs`). `build.rs` compiles the pack's sources with this file where they include that one.
//
// For every leaf a ray touches that test opens three views by numbers out of the material's record: the numbers of the corners and the corners, as raw
// buffers, and the leaf's texture. The title takes such a leaf as solid there and opens none of them. The numbers are held below the end of the title's
// places, but a place may show another kind of view than it is read as. (That it does in play is not shown.)
#ifdef SUN_LEAVES_SOLID
// As the title: a leaf is its whole card, and nothing is opened for it.
#include "view_heap_layout.hlsli"

bool sun_uv_alpha_passes(ByteAddressBuffer records, uint shift, uint record,
                         uint primitive, float2 bary, float radius, SamplerState samp)
{
    return true;
}
#endif

#ifdef SUN_LEAVES_CHECKED
// The list of strides is asked first. It has one for every place that shows a buffer and nothing for every other, be it a texture, constants or a view of
// nothing: so it tells a buffer from all else, and no more than that. Where a place is not what it is read as, the leaf is solid.
#define sun_uv_alpha_passes sun_uv_alpha_asked
#include "sun_uv_alpha.hlsli"
#undef sun_uv_alpha_passes

bool sun_uv_alpha_passes(ByteAddressBuffer records, uint shift, uint record,
                         uint primitive, float2 bary, float radius, SamplerState samp)
{
    // (The test's own first question: a record it would not read is not read here.)
    uint record_bytes;
    records.GetDimensions(record_bytes);
    if ((shift & ~12u) != 0u || record_bytes < shift + 88u || record > record_bytes - shift - 88u)
        return true;

    uint2 buffers = records.Load2(shift + record + 12u) & 0x07ffffffu;
    uint leaf = records.Load(shift + record + 52u) & 0x07ffffffu;
    if (any(buffers >= TITLE_LIMIT) || leaf >= TITLE_LIMIT)
        return true;
    if (view_strides.Load(buffers.x * 4u) == 0u || view_strides.Load(buffers.y * 4u) == 0u || view_strides.Load(leaf * 4u) != 0u)
        return true;
    return sun_uv_alpha_asked(records, shift, record, primitive, bary, radius, samp);
}
#endif
