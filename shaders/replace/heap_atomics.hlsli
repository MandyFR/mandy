// Atomics of the title's typed buffers (`RWBuffer<uint>`) through the view heap. A raw one through such a view is not
// defined in Direct3D 12: NVIDIA's and AMD's cards do it, an Intel Arc loses most of them (`LEONIDA_TABLE_ATOMICS`). A
// source that has them defines `LEONIDA_RAW_ATOMICS` 1 and includes this file; the build compiles it a second time with 0,
// for Intel cards (`crates/leonida-gpu/src/title_forms.rs`).
//
// HEAP_ATOMICS(raw, slot): what `InterlockedAdd` and `InterlockedMax` are called on, with the byte of a dword as for a raw
// view; `raw` is the source's own function that takes the raw view from a slot of the heap. HEAP_ATOMICS_VIEW: its type.
// A typed view begins on the title's own first element, so its slot has no shift (`t253`).
#if LEONIDA_RAW_ATOMICS
#define HEAP_ATOMICS_VIEW RWByteAddressBuffer
#define HEAP_ATOMICS(raw, slot) raw(slot)
#else
void typed_atomic_add(uint slot, uint at, uint value, out uint was)
{
    RWBuffer<uint> view = ResourceDescriptorHeap[slot];
    InterlockedAdd(view[at >> 2u], value, was);
}

void typed_atomic_max(uint slot, uint at, uint value, out uint was)
{
    RWBuffer<uint> view = ResourceDescriptorHeap[slot];
    InterlockedMax(view[at >> 2u], value, was);
}

struct TypedAtomics
{
    uint slot;
    void InterlockedAdd(uint at, uint value) { uint was; typed_atomic_add(slot, at, value, was); }
    void InterlockedAdd(uint at, uint value, out uint was) { typed_atomic_add(slot, at, value, was); }
    void InterlockedMax(uint at, uint value, out uint was) { typed_atomic_max(slot, at, value, was); }
};

TypedAtomics typed_atomics(uint slot)
{
    TypedAtomics view;
    view.slot = slot;
    return view;
}

#define HEAP_ATOMICS_VIEW TypedAtomics
#define HEAP_ATOMICS(raw, slot) typed_atomics(slot)
#endif
