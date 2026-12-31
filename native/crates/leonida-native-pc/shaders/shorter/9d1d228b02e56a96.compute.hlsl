// 9d1d228b02e56a96, compute: the bins of the rays that are left of a pass (ray_bin_offsets.hlsli).
#include "ray_bin_offsets.hlsli"

cbuffer Roots : register(b0, space0) { uint4 ud[3]; }      // [1].z: the pass; [2].z: the dispatch's first group; [2].w: the counter's byte shift, in the two highest bits
cbuffer Params : register(b128, space1) { uint4 c[4096]; } // [11].y: the side of a tile, whose square is the places it has; from [49] on: .z the tiles of each pass

[numthreads(1024, 1, 1)]
void main(uint3 gid : SV_GroupID, uint t : SV_GroupIndex) {
    bin_offsets(gid.x + ud[2].z, t, c[ud[1].z + 49u].z, c[11].y * c[11].y, (ud[2].w >> 28u) & 12u);
}
