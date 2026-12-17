//! What the clean-up passes (`bitcode::opt`) do differently for single programs: where their
//! general choice made a program slower on a card that measured it. Every choice is exact.

/// Mesh workgroup Wave32 folding mode (`MS`).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MeshFoldMode {
    Off,
    V1,
    V1DynTrip,
    V2UniformHoist,
}

/// `licm()` hoisting aggressiveness (All stages).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LicmMode {
    Off,
    PureOnly,
    GuaranteedReads,
}

/// `d2::pass_deschoist` loop descriptor/CBV hoisting mode (All stages).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum D2DeschoistMode {
    Off,
    HandlesOnly,
    Full,
}

/// `sink_to_lca()` sinking mode (All stages).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SinkLcaMode {
    Off,
    CbvOnly,
    Full,
}

/// Pure load-only exit-path sinking (`ALU_sunk == 0`, strict exit-path reduction).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DemandSinkMode {
    Off,
    ExitLoadsOnly,
}

/// Native SM 6.2 `half` ALU lowering mode (All stages).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeF16Mode {
    Off,
    Basic6,
    ExpandedFma,
}

/// A program's own choices; `None` is the general one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Tune {
    pub mesh_fold: Option<MeshFoldMode>,
    pub licm_mode: Option<LicmMode>,
    pub d2_deschoist: Option<D2DeschoistMode>,
    pub sink_lca: Option<SinkLcaMode>,
    pub demand_sink: Option<DemandSinkMode>,
    pub native_f16: Option<NativeF16Mode>,
    /// What leaves a loop bounded by the registers it would hold.
    pub pressure_hoist: Option<bool>,
    /// Mesh programs on an NVIDIA host of 32-lane waves: the loop over index bytes kept as one.
    pub byte_loop: Option<bool>,
    /// The same: the output counts set as early as their values are known.
    pub early_counts: Option<bool>,
}

const GENERAL: Tune = Tune {
    mesh_fold: None,
    licm_mode: None,
    d2_deschoist: None,
    sink_lca: None,
    demand_sink: None,
    native_f16: None,
    pressure_hoist: None,
    byte_loop: None,
    early_counts: None,
};

/// Nothing leaves their loops and nothing sinks.
const NO_HOIST: &[u64] = &[
    0x5e19_7ce9_5da2_d6ad,
    0x6697_dff1_5287_e544,
];

/// Loads only one way out reads go to that way.
const DEMAND_SINK: &[u64] = &[
    0x9938_c251_a313_fe28,
];

/// What leaves their loops is not bounded by registers.
const NO_PRESSURE_HOIST: &[u64] = &[
    0x11bf_217a_d13e_dd7c,
    0x4cde_9067_81d9_b043,
    0x5277_115a_95ef_db8d,
    0x5392_b014_66c6_d1cf,
    0x5630_e9f8_8a7b_f24d,
    0x8bbc_bda6_008e_aa37,
    0xa29e_f015_ff98_409c,
    0xb375_6505_5f2f_7d3b,
    0xc5d4_ff74_b695_d1f2,
    0xcc6d_ef90_58a4_bc0a,
];

/// Mesh programs: the loop over index bytes kept, counts set early.
const MESH_BYTE_EARLY: &[u64] = &[
    0x090e_fc0c_ef5e_b988,
    0x0b15_0579_54f1_321e,
    0x0f50_af1b_e363_3c5d,
    0x14c0_0e88_8b4d_f658,
    0x1645_1b58_7a42_9a6b,
    0x1c0f_661c_9c0e_ea75,
    0x1da5_c483_6082_6443,
    0x1fa9_3fce_a486_9fa8,
    0x21bd_0083_6e1d_fae5,
    0x26d1_6674_15d4_754b,
    0x2ace_cda8_040b_3e85,
    0x2ee0_26ab_4e20_bbd5,
    0x2f1e_044d_7a49_d13f,
    0x38d7_a05a_71b6_88dd,
    0x3a08_7a87_f2a2_ad3c,
    0x3ce1_5f2b_d17b_699c,
    0x4174_6154_e104_5330,
    0x45f0_8139_6c2c_59ba,
    0x5515_7e53_6826_fe12,
    0x5611_868d_9668_1884,
    0x5f76_8f03_3823_d36b,
    0x656f_dcac_1e85_f2ea,
    0x6651_6eaa_ae26_1850,
    0x6841_73d6_c107_fe4f,
    0x69f8_0c99_0358_862a,
    0x6b21_ace6_e559_fae0,
    0x719b_0891_b412_3ed6,
    0x736b_337d_48bc_0c57,
    0x7df9_3cf7_3545_c643,
    0x7f7b_42a2_1c8e_68e3,
    0x8228_bad3_c320_157c,
    0x8258_5ef9_bcdc_4f9f,
    0x8973_6274_90ff_e1a2,
    0x8977_1a8c_9b01_b095,
    0x899b_c578_934b_c5be,
    0x89a6_2261_7919_c92a,
    0x8c0c_0024_c3c5_57dc,
    0x8ded_0d53_f8c5_1e1f,
    0x8f69_0b0f_5dbb_ce02,
    0x9037_76ba_469c_8bac,
    0x9214_ed39_1b7f_8483,
    0x93b7_1eca_ee34_1239,
    0x98f8_0c44_e029_ee25,
    0x9aff_566c_a0fa_7c98,
    0x9b33_0a4c_15bc_3e97,
    0x9bfc_2a16_c35c_b95b,
    0x9dba_6712_6e05_1d99,
    0x9e35_84ab_cc81_9e6c,
    0x9fac_e328_4b08_13a6,
    0xa6a6_702e_5c2a_8ba9,
    0xa8e5_e4f0_2080_1f78,
    0xaa01_7fca_6b1f_eb21,
    0xab56_a3ca_a428_829c,
    0xab86_c58d_fc01_72fa,
    0xadc5_c689_b055_2cc2,
    0xbad2_9c92_addf_a881,
    0xc0f0_db84_d228_f441,
    0xc18c_d310_64bf_3032,
    0xc5ff_a556_ab92_6155,
    0xc82b_7a0b_51f8_f8a9,
    0xc881_e543_ae1c_b529,
    0xc894_89af_d89e_e7f0,
    0xcbb0_b60f_b1cb_40a9,
    0xd62b_c405_f614_313a,
    0xd70d_71e1_01ff_8672,
    0xd9b6_b034_9db3_f236,
    0xdb48_35a3_6444_9a45,
    0xdf4b_2c77_98c1_4c90,
    0xe8ac_ddeb_40f1_4cdf,
    0xeea2_1ef2_9543_7d8e,
    0xf2d1_a68d_d857_8797,
    0xf34f_6567_3310_ac88,
    0xf580_4c93_b00e_a73e,
    0xf607_be37_ee4f_ba77,
    0xf9c7_9a2d_484b_d75a,
    0xf9fd_1dbc_92f3_28cf,
    0xfe66_0f2d_6d57_de76,
    0xff2a_fa5e_9a46_0ff0,
];

/// Each list and what its programs do.
const TABLE: &[(&[u64], Tune)] = &[
    (NO_HOIST, Tune {
        licm_mode: Some(LicmMode::Off),
        d2_deschoist: Some(D2DeschoistMode::Off),
        sink_lca: Some(SinkLcaMode::Off),
        ..GENERAL
    }),
    (DEMAND_SINK, Tune {
        licm_mode: Some(LicmMode::GuaranteedReads),
        demand_sink: Some(DemandSinkMode::ExitLoadsOnly),
        ..GENERAL
    }),
    (NO_PRESSURE_HOIST, Tune {
        pressure_hoist: Some(false),
        ..GENERAL
    }),
    (MESH_BYTE_EARLY, Tune {
        byte_loop: Some(true),
        early_counts: Some(true),
        ..GENERAL
    }),
];

/// The choices of the program `hash`, if it has any.
pub(crate) fn tune_for(hash: u64) -> Option<Tune> {
    TABLE.iter().find(|(programs, _)| programs.binary_search(&hash).is_ok()).map(|&(_, tune)| tune)
}

/// The choices of the program being emitted on this thread.
pub(crate) fn current_tune() -> Option<Tune> {
    tune_for(super::by_hash::current_hash())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lists_are_sorted_and_no_program_is_in_two() {
        let mut all: Vec<u64> = Vec::new();
        for (programs, tune) in TABLE {
            assert!(programs.is_sorted_by(|a, b| a < b));
            assert_ne!(*tune, GENERAL);
            all.extend(*programs);
        }
        let n = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), n);
        assert_eq!(all.iter().filter(|&&h| tune_for(h).is_some()).count(), n);
        assert_eq!(tune_for(0), None);
    }
}
