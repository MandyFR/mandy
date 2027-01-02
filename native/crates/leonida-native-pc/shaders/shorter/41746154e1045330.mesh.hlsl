// 41746154e1045330, mesh. Listed things with a palette.
#define WITH_TINT
#define TINT_AT 4
#include "rigid_fours.hlsli"
ByteAddressBuffer draws : register(t3, space2);
ByteAddressBuffer words : register(t4, space2);

uint drawWord(uint at) {
    const uint base = (ROOT(4).z >> 22) & 12;
    return draws.Load(min(at, LIMIT - base) + base);
}
uint thingWord(uint word, uint which) {
    const uint base = (ROOT(4).z >> 20) & 12;
    return words.Load(min(which << 2, LIMIT - base) + base);
}
#include "rigid_things.hlsli"
