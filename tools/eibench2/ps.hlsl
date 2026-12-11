cbuffer C : register(b0) { uint4 c; uint4 d[3]; };
cbuffer K : register(b1) { float4 k[4]; };
ByteAddressBuffer t0s[4] : register(t0);
ByteAddressBuffer t8 : register(t8);
#define S(n) q = q.yzwx * float4((n)*0.0137+VARIANT*0.0011,(n)*0.0171+0.3,0.97,(VARIANT+(n))*0.0019) + frac(q*float(n+VARIANT+1)); q.x = max(q.x, min(q.y, sqrt(abs(q.z)+float(n)*0.01)));
#define S4(n) S(n) S(n+1) S(n+2) S(n+3)
#define S16(n) S4(n) S4(n+4) S4(n+8) S4(n+12)
#define S64(n) S16(n) S16(n+16) S16(n+32) S16(n+48)
float4 main(float4 p : SV_Position, float4 a : TEXCOORD0, float4 b : TEXCOORD1, float4 e : TEXCOORD2) : SV_Target {
  float4 q = a + b * e + k[0] + asfloat(t0s[0].Load4(0)) + asfloat(t0s[2].Load4(16)) + asfloat(t8.Load4(0));
#if LONG
  S64(0) S64(64) S64(128) S64(192)
#else
  S4(0)
#endif
  return q;
}
