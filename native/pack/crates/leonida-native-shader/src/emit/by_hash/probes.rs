// The entries of `by_hash::PROBES`: data only, as `code.rs`.
[
    // Light probes: the program that places them and sends out their rays. It asks whether one of the eight cells about a point is free, in two places,
    // and gives the flags 8 if so. The title's compiler has written that question out for every way the eight can be inside, outside, used and free, which
    // makes 13,500 of the program's 13,900 blocks and 320 of its 326 KiB. AMD's compiler runs out of registers over them and keeps 5.6 KB a lane in
    // memory instead, for the whole program: 3 ms a frame on an RX 6600. Here the eight are asked in a loop, as the title asks them: a cell outside is
    // passed over, the first free one ends it. Up to the four numbers of the first lane (the point's cell and the level) the words are the title's. Nothing
    // but the flags is read behind either place. (The rest of the title's stretch stays, and nothing leads there. Other code of the program lies in it.)
    Code {
        len: 333760,
        fnv: 0x8631_d364_a1b0_2e46,
        from: 0x23c8,
        to: 0x24fc,
        every_host: true,
        words: &[
            0xF408_0302, 0xFA00_0380, // +0x00 s_load_dwordx4 s[12:15], s[4:5], 0x000380
            0xD54B_001B, 0x03C1_E10E, // +0x08 v_fma_f32 v27, v14, 0.5, 0.5
            0xD54B_0015, 0x03C1_E117, // +0x10 v_fma_f32 v21, v23, 0.5, 0.5
            0xD54B_0014, 0x03C1_E118, // +0x18 v_fma_f32 v20, v24, 0.5, 0.5
            0x7E1A_0D0D, // +0x20 v_cvt_f32_u32 v13, v13
            0x7E1A_0F0D, // +0x24 v_cvt_u32_f32 v13, v13
            0x7E96_050D, // +0x28 v_readfirstlane_b32 s75, v13
            0xBF8C_C07F, // +0x2c s_waitcnt lgkmcnt(0)
            0xF424_1706, 0xFA00_0408, // +0x30 s_buffer_load_dwordx2 s[92:93], s[12:15], 0x000408
            0xBF8C_C07F, // +0x38 s_waitcnt lgkmcnt(0)
            0x7E2C_0C5C, // +0x3c v_cvt_f32_u32 v22, s92
            0x7E2E_0C5D, // +0x40 v_cvt_f32_u32 v23, s93
            0xD54B_000E, 0x03C6_3716, // +0x44 v_fma_f32 v14, v22, v27, -0.5
            0xD54B_0015, 0x03C6_2B16, // +0x4c v_fma_f32 v21, v22, v21, -0.5
            0xD54B_0014, 0x03C6_2917, // +0x54 v_fma_f32 v20, v23, v20, -0.5
            0x7E1C_110E, // +0x5c v_cvt_i32_f32 v14, v14
            0x7EA0_050E, // +0x60 v_readfirstlane_b32 s80, v14
            0x7E1C_1115, // +0x64 v_cvt_i32_f32 v14, v21
            0x7EB4_050E, // +0x68 v_readfirstlane_b32 s90, v14
            0x7E1C_1114, // +0x6c v_cvt_i32_f32 v14, v20
            0x7E24_050E, // +0x70 v_readfirstlane_b32 s18, v14
            0xF408_0302, 0xFA00_0640, // +0x74 s_load_dwordx4 s[12:15], s[4:5], 0x000640
            0x934B_5C4B, // +0x7c s_mul_i32 s75, s75, s92
            0xBE88_0B84, // +0x80 s_brev_b32 s8, 4
            0xBE93_0380, // +0x84 s_mov_b32 s19, 0
            0x874C_8113, // +0x88 s_and_b32 s76, s19, 1 (the next cell: its place across)
            0x814C_4C50, // +0x8c s_add_i32 s76, s80, s76
            0xBF0B_4C5C, // +0x90 s_cmp_le_u32 s92, s76 (outside: the one after)
            0xBF85_001B, // +0x94 s_cbranch_scc1 label_24CC
            0x904D_8113, // +0x98 s_lshr_b32 s77, s19, 1 (its row)
            0x874D_814D, // +0x9c s_and_b32 s77, s77, 1
            0x814D_4D5A, // +0xa0 s_add_i32 s77, s90, s77
            0xBF0B_4D5C, // +0xa4 s_cmp_le_u32 s92, s77
            0xBF85_0016, // +0xa8 s_cbranch_scc1 label_24CC
            0x904E_8213, // +0xac s_lshr_b32 s78, s19, 2 (its height)
            0x814E_4E12, // +0xb0 s_add_i32 s78, s18, s78
            0xBF0B_4E5D, // +0xb4 s_cmp_le_u32 s93, s78
            0xBF85_0012, // +0xb8 s_cbranch_scc1 label_24CC
            0x8807_4D4C, // +0xbc s_or_b32 s7, s76, s77 (past the sign it is outside too)
            0x8807_4E07, // +0xc0 s_or_b32 s7, s7, s78
            0xBF04_8007, // +0xc4 s_cmp_lt_i32 s7, 0
            0xBF85_000E, // +0xc8 s_cbranch_scc1 label_24CC
            0x8107_4C4B, // +0xcc s_add_i32 s7, s75, s76 (its number: ((level * wide + x) * wide + y) * high + z)
            0x9307_5C07, // +0xd0 s_mul_i32 s7, s7, s92
            0x8107_4D07, // +0xd4 s_add_i32 s7, s7, s77
            0x9307_5D07, // +0xd8 s_mul_i32 s7, s7, s93
            0x8107_4E07, // +0xdc s_add_i32 s7, s7, s78
            0x7E1A_0207, // +0xe0 v_mov_b32 v13, s7
            0xBF8C_C07F, // +0xe4 s_waitcnt lgkmcnt(0)
            0xE000_2000, 0x8003_0D0D, // +0xe8 buffer_load_format_x v13, v13, s[12:15], 0 idxen
            0xBF8C_3F70, // +0xf0 s_waitcnt vmcnt(0)
            0x7E0E_050D, // +0xf4 v_readfirstlane_b32 s7, v13
            0x8707_0807, // +0xf8 s_and_b32 s7, s7, s8 (the bit of one that is used)
            0xBF06_8007, // +0xfc s_cmp_eq_u32 s7, 0
            0xBF85_0005, // +0x100 s_cbranch_scc1 label_24E0
            0x8113_8113, // +0x104 s_add_i32 s19, s19, 1
            0xBF0A_8813, // +0x108 s_cmp_lt_u32 s19, 8
            0xBF85_FFDE, // +0x10c s_cbranch_scc1 label_2450
            0xBE87_031B, // +0x110 s_mov_b32 s7, s27 (none is free: the flags as they were)
            0xBF82_0001, // +0x114 s_branch label_24E4
            0x8807_881B, // +0x118 s_or_b32 s7, s27, 8 (one is free)
            0x7E28_0207, // +0x11c v_mov_b32 v20, s7
            0xBE8C_1F00, // +0x120 s_getpc_b64 s[12:13] (on, where the title goes on)
            0x800C_FF0C, 0x0002_7B7C, // +0x124 s_add_u32 s12, s12, lit(0x00027b7c)
            0x820D_800D, // +0x12c s_addc_u32 s13, s13, 0
            0xBE80_200C, // +0x130 s_setpc_b64 s[12:13]
        ],
    },
    Code {
        len: 333760,
        fnv: 0x8631_d364_a1b0_2e46,
        from: 0x2b358,
        to: 0x2b48c,
        every_host: true,
        words: &[
            0xF408_0302, 0xFA00_0380, // +0x00 s_load_dwordx4 s[12:15], s[4:5], 0x000380
            0xD54B_0011, 0x03C1_E115, // +0x08 v_fma_f32 v17, v21, 0.5, 0.5
            0xD54B_0013, 0x03C1_E113, // +0x10 v_fma_f32 v19, v19, 0.5, 0.5
            0xD54B_0014, 0x03C1_E114, // +0x18 v_fma_f32 v20, v20, 0.5, 0.5
            0x7E24_0D12, // +0x20 v_cvt_f32_u32 v18, v18
            0xBF8C_C07F, // +0x24 s_waitcnt lgkmcnt(0)
            0xF424_1506, 0xFA00_0408, // +0x28 s_buffer_load_dwordx2 s[84:85], s[12:15], 0x000408
            0xBF8C_C07F, // +0x30 s_waitcnt lgkmcnt(0)
            0x7E2A_0C54, // +0x34 v_cvt_f32_u32 v21, s84
            0x7E2C_0C55, // +0x38 v_cvt_f32_u32 v22, s85
            0xD54B_0013, 0x03C6_2715, // +0x3c v_fma_f32 v19, v21, v19, -0.5
            0xD54B_0014, 0x03C6_2915, // +0x44 v_fma_f32 v20, v21, v20, -0.5
            0xD54B_0011, 0x03C6_2316, // +0x4c v_fma_f32 v17, v22, v17, -0.5
            0x7E26_1113, // +0x54 v_cvt_i32_f32 v19, v19
            0x7E22_1111, // +0x58 v_cvt_i32_f32 v17, v17
            0x7E96_0513, // +0x5c v_readfirstlane_b32 s75, v19
            0x7E26_1114, // +0x60 v_cvt_i32_f32 v19, v20
            0x7E24_0511, // +0x64 v_readfirstlane_b32 s18, v17
            0x7E22_0F12, // +0x68 v_cvt_u32_f32 v17, v18
            0x7E34_0513, // +0x6c v_readfirstlane_b32 s26, v19
            0x7E36_0511, // +0x70 v_readfirstlane_b32 s27, v17
            0xF408_0302, 0xFA00_0640, // +0x74 s_load_dwordx4 s[12:15], s[4:5], 0x000640
            0x931B_541B, // +0x7c s_mul_i32 s27, s27, s84
            0xBE88_0B84, // +0x80 s_brev_b32 s8, 4
            0xBE93_0380, // +0x84 s_mov_b32 s19, 0
            0x874C_8113, // +0x88 s_and_b32 s76, s19, 1
            0x814C_4C4B, // +0x8c s_add_i32 s76, s75, s76
            0xBF0B_4C54, // +0x90 s_cmp_le_u32 s84, s76
            0xBF85_001B, // +0x94 s_cbranch_scc1 label_2B45C
            0x904D_8113, // +0x98 s_lshr_b32 s77, s19, 1
            0x874D_814D, // +0x9c s_and_b32 s77, s77, 1
            0x814D_4D1A, // +0xa0 s_add_i32 s77, s26, s77
            0xBF0B_4D54, // +0xa4 s_cmp_le_u32 s84, s77
            0xBF85_0016, // +0xa8 s_cbranch_scc1 label_2B45C
            0x904E_8213, // +0xac s_lshr_b32 s78, s19, 2
            0x814E_4E12, // +0xb0 s_add_i32 s78, s18, s78
            0xBF0B_4E55, // +0xb4 s_cmp_le_u32 s85, s78
            0xBF85_0012, // +0xb8 s_cbranch_scc1 label_2B45C
            0x8807_4D4C, // +0xbc s_or_b32 s7, s76, s77
            0x8807_4E07, // +0xc0 s_or_b32 s7, s7, s78
            0xBF04_8007, // +0xc4 s_cmp_lt_i32 s7, 0
            0xBF85_000E, // +0xc8 s_cbranch_scc1 label_2B45C
            0x8107_4C1B, // +0xcc s_add_i32 s7, s27, s76
            0x9307_5407, // +0xd0 s_mul_i32 s7, s7, s84
            0x8107_4D07, // +0xd4 s_add_i32 s7, s7, s77
            0x9307_5507, // +0xd8 s_mul_i32 s7, s7, s85
            0x8107_4E07, // +0xdc s_add_i32 s7, s7, s78
            0x7E22_0207, // +0xe0 v_mov_b32 v17, s7
            0xBF8C_C07F, // +0xe4 s_waitcnt lgkmcnt(0)
            0xE000_2000, 0x8003_1111, // +0xe8 buffer_load_format_x v17, v17, s[12:15], 0 idxen
            0xBF8C_3F70, // +0xf0 s_waitcnt vmcnt(0)
            0x7E0E_0511, // +0xf4 v_readfirstlane_b32 s7, v17
            0x8707_0807, // +0xf8 s_and_b32 s7, s7, s8
            0xBF06_8007, // +0xfc s_cmp_eq_u32 s7, 0
            0xBF85_0005, // +0x100 s_cbranch_scc1 label_2B470
            0x8113_8113, // +0x104 s_add_i32 s19, s19, 1
            0xBF0A_8813, // +0x108 s_cmp_lt_u32 s19, 8
            0xBF85_FFDE, // +0x10c s_cbranch_scc1 label_2B3E0
            0xBE87_0318, // +0x110 s_mov_b32 s7, s24
            0xBF82_0001, // +0x114 s_branch label_2B474
            0x8807_8818, // +0x118 s_or_b32 s7, s24, 8
            0x7E22_0207, // +0x11c v_mov_b32 v17, s7
            0xBE8C_1F00, // +0x120 s_getpc_b64 s[12:13]
            0x800C_FF0C, 0x0002_528C, // +0x124 s_add_u32 s12, s12, lit(0x0002528c)
            0x820D_800D, // +0x12c s_addc_u32 s13, s13, 0
            0xBE80_200C, // +0x130 s_setpc_b64 s[12:13]
        ],
    },
]
