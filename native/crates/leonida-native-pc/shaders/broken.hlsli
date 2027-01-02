// What stands in for a broken point of a picture, one that is not a number or endless (clean.hlsl, rr_light.hlsl).

// (By the bits: the compiler takes a comparison of a number with itself for true.)
bool4 sound(float4 v) {
    return (asuint(v) & 0x7f800000u) != 0x7f800000u;
}

// Whether what is broken of a colour is endless light alone. (Endless darkness is none: as if it were no number.)
bool endless_light(float3 v) {
    return all(or(sound(float4(v, 0.0)).rgb, asuint(v) == 0x7f800000u));
}

// The colour for a broken point of the picture, which is `render` points of the texture: out of the sound ones around it, one point away, else two, four,
// eight or sixteen, their mean, or for endless light the brightest of them, for it was brighter than all. The brightest of three or more is left out of a
// mean, so that a lone spark beside it is not made wider. `away`: how far that was; 32 where all are broken, and then it is black.
float3 around(Texture2D<float4> picture, int2 render, int2 at, bool endless, out int away) {
    float4 sum = 0.0;
    float3 top = 0.0;
    [loop] for (away = 1; away <= 16; away *= 2) {
        [loop] for (uint i = 0; i < 9; i++) {
            int2 beside = at + away * (int2(i % 3, i / 3) - 1);
            if (all(beside >= 0) && all(beside < render)) {
                float3 v = picture.Load(int3(beside, 0)).rgb;
                if (all(sound(float4(v, 0.0)))) {
                    v = max(v, 0.0);
                    bool brighter = dot(v, 1.0) > dot(top, 1.0);
                    sum += float4(brighter ? top : v, 1.0);
                    top = brighter ? v : top;
                }
            }
        }
        if (sum.w > 0.0) {
            break;
        }
    }
    sum += sum.w > 2.0 ? float4(0.0, 0.0, 0.0, -1.0) : float4(top, 0.0);
    return endless ? top : sum.rgb / max(sum.w, 1.0);
}
