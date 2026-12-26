// What the programs of this folder have in common: the words of the tables, and numbers as the title's vertices keep them.
//
// A program here binds what its translation binds in the form the replacements' folder is written for (../README.md): a table's
// words are view slots, and the shift of the raw view at a slot is asked for by its number (t253).
#ifndef MESHES_WORDS_INCLUDED
#define MESHES_WORDS_INCLUDED

#include "../view_heap_layout.hlsli"

// The words of the draw. Their rows are asked for by a number the compiler does not know: a nought the layer gives (word 17), without
// which an NVIDIA driver mixes the rows up (`emit::USER_ZERO`).
cbuffer Roots : register(b0, space0) { uint4 roots[5]; }
#define c_(row) roots[(row) + roots[4].y]
ByteAddressBuffer tables : register(t252, space1);
ByteAddressBuffer shifts : register(t253, space1);
ByteAddressBuffer vertices_ : register(t3, space1);

static const float TINY = 1.17549435e-38;

// A buffer behind a word of a table.
struct Buf {
    uint slot, base;
    uint L(uint at) { ByteAddressBuffer b = ResourceDescriptorHeap[slot]; return b.Load(base + at); }
    uint2 L2(uint at) { ByteAddressBuffer b = ResourceDescriptorHeap[slot]; return b.Load2(base + at); }
    uint3 L3(uint at) { ByteAddressBuffer b = ResourceDescriptorHeap[slot]; return b.Load3(base + at); }
    uint4 L4(uint at) { ByteAddressBuffer b = ResourceDescriptorHeap[slot]; return b.Load4(base + at); }
};
// With the top bit it lies in the view of the whole heap, at a place the word says.
Buf buf(uint w) {
    Buf b; const bool heap = (int)w < 0;
    // (Both sides worked out: a branch here would have one shift wait for the other.)
    const uint shift = shifts.Load(min(w, NULL_SLOT) << 2) & 252u;
    b.slot = min(select(heap, HEAP_VIEW_SLOT, w), NULL_SLOT); b.base = select(heap, w << 4, shift);
    return b;
}
// Constants begin where their view does.
Buf cbv(uint w) { Buf b; const bool heap = (int)w < 0; b.slot = min(heap ? HEAP_VIEW_SLOT : w, NULL_SLOT); b.base = heap ? w << 4 : 0u; return b; }

float mul0(float x, float r) { return x == 0 ? 0 : x * r; }
float2 mul0(float2 x, float r) { return select(x == 0, 0, x * r); }
float3 mul0(float3 x, float r) { return select(x == 0, 0, x * r); }
float len2(float3 v) { return mad(v.z, v.z, mad(v.x, v.x, v.y * v.y)); }
float unorm8(uint x) { precise float f = (float)x, s = f * 0.00390625 + f * 1.53186284e-05; return x == 255 ? 1 : s; }
float snorm16(int x) {
    const float f = (float)(uint)(x < 0 ? -x : x);
    return x <= -32767 ? -1 : x >= 32767 ? 1 : asfloat(asuint(f * 3.05175781e-05 + f * 9.31350996e-10) | (x < 0 ? 0x80000000u : 0u));
}
uint bits(uint x, uint from, uint n) { return (x >> from) & ((1u << n) - 1u); }
float2 folded(float2 e, float z) { const float w = saturate(-z); return select(e >= 0, -w, w) + e; }

// Values the title hands on in half precision, as the translation hands them on to a pixel program beside a replaced one.
float3 halves(float3 v) { return f16tof32(f32tof16(v)); }
float4 halves(float4 v) { return f16tof32(f32tof16(v)); }

#endif
