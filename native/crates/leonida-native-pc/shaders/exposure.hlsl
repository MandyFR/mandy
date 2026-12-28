// How bright DLSS is to take the engine's picture (src/render/exposure.rs): the mean of the logarithms of its light, seen at 64 x 32 places, and from
// that a number between 1 (a day) and `most` (a dark night), which goes to a new one gently.
//
//   dxc -T cs_6_0 -E main -Fo exposure.dxil exposure.hlsl
cbuffer Constants : register(b0) {
    uint width;
    uint height;
    float before;  // what the engine multiplied the picture by
    float bright;  // the logarithm (base 2) of the light of a day,
    float dark;    // and of a night
    float most;    // the logarithm of the largest number
    float weight;  // of the new one
};
Texture2D<float4> picture : register(t0);
RWTexture2D<float> exposure : register(u0);
RWByteAddressBuffer said : register(u0, space1);

groupshared float sums[64];

[numthreads(64, 1, 1)]
void main(uint3 id : SV_DispatchThreadID) {
    float sum = 0;
    for (uint row = 0; row < 32; row++) {
        uint2 at = uint2((id.x * 2 + 1) * width / 128, (row * 2 + 1) * height / 64);
        float light = dot(picture.Load(int3(at, 0)).rgb, float3(0.2126, 0.7152, 0.0722)) / before;
        // (What is no number is black, as what is under it.)
        light = light > 1e-5 ? min(light, 1e5) : 1e-5;
        sum += log2(light);
    }
    sums[id.x] = sum;
    GroupMemoryBarrierWithGroupSync();
    if (id.x != 0) {
        return;
    }
    float all = 0;
    for (uint n = 0; n < 64; n++) {
        all += sums[n];
    }
    all /= 64 * 32;
    float wanted = most * saturate((bright - all) / (bright - dark));
    float had = exposure[uint2(0, 0)];
    float now = had >= 1 && weight < 1 ? lerp(log2(had), wanted, weight) : wanted;
    exposure[uint2(0, 0)] = exp2(now);
    said.Store2(0, asuint(float2(all, exp2(now))));
}
