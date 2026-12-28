// Whether there is anything but noughts in one level of one slice of a texture (src/render/noughts.rs). `kind`: its texels are numbers, or whole ones without
// (1) or with a sign (2). `channels`: how many of them count; a format without the others reads those as a one.
//
//   dxc -T cs_6_6 -E main -Fo noughts.dxil noughts.hlsl
cbuffer C : register(b0) { uint view, kind, level, slice, width, height, channels; };
globallycoherent RWByteAddressBuffer found : register(u0);

uint4 load(uint2 p) {
    int4 at = int4(p, slice, level);
    switch (kind) {
        case 0: { Texture2DArray<float4> t = ResourceDescriptorHeap[view]; return asuint(t.Load(at)); }
        case 1: { Texture2DArray<uint4> t = ResourceDescriptorHeap[view]; return t.Load(at); }
        default: { Texture2DArray<int4> t = ResourceDescriptorHeap[view]; return uint4(t.Load(at)); }
    }
}

[numthreads(8, 8, 1)] void main(uint2 p : SV_DispatchThreadID) {
    if (any(p >= uint2(width, height))) return;
    uint4 v = load(p);
    uint any_bit = v.x | (channels > 1 ? v.y : 0) | (channels > 2 ? v.z : 0) | (channels > 3 ? v.w : 0);
    // (One word is enough, and the rest need not wait for each other to write it.)
    if (any_bit != 0 && found.Load(0) == 0) found.Store(0, 1);
}
