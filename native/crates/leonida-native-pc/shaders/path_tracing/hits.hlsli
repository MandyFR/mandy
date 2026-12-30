// What rays meet, by the engine's own tables: a record for each part of a structure, and places of the heap that are looked at only where
// `render/path_tracing/slots.rs` says that they show what is wanted. From an earlier port (origin: NOTICE.md).
#include "frame.hlsli"

static const uint PT_STATUS_HIT     = 0u;
static const uint PT_STATUS_MISS    = 1u;
static const uint PT_STATUS_UNKNOWN = 2u;
static const uint PT_STATUS_INVALID = 3u;

static const uint PT_SLOT_KIND_RAW_BUFFER = 1u;
static const uint PT_SLOT_KIND_TEX2D      = 2u;
static const uint PT_SLOT_KIND_TYPED_UINT = 3u;
static const uint PT_SLOT_FLAG_RESIDENT   = 1u;

static const uint PT_HIT_RECORD_BYTES = 116u;
// Corners 0 and 2 change places.
static const uint PT_HIT_CORNER_SWAP_BIT = 0x40u;
// The corners' numbers are packed in blocks.
static const uint PT_HIT_PACKED_53_TAG = 0x80000000u;
static const uint PT_HIT_SLOT_MASK = 0x07FFFFFFu;
static const uint PT_HIT_CONTRIBUTION_MASK = 0x3FFFu;

ByteAddressBuffer pt_hit_records : register(t2, space1);
ByteAddressBuffer pt_slot_meta   : register(t3, space1);

SamplerState pt_linear_clamp : register(s0);
SamplerState pt_linear_wrap  : register(s1);

struct HitKey {
    uint instanceID;
    uint contribution;
    uint geometry;
    uint primitive;
};

// Nothing of the heap is looked at where this says no.
bool PtValidateSlot(uint slot, uint expected_kind, out uint raw_bias, out uint byte_length) {
    raw_bias = 0u;
    byte_length = 0u;
    if (slot == 0u || slot >= sun_slot_meta_count) return false;
    uint3 meta = pt_slot_meta.Load3(12u * slot);
    if (((meta.x >> 16u) & PT_SLOT_FLAG_RESIDENT) == 0u || meta.x >> 24u != expected_kind) return false;
    raw_bias = meta.y;
    byte_length = meta.z;
    return true;
}

uint PtLoadU16Raw(ByteAddressBuffer buf, uint bias, uint byte_off) {
    uint a = bias + byte_off;
    uint w = buf.Load(a & ~3u);
    return (w >> ((a & 2u) * 8u)) & 0xFFFFu;
}

bool PtResolveRecordOffset(HitKey k, out uint rec_off) {
    rec_off = 0u;
    uint high = (k.contribution >> 24u) | (k.geometry >> 24u);
    uint idx = (k.contribution & PT_HIT_CONTRIBUTION_MASK) + (k.geometry & 0x00FFFFFFu);
    if (high != 0u || idx >= sun_hit_record_count) return false;
    rec_off = PT_HIT_RECORD_BYTES * idx;
    return true;
}

uint PtDecodeIndices(uint ib_slot, uint dw1, uint dw6, uint primitive, out uint3 verts) {
    verts = uint3(0u, 0u, 0u);
    bool swap_corners = (dw1 & PT_HIT_CORNER_SWAP_BIT) != 0u;
    if ((dw6 & PT_HIT_PACKED_53_TAG) != 0u) {
        uint ib_bias, ib_len;
        if (!PtValidateSlot(ib_slot, PT_SLOT_KIND_RAW_BUFFER, ib_bias, ib_len)) {
            return PT_STATUS_UNKNOWN;
        }
        ByteAddressBuffer ib = ResourceDescriptorHeap[NonUniformResourceIndex(ib_slot)];
        if (ib_len < 12u) {
            return PT_STATUS_INVALID;
        }
        uint2 hdr = ib.Load2(ib_bias);
        uint blocks = hdr.x & 0x1FFFFu;
        uint words = hdr.y;
        uint F = 12u + 16u * blocks;
        if (F > ib_len || primitive >= words || primitive >= (ib_len - F) / 4u) {
            return PT_STATUS_INVALID;
        }
        uint T = ib.Load(ib_bias + F + 4u * primitive);
        uint blk = T >> 21u;
        if (blk >= blocks || (blk + 1u) > (ib_len - 12u) / 16u) {
            return PT_STATUS_INVALID;
        }
        uint2 d = ib.Load2(ib_bias + 12u + 16u * blk);
        uint base = (((d.x >> 14u) & 1u) << 16u) | (d.y & 0xFFFFu);
        uint c0 = T & 0x7Fu;
        uint c1 = (T >> 7u) & 0x7Fu;
        uint c2 = (T >> 14u) & 0x7Fu;
        if (swap_corners) {
            uint tmp = c0; c0 = c2; c2 = tmp;
        }
        if (words > (ib_len - F) / 4u) {
            return PT_STATUS_INVALID;
        }
        uint idx_base = F + 4u * words;
        uint avail_u16 = (ib_len - idx_base) / 2u;
        if (base + c0 >= avail_u16 || base + c1 >= avail_u16 || base + c2 >= avail_u16) {
            return PT_STATUS_INVALID;
        }
        verts = uint3(
            PtLoadU16Raw(ib, ib_bias, idx_base + 2u * (base + c0)),
            PtLoadU16Raw(ib, ib_bias, idx_base + 2u * (base + c1)),
            PtLoadU16Raw(ib, ib_bias, idx_base + 2u * (base + c2))
        );
        return PT_STATUS_HIT;
    }

    uint first_idx = dw6 & 0x7FFFFFFFu;
    bool overflow = primitive > 0x2AAAAAA9u || first_idx > (0x7FFFFFFDu - 3u * primitive);
    if (ib_slot == 0u) {
        if (overflow) {
            return PT_STATUS_INVALID;
        }
        uint i0 = first_idx + 3u * primitive;
        verts = swap_corners ? uint3(i0 + 2u, i0 + 1u, i0) : uint3(i0, i0 + 1u, i0 + 2u);
        return PT_STATUS_HIT;
    }
    if (overflow) {
        return PT_STATUS_INVALID;
    }
    uint i0 = first_idx + 3u * primitive;
    uint3 at = swap_corners ? uint3(i0 + 2u, i0 + 1u, i0) : uint3(i0, i0 + 1u, i0 + 2u);
    uint element_bytes, byte_length;
    if (!PtValidateSlot(ib_slot, PT_SLOT_KIND_TYPED_UINT, element_bytes, byte_length)) {
        return PT_STATUS_UNKNOWN;
    }
    if (element_bytes == 0u || byte_length == 0u) {
        return PT_STATUS_INVALID;
    }
    uint max_elems = byte_length / element_bytes;
    if (at.x >= max_elems || at.y >= max_elems || at.z >= max_elems) {
        return PT_STATUS_INVALID;
    }
    Buffer<uint> typed = ResourceDescriptorHeap[NonUniformResourceIndex(ib_slot)];
    verts = uint3(typed.Load(at.x), typed.Load(at.y), typed.Load(at.z));
    return PT_STATUS_HIT;
}

// Where a corner is on its picture: the vertices' own header says how that is written.
bool PtDecodeVertexUV0(
    ByteAddressBuffer vb,
    uint vb_bias,
    uint vb_len,
    uint vertex,
    out float2 uv
) {
    uv = float2(0.0, 0.0);
    if (vb_len < 16u) {
        return false;
    }
    uint H = vb.Load(vb_bias + 12u);
    uint base_off = (H >> 7u) & 0x01FFFFFCu;
    uint stride = (H >> 3u) & 60u;
    uint addr = base_off + vertex * stride;
    if ((H & 15u) == 2u) {
        if (addr + 8u > vb_len) {
            return false;
        }
        uv = asfloat(vb.Load2(vb_bias + addr));
        return true;
    }
    if (addr + 4u > vb_len || vb_len < 128u) {
        return false;
    }
    uint packed = vb.Load(vb_bias + addr);
    int sx = (int(packed << 16u)) >> 16;
    int sy = int(packed) >> 16;
    float scale = asfloat(vb.Load(vb_bias + 124u));
    uv = clamp(float2(float(sx), float(sy)) * (1.0 / 32767.0), -1.0, 1.0) * scale;
    return true;
}
