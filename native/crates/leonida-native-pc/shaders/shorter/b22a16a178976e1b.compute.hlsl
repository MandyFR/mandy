// b22a16a178976e1b, compute: a matrix by a vector, in numbers of 16 bits. A group makes 16 rows of the product, each of up to 256 columns a pass; a later
// pass adds the next 256.
//
// The title has four waves of 64 lanes and makes four rows with each, one behind the other; the lanes of a wave add up by halves. On cards with waves of 32 the
// pack's program does that in two waves that hand each other their half, with 20 barriers and 20 times in which the lanes read each other. Here every thread
// leaves its four products in the group's memory, 128 threads then add up eight of them each, and 16 eight of those: two barriers, and no lanes.
// What is added to what, and the rounding to 16 bits behind every step, are the title's. NVIDIA's pack leaves out some of the roundings and ends on other last
// bits, so those cards keep the pack's own (NOT_ON_NVIDIA in src/render/shorter.rs).
cbuffer Draw : register(b0, space0) { uint4 draw[2]; }        // [1].x: the table, [1].y: the dispatch's first group
cbuffer Shape : register(b128, space1) { uint4 where_, shape; } // where the product, the vector and the matrix begin, in eights of numbers;
                                                              // whether there is a vector, columns, rows, the pass
ByteAddressBuffer user : register(t252, space1);

static const uint LAST = 0x07ffffffu;
groupshared float part[1024];   // row * 64 + the place among the four columns each
groupshared float some[128];    // row * 8 + the place among the eights

uint view(uint entry) { return min(user.Load(((draw[1].x + entry * 32u) >> 5) << 2) & 0x0fffffffu, 0xf423fu); }
float half_(float v) { return f16tof32(f32tof16(v)); }
// Two sums of the lanes, one behind the other.
float both(float a, float b) { return half_(a + b); }

[numthreads(256, 1, 1)]
void main(uint3 group : SV_GroupID, uint thread : SV_GroupIndex)
{
    const uint first = (group.x + draw[1].y) * 16u, lane = thread & 63u, column = shape.w * 256u + lane * 4u;
    uint i, k;
    [branch] if (first < shape.z && column < shape.y) {
        float4 v = 0.0f;
        [branch] if (shape.x != 0u) {
            RWBuffer<uint4> vector_ = ResourceDescriptorHeap[view(1u)];
            v = select(uint4(0u, 1u, 2u, 3u) < shape.y - column, f16tof32(vector_[min((where_.y * 8u + column) >> 2, LAST)]), 0.0f);
        }
        RWBuffer<uint4> matrix_ = ResourceDescriptorHeap[view(0u)];
        uint4 m[4];
        [unroll] for (k = 0u; k < 4u; ++k) m[k] = matrix_[min((where_.z * 8u + lane * 4u + shape.y * (first + k * 4u + (thread >> 6)) + shape.w * 256u) >> 2, LAST)];
        [unroll] for (k = 0u; k < 4u; ++k) {
            const float4 w = f16tof32(m[k]);
            const float even = half_(mad(v.x, w.x, half_(v.y * w.y))), odd = half_(mad(v.z, w.z, half_(v.w * w.w)));
            part[(k * 4u + (thread >> 6)) * 64u + lane] = half_(even + odd);
        }
    } else {
        [unroll] for (k = 0u; k < 4u; ++k) part[(k * 4u + (thread >> 6)) * 64u + lane] = 0.0f;
    }
    GroupMemoryBarrierWithGroupSync();

    float a[8];
    if (thread < 128u) {
        [unroll] for (i = 0u; i < 8u; ++i) a[i] = part[thread * 8u + i];
        [unroll] for (i = 0u; i < 4u; ++i) a[i] = both(a[i * 2u], a[i * 2u + 1u]);
        some[thread] = both(both(a[0], a[1]), both(a[2], a[3]));
    }
    GroupMemoryBarrierWithGroupSync();

    const uint row = first + thread;
    if (thread < 16u && row < shape.z && shape.w * 256u < shape.y) {
        [unroll] for (i = 0u; i < 8u; ++i) a[i] = some[thread * 8u + i];
        [unroll] for (i = 0u; i < 4u; ++i) a[i] = both(a[i * 2u], a[i * 2u + 1u]);
        const float sum = both(both(a[0], a[1]), both(a[2], a[3]));
        RWBuffer<uint4> product = ResourceDescriptorHeap[view(2u)];
        const uint to = min(where_.x * 8u + row, LAST);
        float before = 0.0f;
        [branch] if (shape.w != 0u) before = f16tof32(product[to].x);
        product[to] = f32tof16(sum + before);
    }
}
