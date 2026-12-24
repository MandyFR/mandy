// 34fb51b8a0312e82, compute: Temporal GI reprojection & accumulation (diffuse, specular, translucent, half-res RGB565).
// Runs every frame in 23/24 windows (0.207 ms avg / 0.318 ms max).
//
// Promoted bindings: ud[1].w carries raw view biases. The .cbvs, .srvs,
// .tsrvs and .tuavs sidecars declare the registers used below.
//
// Optimizations vs translated DXIL (2,110 IR insts, 83 raw loads, 155 selects, 98 branches):
// - Native [WaveSize(32)] [numthreads(8, 8, 1)]: two 8x4 waves per host group (see "Group shape").
// - Four bilateral taps share a depth/class test before either normal gather.
// - Skips 5 history/AO texture gathers + HDR blend when disoccluded (wSum <= 0).
// - Replaces branchy gather/shift/surface-class logic with branchless select+dot4.
// - Eliminates redundant CBV/raw/texture re-loads (cbMain+32 4x->1x, cbMain+256 5x->1x,
//   prevExp 3x->1x, cbTonemap+672 3x->1x, expLut/cbTonemap+144 2x->1x).
// - Unifies early-clear path and lazily skips view-ray alignment math unless specular/translucent blends.
//
// Delay exposure and history reads until their consumers. The current view-relative position
// feeds both reprojection and view alignment, so the camera basis is read just once.
// Keep the compress/expand round trip whenever the diffuse blend ran, even at zero weight.
//
// NaN/Inf guards (history written here is fed back every frame, so one non-finite texel persists and
// spreads into GI, specular and bloom):
// - tonemap_fwd / tonemap_inv floor their denominators at 1e-4 (tonemap_inv's 1 - s * luma reaches 0 for
//   bright history and returned +Inf).
// - Current inputs with a non-finite channel are taken as 0; a non-finite history sample falls back to
//   the current value before the lerp (lerp(cur, NaN, 0) is NaN).
// - Every radiance store is finite and in [0, 65504] (a non-finite texel is written as 0). Finite in-range
//   results are bit-identical.
//
// Group shape. The console group is 8x4 (one wave), and the host dispatches one group per console group
// (crates/leonida-gpu/src/draw.rs `groups_of`, from the console's size). Ada (SM 8.9) keeps at most 24
// resident thread groups per SM, so one-wave groups cap the SM at 24 of its 48 warps whatever the
// register count. Each host group here is 8x8 (two waves, each the same 8x4 footprint a console group
// had), and a pixel is SV_DispatchThreadID.xy as before, so host group (x, y) does the work of console
// groups (x, 2y) and (x, 2y + 1). The tile mask is uniform across that footprint (no group-shared
// memory or implicit derivatives) and every output it writes is its own pixel's (or, for even pixels,
// its half-res pixel's), so each pixel is computed by one thread exactly as before. Host groups with
// 8y >= 4 * (console groups in y) see only rows past the screen and return at the bounds test below:
// the program has no group base, runs once a frame (LEONIDA_CARD_TIMES: 1.0 dispatch a frame) and its
// full-screen outputs are read whole, so its one dispatch covers the screen (at 2160 rows, 540 console
// groups in y: exactly 270 working host groups).

// The build compiles this source twice: with 0 into title-ambient/, which LEONIDA_STEADY_AMBIENT=0 takes.
#ifndef LEONIDA_STEADY_AMBIENT
#define LEONIDA_STEADY_AMBIENT 1
#endif

#define REFLECTIVE_CAUSTICS 1
#include "screen_probes_resolve.hlsli"
