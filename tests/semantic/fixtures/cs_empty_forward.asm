; s4 selects the arm. Each lane stores its index plus 13 when s4 is zero,
; or plus 7 through the empty branch chain. The joined integer converts
; to a number; an unordered comparison must never select the marker 17.
; The CLI tests translate the GFX10 bytes of this same compute program.
s_mov_b32 s1, 0                             ; encoding: [0x80,0x03,0x81,0xbe]
s_load_dwordx4 s[0:3], s[0:1], 0            ; encoding: [0x00,0x00,0x08,0xf4,0x00,0x00,0x00,0xfa]
s_waitcnt lgkmcnt(0)                        ; encoding: [0x7f,0xc0,0x8c,0xbf]
v_lshlrev_b32_e32 v1, 2, v0                 ; encoding: [0x82,0x00,0x02,0x34]
s_cmp_eq_u32 s4, 0                          ; encoding: [0x04,0x80,0x06,0xbf]
s_cbranch_scc1 direct                       ; encoding: [0x04,0x00,0x85,0xbf]
v_add_nc_u32_e32 v2, 7, v0                  ; encoding: [0x87,0x00,0x04,0x4a]
s_branch pad                                ; encoding: [0x00,0x00,0x82,0xbf]
pad:
s_branch tail                               ; encoding: [0x00,0x00,0x82,0xbf]
tail:
s_branch join                               ; encoding: [0x01,0x00,0x82,0xbf]
direct:
v_add_nc_u32_e32 v2, 13, v0                 ; encoding: [0x8d,0x00,0x04,0x4a]
join:
v_cvt_f32_u32_e32 v3, v2                    ; encoding: [0x02,0x0d,0x06,0x7e]
v_cmp_u_f32_e64 s[22:23], v3, 0             ; encoding: [0x16,0x00,0x08,0xd4,0x03,0x01,0x01,0x00]
v_cndmask_b32_e64 v2, v2, 17, s[22:23]      ; encoding: [0x02,0x00,0x01,0xd5,0x02,0x23,0x59,0x00]
buffer_store_dword v2, v1, s[0:3], 0 offen  ; encoding: [0x00,0x10,0x70,0xe0,0x01,0x02,0x00,0x80]
s_endpgm                                    ; encoding: [0x00,0x00,0x81,0xbf]
