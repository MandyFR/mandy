// The body of 2809db6c31de483d and 9d1d228b02e56a96, compute: where the rays of each bin begin, and the list of chunks the traced pass goes by. They
// differ in where their numbers lie: each hands them to bin_offsets.
//
// The rays of a pass are sorted by tile and, inside a tile, into 8 classes: a bin is tile * 8 + class. In: the rays of each bin. Out:
// - for each bin the rays of the tile's bins before it, in all four components;
// - the list of chunks of up to 32 rays. A bin of n rays has (n + 31) / 32; chunk c of it is the place of its first ray, (the tile's first place + rays
//   of the tile's bins before + c * 32) & 0x7ffffff, and the last one of a bin also n << 27, the rays of a last chunk that is not full;
// - the number of chunks, added to a counter, which is also where a group's chunks begin in the list. Their order: class by class, in a class tile by tile.
//
// The game does 64 tiles a group, one a lane, and each lane writes its bin's chunks one after the other: for each class as many rounds as the fullest
// of the 64 bins has chunks. Here a group has 1024 threads and shares its chunks out among all of them.
//
// One group writes the same values at the same places. Of several, the game's have their chunks in one piece a class, with those of other groups between
// them in no fixed order; here a group's are in one piece, for it adds to the counter once. No operation on waves: their size does not matter.
Buffer<float4> raysOf : register(t0, space2);
RWByteAddressBuffer counter : register(u0, space2);
RWBuffer<float4> chunks : register(u1, space2);
RWBuffer<float4> before : register(u2, space2);

static const uint MAX_ELEMENT = 134217727u;
static const uint THREADS = 1024u;
static const uint GROUP_TILES = 64u;
static const uint CLASSES = 8u;
static const uint BINS = GROUP_TILES * CLASSES;
static const uint BLOCK = 32u;

// The bins in the order of their chunks: class * 64 + the tile's place in the group.
groupshared uint g_rays[BINS];        // the rays of the bin
groupshared uint g_place[BINS];       // the place of its first ray
groupshared uint g_start[BINS + 1u];  // its first chunk, counted from the group's first; the last: all chunks
groupshared uint g_sum[BINS / BLOCK]; // the chunks of 32 bins
groupshared uint g_base;              // the group's first chunk in the list

void bin_offsets(uint group, uint t, uint tiles, uint tile_rays, uint counter_at) {
    const uint first_tile = group * GROUP_TILES;
    if (first_tile >= tiles) return;

    if (t < GROUP_TILES) {
        const uint tile = first_tile + t;
        const bool live = tile < tiles;
        uint n[CLASSES], c, sum = 0u;
        [unroll] for (c = 0u; c < CLASSES; ++c) n[c] = live ? asuint(raysOf[min(tile * CLASSES + c, MAX_ELEMENT)].x) : 0u;
        [unroll] for (c = 0u; c < CLASSES; ++c) {
            if (live) before[min(tile * CLASSES + c, MAX_ELEMENT)] = asfloat(sum.xxxx);
            g_rays[c * GROUP_TILES + t] = n[c];
            g_place[c * GROUP_TILES + t] = tile * tile_rays + sum;
            sum += n[c];
        }
    }
    GroupMemoryBarrierWithGroupSync();

    if (t < BINS / BLOCK) {
        uint sum = 0u;
        [unroll] for (uint i = 0u; i < BLOCK; ++i) {
            g_start[t * BLOCK + i] = sum;
            sum += (g_rays[t * BLOCK + i] + 31u) >> 5u;
        }
        g_sum[t] = sum;
    }
    GroupMemoryBarrierWithGroupSync();

    if (t <= BINS) {
        uint sum = 0u;
        for (uint b = 0u; b < t / BLOCK; ++b) sum += g_sum[b];
        if (t < BINS) {
            g_start[t] += sum;
        } else {
            uint base = 0u;
            if (sum != 0u) counter.InterlockedAdd(counter_at, sum, base);
            g_start[BINS] = sum;
            g_base = base;
        }
    }
    GroupMemoryBarrierWithGroupSync();

    // Each thread writes a run of chunks that follow each other. The bound (4.2 million chunks a group) and the one on the bin below are for counts that
    // make no sense.
    const uint all = g_start[BINS], run = min((all + THREADS - 1u) / THREADS, 4096u);
    uint i = t * run;
    const uint end = min(i + run, all);
    if (i >= end) return;
    // The last bin that begins at or before the first of them: bins without rays begin where the next one does.
    uint bin = 0u;
    [unroll] for (uint s = BINS / 2u; s != 0u; s >>= 1u) if (g_start[bin + s] <= i) bin += s;
    uint start = g_start[bin], next = g_start[bin + 1u], place = g_place[bin], rays = g_rays[bin];
    const uint base = g_base;
    [loop] for (; i < end; ++i) {
        [loop] while (i >= next && bin < BINS - 1u) {
            ++bin;
            start = next;
            next = g_start[bin + 1u];
            place = g_place[bin];
            rays = g_rays[bin];
        }
        uint v = ((i - start) * 32u + place) & 0x7ffffffu;
        if (i + 1u == next) v |= rays << 27u;
        chunks[min(base + i, MAX_ELEMENT)] = asfloat(v.xxxx);
    }
}
