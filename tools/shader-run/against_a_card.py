"""The same small programs in shader_run.py and on Windows' software card: every word they write.

    python -I tools/shader-run/against_a_card.py <dxc.exe>

The one check of shader_run.py that does not go by its own reading of what an instruction means. The programs below ask for no size of waves, so the software
card takes them, with waves of 4 lanes. None depends on an order, on a card's rounding of a `mad`, on roots or on very small numbers. And none makes a float
of a whole number of 2^31 or more: there the software card does not always take the nearest (0xdc16c167 becomes 3692478976, and 3692478720 is nearer).
It uses the software card alone (EnumWarpAdapter), whatever card the PC has. Windows and Python's standard library only.
"""

import ctypes
import os
import subprocess
import sys
import tempfile
import uuid
from ctypes import POINTER, byref, c_float, c_int, c_size_t, c_uint, c_uint64, c_void_p, cast

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from shader_run import CONSTANTS, READ, SAMPLER, WRITTEN, Picture, Words, bits, disassembled, dispatch, read  # noqa: E402

# --- What is run ---

HEAD = """
cbuffer Numbers : register(b0) { uint4 numbers[2]; };
ByteAddressBuffer given : register(t0);
Buffer<uint4> entries : register(t1);
Texture2D<float4> picture : register(t2);
RWByteAddressBuffer raw : register(u0);
RWBuffer<uint4> lists : register(u1);
RWTexture2D<uint2> drawn : register(u2);
SamplerState nearest : register(s0);
groupshared uint shared_words[64];
groupshared uint counters[8];
#define PUT(at, value) raw.Store4((at) * 16u, value)
#define F(at) asfloat(given.Load((at) * 4u))
"""
WIDE, HIGH = 13, 7
PROGRAMS = {
    "whole numbers": """[numthreads(16, 1, 1)] void main(uint t : SV_DispatchThreadID) {
        const uint a = given.Load(t * 8u), b = given.Load(t * 8u + 4u), s = b & 31u; const int x = asint(a), y = asint(b);
        PUT(t * 6u, uint4(a + b, a - b, a * b, a ^ b)); PUT(t * 6u + 1u, uint4(a << s, a >> s, asuint(x >> s), a / (b | 1u)));
        PUT(t * 6u + 2u, uint4(a % (b | 1u), max(a, b), min(a, b), asuint(max(x, y)))); PUT(t * 6u + 3u, uint4(asuint(min(x, y)), countbits(a), reversebits(a), firstbitlow(a | 1024u)));
        PUT(t * 6u + 4u, uint4(firstbithigh(a | 1u), a & b, a | b, asuint(x * 3 + y))); PUT(t * 6u + 5u, uint4(x < y, x <= y, a < b, a <= b)); }""",
    "64 bits": """[numthreads(16, 1, 1)] void main(uint t : SV_DispatchThreadID) {
        const uint a = given.Load(t * 8u), b = given.Load(t * 8u + 4u); const uint64_t p = uint64_t(a) * uint64_t(b), q = p + (uint64_t(b) << 13u); const int64_t n = int64_t(asint(a)) * 5;
        PUT(t, uint4(uint(p >> 32u), uint(q), uint(q >> 32u), uint(uint64_t(n >> 7) >> 3u) ^ (n < 0 ? 1u : 0u))); }""",
    "floats": """[numthreads(16, 1, 1)] void main(uint t : SV_DispatchThreadID) {
        precise const float a = F(64u + t * 2u), b = F(65u + t * 2u); precise float sum = a + b, less = a - b, by = a * b, part = a / b;
        PUT(t * 3u, uint4(asuint(sum), asuint(less), asuint(by), asuint(part))); PUT(t * 3u + 1u, uint4(asuint(max(a, b)), asuint(min(a, b)), uint(abs(a)), asuint(float(asint(given.Load(t * 4u))))));
        PUT(t * 3u + 2u, uint4(a < b, a >= b, a == b, asuint(float(given.Load(t * 4u) >> 1u)))); }""",
    "no numbers and endless ones": """[numthreads(16, 1, 1)] void main(uint t : SV_DispatchThreadID) {
        static const uint odd[4] = { 0x7fc00000u, 0x7f800000u, 0xff800000u, 0x40000000u }; const float a = asfloat(odd[t & 3u] ^ (numbers[0].x & 0u)), b = asfloat(odd[t >> 2u] ^ (numbers[0].y & 0u));
        PUT(t * 3u, uint4(a < b, a <= b, a > b, a >= b)); PUT(t * 3u + 1u, uint4(a == b, a != b, !(a < b), !(a >= b)));
        const float most = max(a, b), least = min(a, b); PUT(t * 3u + 2u, uint4(isnan(most) ? 1u : asuint(most), isnan(least) ? 1u : asuint(least), 0u, 0u)); }""",
    "atomic operations": """[numthreads(16, 1, 1)] void main(uint t : SV_DispatchThreadID) {
        const uint v = given.Load(t * 4u); uint was; raw.InterlockedAdd(0u, v); raw.InterlockedAnd(4u, v | 0xffu); raw.InterlockedOr(8u, v & 0x11111111u); raw.InterlockedXor(12u, v);
        raw.InterlockedMin(16u, asint(v)); raw.InterlockedMax(20u, asint(v)); raw.InterlockedMin(24u, v); raw.InterlockedMax(28u, v); raw.InterlockedExchange(64u + t * 4u, v, was); raw.Store(128u + t * 4u, was); }""",
    "the group's memory": """[numthreads(16, 1, 1)] void main(uint t : SV_GroupIndex, uint3 g : SV_GroupID) {
        shared_words[t] = given.Load((g.x * 16u + t) * 4u); if (t < 8u) counters[t] = t == 1u ? 0xffffffffu : 0u; GroupMemoryBarrierWithGroupSync();
        const uint n = shared_words[15u - t]; InterlockedAdd(counters[0], n); InterlockedAnd(counters[1], n | 7u); InterlockedOr(counters[2], n & 0x01010101u); InterlockedXor(counters[3], n); InterlockedMax(counters[4], n);
        GroupMemoryBarrierWithGroupSync(); PUT(g.x * 16u + t, uint4(n, t < 5u ? counters[t] : 77u, shared_words[t], g.x)); }""",
    "waves": """[numthreads(16, 1, 1)] void main(uint t : SV_GroupIndex) {
        const uint v = given.Load(t * 4u); const bool odd = v & 1u; const uint4 who = WaveActiveBallot(odd);
        PUT(t * 5u, uint4(WaveActiveSum(v), WavePrefixSum(v), WaveActiveMax(v), WaveActiveMin(v))); PUT(t * 5u + 1u, uint4(WaveActiveBitAnd(v), WaveActiveBitOr(v), WaveActiveBitXor(v), WaveActiveCountBits(odd)));
        PUT(t * 5u + 2u, uint4(WavePrefixCountBits(odd), who.x, WaveReadLaneFirst(v), WaveReadLaneAt(v, 3u - WaveGetLaneIndex() % 4u))); PUT(t * 5u + 3u, uint4(WaveActiveAnyTrue(odd), WaveActiveAllTrue(odd), WaveActiveAllEqual(v), WaveIsFirstLane()));
        PUT(t * 5u + 4u, uint4(asuint(WaveActiveMax(asint(v))), asuint(WaveActiveMin(asint(v))), asuint(WaveActiveMax(float(v & 1023u) - 500.0f)), WaveGetLaneCount())); }""",
    "waves in ways and loops": """[numthreads(16, 1, 1)] void main(uint t : SV_GroupIndex) {
        const uint v = given.Load(t * 4u) % 3u; uint among = 0u, rounds = 0u, sum = 0u;
        if (v == 0u) among = WaveActiveSum(t); else among = 100u + WaveActiveCountBits(true);
        while (true) { ++rounds; const uint first = WaveReadLaneFirst(v); if (first == v) { sum = WaveActiveSum(1u) * 10u + rounds; break; } }
        for (uint i = 0u; i <= v; ++i) sum += WaveActiveCountBits(true) << (8u + 4u * i);
        PUT(t, uint4(among, rounds, sum, WaveActiveSum(1u))); }""",
    "where a thread stands": """[numthreads(4, 2, 3)] void main(uint3 id : SV_DispatchThreadID, uint3 g : SV_GroupID, uint3 in_group : SV_GroupThreadID, uint t : SV_GroupIndex) {
        PUT(id.x + id.y * 8u + id.z * 48u, uint4(id.x | id.y << 8u | id.z << 16u, g.x | g.y << 8u | g.z << 16u, in_group.x | in_group.y << 8u | in_group.z << 16u, t)); }""",
    "entries and pictures": """[numthreads(16, 1, 1)] void main(uint t : SV_DispatchThreadID) {
        const uint4 e = entries[t * 5u]; lists[t] = e.wzyx + numbers[1]; drawn[uint2(t, t % 9u)] = uint2(e.y, t); PUT(t * 3u, given.Load4(t * 12u));
        const float2 at = float2((t % 5u) * 3u + 1u, t % 8u) / float2(13.0f, 7.0f); PUT(t * 3u + 1u, asuint(picture.GatherRed(nearest, at))); PUT(t * 3u + 2u, asuint(picture.GatherBlue(nearest, at))); }""",
}
GROUPS = {"where a thread stands": (2, 3, 2), "the group's memory": (3, 1, 1)}


def memory():
    """What every program is given. (No float is very small, and no place of a gather lies on the border between two choices of a texel.)"""
    dice = 12345

    def roll():
        nonlocal dice
        dice = (dice * 1103515245 + 12345) & 0x7FFFFFFF
        return (dice >> 8 & 0xFFFF) << 16 | dice >> 4 & 0xFFFF
    given = [roll() for _ in range(64)] + [bits((roll() % 20001 - 10000) / 16.0 or 1.5) for _ in range(64)] + [roll() for _ in range(128)]
    return {
        (CONSTANTS, 0, 0): Words([roll() for _ in range(8)]), (READ, 0, 0): Words(given, raw=True), (READ, 0, 1): Words([roll() for _ in range(80 * 4)], channels=4),
        (READ, 0, 2): Picture(WIDE, HIGH, [bits(float(roll() % 1000)) for _ in range(WIDE * HIGH * 4)], 4), (WRITTEN, 0, 0): Words([0x55555555 ^ n for n in range(1200)], raw=True),
        (WRITTEN, 0, 1): Words([n * 7 for n in range(64 * 4)], channels=4), (WRITTEN, 0, 2): Picture(WIDE, HIGH, [n for n in range(WIDE * HIGH * 2)], 2), (SAMPLER, 0, 0): None}


# --- The software card ---

def guid(text):
    return (ctypes.c_ubyte * 16).from_buffer_copy(uuid.UUID(text).bytes_le)


def call(thing, place, *arguments, gives=ctypes.c_long):
    """Method `place` of a COM object. Pointers go as `c_void_p`."""
    kinds = [c_void_p if isinstance(a, (ctypes.Array, ctypes.Structure)) or a is None else type(a) for a in arguments]
    values = [cast(byref(a) if isinstance(a, ctypes.Structure) else a, c_void_p) if isinstance(a, (ctypes.Array, ctypes.Structure)) else a for a in arguments]
    method = ctypes.WINFUNCTYPE(gives, c_void_p, *kinds)(cast(thing, POINTER(POINTER(c_void_p)))[0][place])
    result = method(thing, *values)
    if gives is ctypes.c_long and result < 0:
        raise OSError(f"method {place}: {result & 0xFFFFFFFF:#x}")
    return result


def made(thing, place, *arguments):
    """The object a method makes: its last two arguments are the kind and where to put it."""
    out = (c_void_p * 1)()
    call(thing, place, *arguments, out)
    return c_void_p(out[0])


def structure(name, *fields):
    return type(name, (ctypes.Structure,), {"_fields_": [(f"f{n}", kind) for n, kind in enumerate(fields)]})


U, Q, P = c_uint, c_uint64, c_void_p
QueueDesc, HeapKind = structure("QueueDesc", c_int, c_int, c_int, U), structure("HeapKind", c_int, c_int, c_int, U, U)
Resource = structure("Resource", c_int, Q, Q, U, ctypes.c_ushort, ctypes.c_ushort, c_int, U, U, c_int, c_int)
HeapDesc, Range = structure("HeapDesc", c_int, U, c_int, U), structure("Range", c_int, U, U, U, U)
Parameter, Sampler = structure("Parameter", c_int, Q, Q, c_int), structure("Sampler", c_int, c_int, c_int, c_int, c_float, U, c_int, c_int, c_float, c_float, U, U, c_int)
Signature = structure("Signature", U, P, U, P, U)
Pipeline = structure("Pipeline", P, P, c_size_t, U, P, c_size_t, c_int)
BufferView, WrittenView = structure("BufferView", c_int, c_int, U, Q, U, U, U), structure("WrittenView", c_int, c_int, Q, U, U, Q, U)
Turn = structure("Turn", c_int, c_int, P, U, c_int, c_int)
Copy = structure("Copy", P, c_int, Q, c_int, U, U, U, U)
UAV, COPY_FROM, COPY_TO, COMMON, UPLOAD = 0x8, 0x800, 0x400, 0x0, 0xAC3


class Card:
    def __init__(self):
        dxgi, d3d = ctypes.WinDLL("dxgi"), ctypes.WinDLL("d3d12")
        self.serialize = d3d.D3D12SerializeRootSignature
        factory, device = c_void_p(), c_void_p()
        assert dxgi.CreateDXGIFactory2(0, guid("1bc6ea02-ef36-464f-bf0c-21ca39e5168a"), byref(factory)) == 0
        adapter = made(factory, 27, guid("29038f61-3839-4626-91fd-086879011a05"))
        assert d3d.D3D12CreateDevice(adapter, 0xC000, guid("189819f1-1db6-4b57-be54-1821339b85f7"), byref(device)) == 0
        self.device = device
        self.queue = made(device, 8, QueueDesc(), guid("0ec870a6-5d7e-4c22-8cfc-5baae07616ed"))
        self.fence, self.count = made(device, 36, Q(0), c_int(0), guid("0a753dcf-c4d8-4b91-adf6-be5a60d95a76")), 0

    def buffer(self, size, kind, state, flags=0):
        desc = Resource(1, 0, size, 1, 1, 1, 0, 1, 0, 1, flags)
        return made(self.device, 27, HeapKind(kind, 0, 0, 1, 1), c_int(0), desc, c_int(state), None, guid("696442be-a72e-4059-bc79-5b5c98040fad"))

    def filled(self, words):
        there = self.buffer(max(len(words) * 4, 256), 2, UPLOAD)
        self.touch(there, words)
        return there

    def touch(self, resource, words=None, many=0):
        out = (c_void_p * 1)()
        call(resource, 8, U(0), None, out)
        view = (c_uint * (len(words) if words else many)).from_address(out[0])
        if words:
            view[:] = words
        got = list(view)
        call(resource, 9, U(0), None, gives=None)
        return got

    def run(self, code, memory, groups):
        """The words of everything that is written, by its place."""
        device, handles, texel = self.device, {}, {(READ, 0, 2): (2, 16), (WRITTEN, 0, 2): (17, 8)}
        heap = made(device, 14, HeapDesc(0, 8, 1, 0), guid("8efb471d-616c-4f49-90f7-127bb763fa51"))
        start = (c_uint64 * 1)()
        call(heap, 9, start, gives=c_void_p)
        step = call(device, 15, c_int(0), gives=c_uint)
        ranges = (Range * 2)(Range(0, 3, 0, 0, 0), Range(1, 3, 0, 0, 3))
        parameters = (Parameter * 2)(Parameter(1, 0, 8, 0), Parameter(0, 2, ctypes.addressof(ranges), 0))
        # (Points alone, held at the edges.)
        sampler = (Sampler * 1)(Sampler(0, 3, 3, 3, 0.0, 1, 1, 0, 0.0, 1000.0, 0, 0, 0))
        blob, wrong = c_void_p(), c_void_p()
        assert self.serialize(byref(Signature(2, cast(parameters, c_void_p), 1, cast(sampler, c_void_p), 0)), 1, byref(blob), byref(wrong)) == 0
        root = made(device, 16, U(0), c_void_p(call(blob, 3, gives=c_void_p)), c_size_t(call(blob, 4, gives=c_size_t)), guid("c54a6b66-72df-4ee8-8be5-a946a1429214"))
        held = ctypes.create_string_buffer(code, len(code))
        pipeline = made(device, 11, Pipeline(root, cast(held, c_void_p), len(code), 0, None, 0, 0), guid("765a30f3-f624-4c6f-a828-ace948622445"))
        maker = made(device, 9, c_int(0), guid("6102dee4-af59-4b09-b999-b44d73f09b24"))
        work = made(device, 12, U(0), c_int(0), maker, pipeline, guid("5b160d0f-ac1b-4185-8ba8-b3ae42a5a455"))

        def turn(resource, before, after):
            call(work, 26, U(1), Turn(0, 0, resource, 0xFFFFFFFF, before, after), gives=None)

        def between(place, resource, words, into):
            """A picture and its words in a buffer, rows at multiples of 256 bytes."""
            picture, (form, size) = memory[place], texel[place]
            pitch = (picture.width * size + 255) // 256 * 256
            row = picture.width * size // 4
            if into:
                lines = [w for y in range(picture.height) for w in words[y * row:(y + 1) * row] + [0] * (pitch // 4 - row)]
                laid = self.filled(lines)
            else:
                laid = self.buffer(pitch * picture.height, 3, COPY_TO)
            flat, whole = Copy(laid, 1, 0, form, picture.width, picture.height, 1, pitch), Copy(resource, 0, 0, 0, 0, 0, 0, 0)
            call(work, 16, *((whole, U(0), U(0), U(0), flat) if into else (flat, U(0), U(0), U(0), whole)), None, gives=None)
            return laid, pitch, row
        kept = []
        for slot, place in enumerate([(READ, 0, 0), (READ, 0, 1), (READ, 0, 2), (WRITTEN, 0, 0), (WRITTEN, 0, 1), (WRITTEN, 0, 2)]):
            there, writes = memory[place], place[0] == WRITTEN
            at = c_size_t(start[0] + slot * step)
            if isinstance(there, Picture):
                form = texel[place][0]
                desc = Resource(3, 0, there.width, there.height, 1, 1, form, 1, 0, 0, 4 if writes else 0)
                resource = made(device, 27, HeapKind(1, 0, 0, 1, 1), c_int(0), desc, c_int(COPY_TO), None, guid("696442be-a72e-4059-bc79-5b5c98040fad"))
                kept.append(between(place, resource, there.words, True))
                turn(resource, COPY_TO, UAV if writes else 0x40)
                call(device, 19 if writes else 18, resource, *([None] if writes else []), None, at, gives=None)
            else:
                resource, source = self.buffer(len(there.words) * 4, 1, COMMON, 4 if writes else 0), self.filled(there.words)
                kept.append(source)
                turn(resource, COMMON, COPY_TO)
                call(work, 15, resource, Q(0), source, Q(0), Q(len(there.words) * 4), gives=None)
                turn(resource, COPY_TO, UAV if writes else 0x40)
                form, many, flags = (39, len(there.words), 1) if there.raw else (3, len(there.words) // 4, 0)
                if writes:
                    call(device, 19, resource, None, WrittenView(form, 1, 0, many, 0, 0, flags), at, gives=None)
                else:
                    call(device, 18, resource, BufferView(form, 1, 0x1688, 0, many, 0, flags), at, gives=None)
            handles[place] = resource
        call(work, 28, U(1), (c_void_p * 1)(heap), gives=None)
        call(work, 29, root, gives=None)
        call(work, 35, U(0), U(8), (c_uint * 8)(*memory[CONSTANTS, 0, 0].words), U(0), gives=None)
        first = (c_uint64 * 1)()
        call(heap, 10, first, gives=c_void_p)
        call(work, 31, U(1), Q(first[0]), gives=None)
        call(work, 14, *map(U, groups), gives=None)
        out = {}
        for place in [p for p in handles if p[0] == WRITTEN]:
            turn(handles[place], UAV, COPY_FROM)
            if isinstance(memory[place], Picture):
                out[place] = between(place, handles[place], None, False)
            else:
                out[place] = self.buffer(len(memory[place].words) * 4, 3, COPY_TO)
                call(work, 15, out[place], Q(0), handles[place], Q(0), Q(len(memory[place].words) * 4), gives=None)
        call(work, 9)
        call(self.queue, 10, U(1), (c_void_p * 1)(work), gives=None)
        self.count += 1
        call(self.queue, 14, self.fence, Q(self.count))
        call(self.fence, 9, Q(self.count), c_void_p(0))
        lost = call(device, 37)
        assert lost == 0
        words = {}
        for place, there in out.items():
            if isinstance(there, tuple):
                laid, pitch, row = there
                lines = self.touch(laid, many=pitch // 4 * memory[place].height)
                words[place] = [w for y in range(memory[place].height) for w in lines[y * pitch // 4:][:row]]
            else:
                words[place] = self.touch(there, many=len(memory[place].words))
        return words


def main():
    dxc, card, red = sys.argv[1], Card(), 0
    with tempfile.TemporaryDirectory() as folder:
        for name, text in PROGRAMS.items():
            source, out = os.path.join(folder, "one.hlsl"), os.path.join(folder, "one.dxil")
            with open(source, "w", encoding="utf-8", newline="\n") as f:
                f.write(HEAD + text)
            subprocess.run([dxc, "-T", "cs_6_6", "-E", "main", "-HV", "2021", "-O3", "-Fo", out, source], check=True, stdin=subprocess.DEVNULL)
            groups = GROUPS.get(name, (1, 1, 1))
            here = memory()
            dispatch(read(disassembled(out, dxc)), [(x, y, z) for z in range(groups[2]) for y in range(groups[1]) for x in range(groups[0])], here, lanes=4)
            with open(out, "rb") as f:
                there = card.run(f.read(), memory(), groups)
            before = memory()
            apart = [(place, n, there[place][n], here[place].words[n]) for place in there for n in range(len(there[place])) if there[place][n] != here[place].words[n]]
            wrote = sum(w != b for place in there for w, b in zip(there[place], before[place].words))
            print(f"{name}: {wrote} words changed by the software card, " + ("the same here" if not apart else f"{len(apart)} OTHERS here, the first (place, word, there, here): {apart[0][:2]} {apart[0][2]:#x} {apart[0][3]:#x}"), flush=True)
            red |= bool(apart) or not wrote
    return red


if __name__ == "__main__":
    sys.exit(main())
