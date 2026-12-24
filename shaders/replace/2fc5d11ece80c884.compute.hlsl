// 2fc5d11ece80c884, compute: CS_ScreenProbes_TemporalResolve, the indirect light over time. The program of
// 34fb51b8a0312e82 (CS_ScreenProbes_TemporalResolve_ReflectiveCaustics) without the half-resolution picture that one keeps
// beside it: its translation differs by that alone, and by the three views of it. Read the head of that file first.

// The build compiles this source twice: with 0 into title-ambient/, which LEONIDA_STEADY_AMBIENT=0 takes.
#ifndef LEONIDA_STEADY_AMBIENT
#define LEONIDA_STEADY_AMBIENT 1
#endif

#define REFLECTIVE_CAUSTICS 0
#include "screen_probes_resolve.hlsli"
