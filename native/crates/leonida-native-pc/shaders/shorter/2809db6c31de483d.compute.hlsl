// 2809db6c31de483d, compute: the bins of the rays of a whole picture (ray_bin_offsets.hlsli).
#include "ray_bin_offsets.hlsli"

cbuffer Roots : register(b0, space0) { uint4 ud[2]; }      // [1].z: the dispatch's first group; [1].w: the counter's byte shift, in the two highest bits
cbuffer Params : register(b128, space1) { uint4 c[4096]; } // [9].xy: tiles across and down; [31].y: the places a tile has in the sorted list, over 32768

[numthreads(1024, 1, 1)]
void main(uint3 gid : SV_GroupID, uint t : SV_GroupIndex) {
    bin_offsets(gid.x + ud[1].z, t, c[9].x * c[9].y, c[31].y << 15u, (ud[1].w >> 28u) & 12u);
}
