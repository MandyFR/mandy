// 922e1d0ee1e19a85, compute: the sun's shadow as in be6ce5d849d51127, where things stand in the way that let coloured light through.
//
// Where one lane of the console's wave has such a thing in its way, all on its path search the shadow's edge with 12 samples, however narrow it is. The first
// pixel looks for the edge of the coloured light in the same places, and takes its colour from up to nine others. So the waves meet twice more than there.
#define SEE_THROUGH
#include "be6ce5d849d51127.compute.hlsl"
