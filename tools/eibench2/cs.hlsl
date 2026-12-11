RWByteAddressBuffer u : register(u0);
cbuffer C : register(b0) { uint4 c; };
[numthreads(32,1,1)] void main(uint3 t : SV_DispatchThreadID) { u.Store((c.x & 1023) * 128 + t.x * 4, c.x + t.x); }
