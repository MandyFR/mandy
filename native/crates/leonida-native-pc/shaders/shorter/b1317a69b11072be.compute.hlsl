// b1317a69b11072be, compute: sorts a list by the upper eight bits of its entries. It counts how many there are of each, adds that up, and gives each entry
// the next place of its kind. Entries of one kind come out in no fixed order, in the game's form too.
//
// It is one single group, so nearly all of the card stands beside it and waits. What counts is therefore how often it waits for the memory itself. The
// game has 256 threads; each fetches an entry, waits, counts it and fetches the next, and then does all of it once more to write them. A list of 34,000
// entries is 134 such rounds, twice. Here 1024 threads fetch ENTRIES each before the first is looked at, and those of the first round are kept for the writing.
cbuffer Roots : register(b0) {
    uint4 unused;
    uint2 unused_too;
    uint which;         // the word of `numbers` that says how many entries there are
};
Buffer<float4> list : register(t0, space2);
RWBuffer<float4> sorted : register(u0, space2);
RWBuffer<float4> numbers : register(u1, space2);

static const uint MAX_ELEMENT = 134217727u;
static const uint THREADS = 1024u;
#ifndef ENTRIES
#define ENTRIES 8
#endif
static const uint ROUND = THREADS * ENTRIES;
// The game stops after 4096 rounds of 256, and writes nothing then.
static const uint MOST = 1048576u;
static const uint KINDS = 256u;
static const uint BLOCK = 16u;

groupshared uint g_place[KINDS];         // how many there are of a kind; then where its next one goes
groupshared uint g_block[KINDS / BLOCK]; // of 16 kinds together

uint many(uint4 m) { const uint4 c = countbits(m); return c.x + c.y + c.z + c.w; }
uint lowest(uint4 m) { return m.x != 0u ? firstbitlow(m.x) : m.y != 0u ? 32u + firstbitlow(m.y) : m.z != 0u ? 64u + firstbitlow(m.z) : 96u + firstbitlow(m.w); }

struct Some { uint entry[ENTRIES]; };

Some fetched(uint first, uint n) {
    Some s;
    [unroll] for (uint i = 0u; i < ENTRIES; ++i) {
        const uint at = first + i * THREADS;
        s.entry[i] = at < n ? asuint(list[min(at, MAX_ELEMENT)].x) : 0u;
    }
    return s;
}

void count(Some s, uint first, uint n) {
    [unroll] for (uint i = 0u; i < ENTRIES; ++i) {
#ifdef TOGETHER
        if (first + i * THREADS < n) {
            const uint kind = s.entry[i] >> 24u;
            const uint4 same = WaveMatch(kind);
            if (WaveMultiPrefixCountBits(true, same) == 0u) InterlockedAdd(g_place[kind], many(same));
        }
#else
        if (first + i * THREADS < n) InterlockedAdd(g_place[s.entry[i] >> 24u], 1u);
#endif
    }
}

void put(Some s, uint first, uint n) {
    [unroll] for (uint i = 0u; i < ENTRIES; ++i) {
        if (first + i * THREADS < n) {
#ifdef TOGETHER
            const uint kind = s.entry[i] >> 24u;
            const uint4 same = WaveMatch(kind);
            const uint before = WaveMultiPrefixCountBits(true, same);
            uint place = 0u;
            if (before == 0u) InterlockedAdd(g_place[kind], many(same), place);
            place = WaveReadLaneAt(place, lowest(same)) + before;
#else
            uint place;
            InterlockedAdd(g_place[s.entry[i] >> 24u], 1u, place);
#endif
            sorted[min(place, MAX_ELEMENT)] = asfloat(s.entry[i]).xxxx;
        }
    }
}

[numthreads(THREADS, 1, 1)]
void main(uint t : SV_GroupIndex) {
    const uint n = asuint(numbers[min(which, MAX_ELEMENT)].x);
    if (n > MOST) return;
    const Some kept = fetched(t, n);
    if (t < KINDS) g_place[t] = 0u;
    GroupMemoryBarrierWithGroupSync();

    count(kept, t, n);
    uint first;
    [loop] for (first = t + ROUND; first < n; first += ROUND) count(fetched(first, n), first, n);
    GroupMemoryBarrierWithGroupSync();

    uint i, sum = 0u;
    if (t < KINDS / BLOCK) {
        uint of[BLOCK];
        [unroll] for (i = 0u; i < BLOCK; ++i) of[i] = g_place[t * BLOCK + i];
        [unroll] for (i = 0u; i < BLOCK; ++i) {
            g_place[t * BLOCK + i] = sum;
            sum += of[i];
        }
        g_block[t] = sum;
    }
    GroupMemoryBarrierWithGroupSync();

    if (t < KINDS) {
        sum = 0u;
        [unroll] for (i = 0u; i < KINDS / BLOCK - 1u; ++i) sum += i < t / BLOCK ? g_block[i] : 0u;
        g_place[t] += sum;
    }
    GroupMemoryBarrierWithGroupSync();

    put(kept, t, n);
    [loop] for (first = t + ROUND; first < n; first += ROUND) put(fetched(first, n), first, n);
}
