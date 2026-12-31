// The volumes that take foliage and the like away: boxes that turn, each with a grid of cells that are taken or free. (The programs that walk them have
// these four buffers at the same registers; the records are 84 bytes.)
ByteAddressBuffer config    : register(t128, space1);
ByteAddressBuffer textures  : register(t0, space2); // Texture IDs and voxel bits
ByteAddressBuffer objects   : register(t2, space2);
ByteAddressBuffer volumes   : register(t1, space2);

static const uint LAST = 2147483584u;

uint raw(uint offset, uint shift) { return min(offset, LAST - shift) + shift; }

// DXC can reassociate a chain of fast multiplies. Keep a rounded intermediate
// without marking all upstream FMads precise.
float product(float x, float y) { return mad(x, y, -0.0f); }

// Ordinary records need five vector reads in place of twenty scalar reads.
// At the raw-view limit, each dword clamps separately after uint addition.
struct Volume { uint4 a, b, c, d, e; };

Volume read_volume(uint at, uint shift) {
    Volume v;
    [branch]
    if (at <= LAST - shift - 76u) {
        uint base = at + shift;
        v.a = volumes.Load4(base);
        v.b = volumes.Load4(base + 16u);
        v.c = volumes.Load4(base + 32u);
        v.d = volumes.Load4(base + 48u);
        v.e = volumes.Load4(base + 64u);
    } else {
        // Keep the exceptional case out of the five independent loads.
        // Shift whole rows to avoid a dynamically indexed local array.
        v = (Volume)0;
        [loop]
        for (uint i = 0u; i < 80u; i += 16u) {
            uint row = at + i;
            v.a = v.b;
            v.b = v.c;
            v.c = v.d;
            v.d = v.e;
            v.e = uint4(volumes.Load(raw(row, shift)), volumes.Load(raw(row + 4u, shift)),
                        volumes.Load(raw(row + 8u, shift)), volumes.Load(raw(row + 12u, shift)));
        }
    }
    return v;
}

// Correct the hardware reciprocal just as the packed shader does. The
// signed low product gives the residual in significand units. Round once,
// then test the remaining error against half an ulp. The uncorrected result
// is used for zero, denormals, very large values, infinities and NaNs.
float grid_reciprocal(float size) {
    float r = 1.0f / size;
    uint a = asuint(size), b = asuint(r);
    uint m = (a & 0x7fffffu) | 0x800000u;
    int residual = asint(m * ((b & 0x7fffffu) | 0x800000u));
    float scale = product(abs(r), asfloat(a & 0x7f800000u)) * asfloat(0x34000000u);
    uint adjusted = b - uint(int(round(float(residual) * scale)));
    int twice = asint((m * ((adjusted & 0x7fffffu) | 0x800000u)) << 1u);
    adjusted -= uint(twice > int(m));
    adjusted += uint(twice < -int(m));
    return asfloat(((a >> 23u) & 255u) - 1u <= 250u ? adjusted : b);
}

// The bits of the 3 x 3 x 3 cells around `origin`, which is in the grid: x + 3 y + 9 z from the lowest corner, 0 for those outside of it.
// Three beside each other in x are in one word or two, so nine reads of two words have them all, and none waits for another.
uint cells(uint field, uint shift, uint3 dims, int3 origin) {
    const uint slice = dims.x * dims.y;
    // (The leftmost that is in the grid. The highest cell there can be, 1023 to each side, is less than this behind the field.)
    const uint left = uint(max(origin.x - 1, 0));
    const bool plain = field <= LAST - shift - 0x08000000u;
    uint found = 0u;
    [unroll]
    for (int k = 0; k < 3; ++k) {
        [unroll]
        for (int j = 0; j < 3; ++j) {
            int y = origin.y + j - 1, z = origin.z + k - 1;
            // (Of a row outside the one beside it is read, and nothing made of it.)
            uint bit = uint(clamp(z, 0, int(dims.z) - 1)) * slice + uint(clamp(y, 0, int(dims.y) - 1)) * dims.x + left;
            uint at = field + ((bit >> 5u) << 2u);
            uint2 words = textures.Load2(raw(at, shift));
            // At the raw-view limit each dword clamps separately.
            [branch]
            if (!plain) words.y = textures.Load(raw(at + 4u, shift));
            uint row = ((words.x >> (bit & 31u)) | ((words.y << 1u) << (31u - (bit & 31u)))) & 7u;
            bool inside = and(uint(y) < dims.y, uint(z) < dims.z);
            found |= select(inside, row, 0u) << uint(3 * j + 9 * k);
        }
    }
    // The rows began one cell late at the left edge, and end one early at the right one.
    found = origin.x == 0 ? (found << 1u) & 0x6db6db6u : found;
    return uint(origin.x) + 1u < dims.x ? found : found & 0x36db6dbu;
}

float filter_voxels(uint field, uint shift, uint3 dims, float3 grid, float power) {
    const int3 origin = int3(floor(grid));
    const float3 center = 0.5f - grid;
    const uint set = cells(field, shift, dims, origin);
    // Without a power all 27 weigh the same, those out of bounds too.
    float occupied = float(countbits(set)), total = 27.0f;
    [branch]
    if (power != 0.0f) {
        const bool compact = power > 0.0f;
        const float3 zs = center.z + float3(origin.z - 1, origin.z, origin.z + 1);
        // X, Y, Z accumulation order is visible in the dither threshold.
        // Out-of-bounds cells contribute to the denominator. Only positive
        // powers have zero weight everywhere outside the radius of 1.5.
        precise float sum = 0.0f, all = 0.0f;
        [loop]
        for (int i = 0; i < 3; ++i) {
            float dx = center.x + float(origin.x + i - 1);
            float xx = dx * dx;
            [loop]
            for (int j = 0; j < 3; ++j) {
                float dy = center.y + float(origin.y + j - 1);
                float xy = mad(dy, dy, xx);
                float3 d2 = mad(zs, zs, xy);
                float3 t = saturate((sqrt(d2) - 1.5f) * asfloat(0xbf2aaaabu));
                float3 weight = exp2(power * log2(t));
                weight = select(and(compact, d2 >= 2.25f), 0.0f, weight);
                [unroll]
                for (int k = 0; k < 3; ++k) {
                    sum += select((set >> uint(i + 3 * j + 9 * k)) & 1u, weight[k], 0.0f);
                    all += weight[k];
                }
            }
        }
        occupied = sum;
        total = all;
    }
    return mad(-occupied, rcp(total), 1.0f);
}

float visibility(uint objectAt, float3 relative, uint shifts, float maxDistance) {
    uint count = min(objects.Load(objectAt), 128u);
    if (count == 0u) return 1.0f;

    uint shift = (shifts >> 26u) & 12u;
    [loop]
    for (uint i = 0u; i < count; ++i) {
        // A 16-bit object index and at most 128 entries fit below LAST.
        uint at = objects.Load(objectAt + 4u + (i << 2u)) * 84u;
        Volume vol = read_volume(at, shift);
        if (vol.a.x == 0xffffffffu) continue;
        uint4 a = vol.a, b = vol.b, c2 = vol.c, d = vol.d, e = vol.e;
        float3 local = asfloat(a.yzw) * (relative.x - asfloat(b.x));
        local = mad(asfloat(b.yzw), relative.y - asfloat(c2.x), local);
        local = mad(asfloat(c2.yzw), relative.z - asfloat(d.x), local);
        uint3 dims = (d.y >> uint3(0u, 10u, 20u)) & 1023u;
        float3 n = float3(dims);
        float3 low = asfloat(uint3(d.zw, e.x));
        float3 extent = asfloat(e.yzw) - low;
        float3 cell = select(extent == 0.0f, 0.0f, mad(extent, rcp(n), -0.0f));
        float3 inv = float3(grid_reciprocal(cell.x), grid_reciprocal(cell.y), grid_reciprocal(cell.z));
        float3 delta = local - low;
        float3 grid = select(delta == 0.0f, 0.0f, delta * inv);
        float distance;
        if (and(all(grid >= 0.0f), all(grid < n))) {
            float3 edges = min(n - grid, grid) * cell;
            distance = -min(min(edges.x, edges.y), edges.z);
        } else {
            float3 nearest = max(min(grid, 0.0f), min(max(grid, 0.0f), n));
            float3 v = (grid - nearest) * cell;
            distance = sqrt(mad(v.z, v.z, mad(v.y, v.y, v.x * v.x)));
        }
        // First match wins. A point within the exterior margin stops the
        // search too, even though it needs no bitfield reads.
        if (!(distance <= maxDistance)) continue;
        if (!(distance <= 0.0f)) return 1.0f;
        float power = asfloat(config.Load(12u + ((shifts & 3u) << 2u)));
        return filter_voxels(a.x, (shifts >> 28u) & 12u, dims, grid, power);
    }
    return 1.0f;
}
