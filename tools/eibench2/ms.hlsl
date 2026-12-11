cbuffer C : register(b0) { uint4 c; uint4 d[3]; };
struct V { float4 pos : SV_Position; float4 a : TEXCOORD0; float4 b : TEXCOORD1; float4 e : TEXCOORD2; };
#ifndef VARIANT
#define VARIANT 1
#endif
#define S(n) q = q.yzwx * float4((n)*0.0137+VARIANT*0.0011,(n)*0.0171+0.3,0.97,(VARIANT+(n))*0.0019) + frac(q*float(n+VARIANT+1)); q.x = max(q.x, min(q.y, sqrt(abs(q.z)+float(n)*0.01)));
#define S4(n) S(n) S(n+1) S(n+2) S(n+3)
#define S16(n) S4(n) S4(n+4) S4(n+8) S4(n+12)
#define S64(n) S16(n) S16(n+16) S16(n+32) S16(n+48)
float4 code(float4 q) {
#if LONG
  S64(0) S64(64) S64(128)
#else
  S4(0)
#endif
  return q;
}
float4 corner(uint i, uint k) {
  float2 o = float2((i % 64) / 32.0 - 1.0, (i / 64) / 20.0 - 1.0);
  float2 p = o + float2(k == 1 ? 0.012 : 0.0, k == 2 ? 0.02 : 0.0);
  return float4(p, 0.9 - (i & 2047) * 0.0004, 1);
}
#if BIG
[outputtopology("triangle")][numthreads(128,1,1)]
void main(uint t : SV_GroupIndex, out vertices V v[128], out indices uint3 tri[128]) {
  SetMeshOutputCounts(128, 128);
  tri[t] = uint3(0,0,0);
  if (t < d[0].x) {
    float4 q = code(float4(c) * 0.001);
    uint k = t % 3;
    float4 p = corner(c.x, k); p.x += (t/3) * 0.0001 + q.x * 1e-9; v[t].pos = p; v[t].a = q; v[t].b = q.yxzw; v[t].e = q.wzyx;
    if (t * 3 + 2 < d[0].x) tri[t] = uint3(t*3, t*3+1, t*3+2);
  }
}
#else
[outputtopology("triangle")][numthreads(1,1,1)]
void main(out vertices V v[3], out indices uint3 tri[1]) {
  SetMeshOutputCounts(3, 1);
  float4 q = code(float4(c) * 0.001);
  for (uint k = 0; k < 3; k++) { float4 p = corner(c.x, k); p.x += q.x * 1e-9; v[k].pos = p; v[k].a = q; v[k].b = q.yxzw; v[k].e = q.wzyx; }
  tri[0] = uint3(0, 1, 2);
}
#endif
