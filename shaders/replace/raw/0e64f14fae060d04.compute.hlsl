// Adapted from NEAT v0.2.0 (clemthohere/NEAT-Xbox-compatibility-layer), GPL-3.0-or-later.
// Raw lamp shadows (quarter rate: 2 tiles per workgroup, work list at T1 + 416) for DLSS Ray Reconstruction.
#include "../view_heap_layout.hlsli"
#define LAMP_TILES 2u
#define LAMP_WORK_OFF 416u
#include "lamp_trace.hlsli"
