//! What each repair writes, and into which code: a script by the hash of its name and the length of its code, the function by where it is,
//! how long it is and its BLAKE3. Of the scripts themselves nothing is kept: a function is known by its hash alone, only the bytes that change
//! are here, and where a repair moves instructions of the script's own, it is their place that is here ([`moving`]).

use super::Repair::{self, *};
use super::Row;

const fn row(
    repair: Repair,
    script: u32,
    length: usize,
    function: (usize, usize),
    hash: &'static str,
    writes: &'static [(usize, &'static [u8])],
) -> Row {
    Row { repair, script, length, function, hash, moves: &[], writes }
}

/// One that also moves what the function has: `(to, from, how many bytes)`.
const fn moving(
    repair: Repair,
    script: u32,
    length: usize,
    function: (usize, usize),
    hash: &'static str,
    moves: &'static [(usize, usize, usize)],
    writes: &'static [(usize, &'static [u8])],
) -> Row {
    Row { repair, script, length, function, hash, moves, writes }
}

pub(super) const ROWS: &[Row] = &[
    row(StuntJumps, 0x359b4f78, 406401, (0x61165, 1751), "8bea3ddb5327f4d4ca6bf651bc141cb22ce8259256c8fced9f85f55ee30afa78", &[
        (0x611f2, b"\x1a\x90"), (0x611f6, b"\x25\xb9"), (0x611fa, b"\xa4\xd0\xdd\x0b\x11\x69\x80\x1e"),
    ]),
    row(LostLines, 0xbafc0738, 72489, (0xeefe, 2499), "6308fa142f35bec54c507404e5705f3dcb59b63095c4d0e9ab582902588bcb2f", &[
        (0xf7f3, b"\x10"), (0xf7f9, b"\x10"), (0xf7fd, b"\xc8"),
    ]),
    row(LostLines, 0x974213cc, 669879, (0x40865, 2160), "63cd2bc4d5a090a01ebae7b72626896db502f61141a9c24c7b0b9955908b815a", &[
        (0x40c9b, b"\x71\x00"),
    ]),
    row(LostLines, 0x394f3921, 98398, (0x4e18, 350), "926f608f64884cb184a7e8b16fd5090672cb67c0ee2928447cb525eb21afdd52", &[
        (0x4e86, b"\x69\x19\xdb\x7a\x08\x69\x19\xe0"),
    ]),
    row(LostLines, 0x80b5a349, 139013, (0x167c7, 903), "76dde763320d3dca25881b0820ec0d1ac23cc2ab7c00d80196ed1559ebc65bcc", &[
        (0x168e0, b"\x57\x14"), (0x169ed, b"\x57\x14"), (0x16af7, b"\x57\x14"),
    ]),
    row(LostLines, 0x09c642ee, 193774, (0x1418c, 2836), "c40b642924337b9d5fd90c4ae2cdbba4304b6241101fbef4e86b9e9556d4ff0a", &[
        (0x14394, b"\x57\x14"), (0x148f2, b"\x57\x14"),
    ]),
    row(LostLines, 0x9edaab12, 2350285, (0xfc6ed, 934), "aac8bd647b58505a848352590dd61d74937246da0bf0e93899d92b251ae985e0", &[
        (0xfc749, b"\x57\x14"),
    ]),
    row(LostLines, 0x217ef147, 18245, (0x2ffe, 4330), "b18f01cf2312143be753e771541df99663b0a5b7d03991141ea3ffbb53916965", &[(0x38bc, b"\x57\x14")]),
    row(LostLines, 0x2ecb03a7, 15411, (0x2960, 4180), "7a3772f26ee588920acc75659c6b1dca67a84148485d31d99f7cffd1ca742c67", &[(0x3070, b"\x57\x14")]),
    row(LostLines, 0x83ed64dd, 18160, (0x341d, 4235), "f84b525381c2285baffd09596547577dd84a65a3aed2936ff66fd60fd51c071d", &[(0x3b80, b"\x57\x14")]),
    row(LostLines, 0xac68011a, 18300, (0x37f3, 3977), "f9acf3861dbfff27b32b2a17287e61a5d32270120b856e210031099a2dd47afa", &[(0x4011, b"\x57\x14")]),
    row(LostLines, 0xf0399f7a, 15593, (0x263c, 4375), "cca0f4ec9f19d7387fe5167c340fbc53f7598859c82123e9f56861e6dc880a20", &[(0x2dcc, b"\x57\x14")]),
    row(LostLines, 0xfd270058, 10925, (0x1af1, 4028), "84a467a1af24a3e512e4f6cb4d80af0247d51e779c9cf6712425b4b77fde8c40", &[(0x210a, b"\x57\x14")]),
    row(LostLines, 0xe27526d0, 194148, (0x75b1, 2728), "703013b2240b74243cd863a854b74d092548a5f42f882ddd92fa360376251fde", &[
        (0x7885, b"\xd7\x32"), (0x7954, b"\xd7\x32"), (0x79ba, b"\xd7\x32"), (0x7a1f, b"\xd7\x32"),
        (0x7ae9, b"\xd7\x32"), (0x7b8e, b"\xd7\x32"), (0x7c5a, b"\xd7\x32"), (0x7d00, b"\xd7\x32"),
        (0x7dcc, b"\xd7\x32"), (0x7e72, b"\xd7\x32"), (0x7f5a, b"\xd7\x32"), (0x802b, b"\xd7\x32"),
    ]),
    row(LostLines, 0xe27526d0, 194148, (0x1ce3f, 2974), "f83f4ca45b72d4265946ea95a54955013120b2f3ecf345a0c53a1b99a3658a24", &[
        (0x1d387, b"\xd7\x32"), (0x1d3d7, b"\xd7\x32"), (0x1d427, b"\xd7\x32"), (0x1d7c2, b"\xd7\x32"),
    ]),
    row(LostLines, 0xe27526d0, 194148, (0x29240, 1602), "f306e7fcc3f8e316ff05e9d701e6bcd3bc4e1a7a92741cd3c637999081abf9d5", &[
        (0x29366, b"\xd7\x32"), (0x293d9, b"\x91"), (0x2942c, b"\x91"), (0x2947f, b"\x91"), (0x294d2, b"\x91"),
        (0x29525, b"\x91"), (0x29578, b"\x91"), (0x295bf, b"\x91"), (0x29606, b"\x91"), (0x29659, b"\x91"),
        (0x296ac, b"\x91"), (0x296ff, b"\x91"), (0x29752, b"\x91"), (0x297a5, b"\x91"), (0x297ec, b"\x91"),
        (0x29830, b"\x91"), (0x29874, b"\x91"),
    ]),
    row(LostLines, 0x541853b2, 846322, (0x2861e, 5704), "baa5199aed40c28945422721a5e208bfc7e0233c53300a5b2eb41758de9cbf75", &[
        (0x28bfb, b"\xd1\x1c"), (0x29086, b"\xd1\x1c"), (0x29511, b"\xd1\x1c"),
    ]),
    moving(LostLines, 0xa21d5243, 502927, (0xfcaa, 849), "eadda34f227b0c979e1b731aadc3eba98aa0b56e96a4686fb2a54c319170dcb4", &[(0xfe6e, 0xfed4, 2), (0xfe78, 0xfede, 6), (0xfed4, 0xfe6e, 2), (0xfede, 0xfe78, 6)], &[]),
    moving(LostLines, 0xcfbacd79, 541192, (0x35b8b, 823), "fd51713ce2a153c982b16e70bba8df1c96771d12869f7efa2552ab533bf2ce33", &[(0x35e6f, 0x35e8d, 22)], &[
        (0x35e85, b"\x20\xa6\xf8\x7a\x08\x89\x82\x89\x89\x82\x89\x1a\x90\x92\x23\x1a\xcd\x11\x2c\x89\xf6\xc2\x85\x94\xa7\xb6\x80\x1e\xb9\x3e\x85\x80\x1e\xb9\x3e\x85\x80\x1e"),
    ]),
    row(MissionMixups, 0x9e9018e1, 182945, (0xe2f1, 1017), "e69e17fe73297325eecd37fff53d15cfb3ca878a89317673f40dc01691dcd5b2", &[
        (0xe5c1, b"\x71"), (0xe5c5, b"\x80\x5f\xe1\xdf"),
    ]),
    row(MissionMixups, 0x9e9018e1, 182945, (0x17f45, 4369), "16f4c138128fcc7e54d98e7dc4e25689a5c3cb0010b62e1b9386edd04fc3faf4", &[
        (0x1825b, b"\x71"), (0x1825f, b"\x80\x5f\xe1\xdf"), (0x189d4, b"\x71"), (0x189d8, b"\x80\x5f\xe1\xdf"),
        (0x18ca2, b"\x71"), (0x18ca6, b"\x80\x5f\xe1\xdf"),
    ]),
    row(MissionMixups, 0x4a01380e, 153144, (0x15784, 818), "1f2f4219a0f0e1da4fd0ddadee8edf08d7d8a14592ece63857f791d91a3988a5", &[
        (0x15a41, b"\x31\x7c\xb6\x7b"),
    ]),
    row(MissionMixups, 0x3401d520, 426790, (0x65153, 1334), "c9d766272f8ba3228d5decbb533ff13a5931eb6be1fa2adf803332d78ce79059", &[
        (0x6556e, b"\x30\x2b\x87\xc7"),
    ]),
    row(MissionMixups, 0x0c5eab74, 107161, (0x10d3d, 597), "a2d2280d7d4f04cb1966fda2cbe1ebbde46825971cfe7498eac6e53c3ab24bce", &[
        (0x10e9b, b"\x7c\x41\x1e\x2b"),
    ]),
    row(MissionMixups, 0x781a4398, 359764, (0x1087c, 641), "9459dae049ee584e405439fa7d587bce35e4bcb1e4c0662c6db16e22afc8a0d5", &[
        (0x10a81, b"\x8c\xf8\x14\x3f"),
    ]),
    row(MissionMixups, 0xe0fa7f78, 210139, (0x1b0be, 3039), "5ea2b1c9ae84843fa6e24da43b2e62b0f7fe8a7ff47f29d8f8aa54d937236cfc", &[
        (0x1bb8e, b"\x0f\x22\x6c\x88"), (0x1bc4c, b"\x2f\xc2\xd5\x15"),
    ]),
    row(MissionMixups, 0x21e8b892, 104946, (0x10ede, 1814), "c4ad4c6cd2d438a493d32edd7d8ec90138a184591c6404dcf3399c63f7487e0a", &[
        (0x1157a, b"\x90\xaa\xbb\xf5"),
    ]),
    row(MissionMixups, 0xc9bd000b, 294610, (0x23dad, 668), "69d3b6414ae49267732b8394baf4b8ebab571dddf2c7ab588022c1fb4a8a00c6", &[
        (0x23fd0, b"\xf4\xf0\x21\x54"),
    ]),
    row(MissionMixups, 0xc9bd000b, 294610, (0x240ee, 536), "48cccb2acd8330530d215a3cd86ca803194b042816049df4947cd801f1d851ba", &[
        (0x24265, b"\x39\x09\xa2\xb8"),
    ]),
    row(MissionMixups, 0x73e0c081, 2206759, (0x12e6f9, 9693), "65bcab8591553d9aad14bda8e3e2c96ed5caf569f2551ab87e3ace087752ea20", &[
        (0x12fd8c, b"\x9a\xa4\x4a\xf9"),
    ]),
    row(MissionMixups, 0x73e0c081, 2206759, (0x130cd6, 8956), "72df57a6622f0e33939bbf0f532889138baac17e9373580ce3c3b4a72aa5c318", &[
        (0x132685, b"\x9a\xa4\x4a\xf9"),
    ]),
    row(MissionMixups, 0x92f98e3a, 22330, (0x15b2, 660), "007ddbf87f5ba565de81aad27e23b910b054d74ce869887f01f8bbe33459c7b5", &[(0x1824, b"\xed")]),
    row(MissionMixups, 0xefa57afc, 88819, (0xd3d2, 439), "40682e70680e142635ab3345951d7c21b3fe2060d4933f5c5eaabb4c18072287", &[(0xd55b, b"\x7d")]),
    row(MissionMixups, 0x713fd424, 89842, (0x12e85, 2775), "49718996ec029eb7e5e971678ee1517591a20a7d02b628dcec4aed8d8eb4f763", &[(0x13033, b"\x79")]),
    row(MissionMixups, 0x21734ac6, 336368, (0xc616, 337), "13fda454bfe41ccd2049fdfd326c1ef5b47e1d634e729aeed9f3bfea501f2598", &[
        (0xc75d, b"\xad\xbb"),
    ]),
    row(MissionMixups, 0x91aeeebb, 339119, (0x44a8a, 7056), "7f9d852f586cd062b48d189f9e4ac47b35fe23643932f121530b885d25f55ee0", &[
        (0x465bc, b"\x87\xf6"),
    ]),
    row(MinigameControls, 0xc8a2cac4, 691246, (0x350e5, 1194), "b41db5e53285607a34811e71d34b1738c4c17d62b3bc9943f7647d1cd8b27f30", &[
        (0x352d9, b"\x2d\x29\x33\x6c"),
    ]),
    row(MinigameControls, 0xc8a2cac4, 691246, (0x52210, 625), "cf06fed17126830b496c24c2dbc2085661391fd5fcba5788ee9bcd19cb11baf6", &[
        (0x5224b, b"\x2d\x29\x33\x6c"),
    ]),
    row(FullPicks, 0x91b50d5d, 335885, (0xa391, 1672), "d4683f6de1ccbc3329a67b19dc15841c39728bfb48c836a8c0c0b543c6a532d1", &[
        (0xa444, b"\x94\x98"), (0xa6dd, b"\x94\x98"),
    ]),
    row(FullPicks, 0x3e3771a3, 376138, (0x12141, 1724), "a5fe5bcaa1efba4d674f6b377e40e78178d5f654a5294bc970d1398595230903", &[
        (0x124fe, b"\xd1\x1c"),
    ]),
    row(FullPicks, 0x5424ac9d, 19825, (0x1dc2, 404), "2a97ac219e8baf2d5df89a25cadd38366bbc8e4ad46d04c90f36bec31f911504", &[(0x1dcb, b"\x4b\x25")]),
    row(FullPicks, 0x7915dfdf, 195132, (0x25323, 14904), "efb8c27e23d4e115a6a499ac044fd38e50feb7cfb949723d034cb25bb14d56cb", &[
        (0x2680f, b"\xd1\x1c"),
    ]),
    row(FullPicks, 0x7f9be28b, 115760, (0x17dba, 751), "177000ba5f96a18df4bd0e382c3ad2606e90d12a83be47cf4a33713befcbf045", &[(0x17e26, b"\x88\xa9")]),
    row(FullPicks, 0x8035bc3a, 384823, (0x3b8d, 11827), "ed24c380b25d844bee218a3c5061823303581b00b02af09ed1769b7a00e0042f", &[(0x3be8, b"\xc5\x2d")]),
    row(FullPicks, 0x8035bc3a, 384823, (0x20b74, 3413), "69e6cbe329002ccaa3b87e1af8ee4e1a9e804e9a4853eb9417fb63787849b495", &[
        (0x20d37, b"\x94\x98"), (0x20e64, b"\x94\x98"),
    ]),
    row(FullPicks, 0xee3186af, 490414, (0xb0eb, 664), "3beb1641a1e53e2fb824472e85a15264a6bfabf034cb9d4ef0330d0750b03b39", &[(0xb176, b"\xd1\x1c")]),
    row(FullPicks, 0xee3186af, 490414, (0x1bc40, 664), "af99be2b5e39b2d8c0327091c66ca4412b98f3b9846b30eb8c7d3878bccccb32", &[(0x1bccb, b"\xd1\x1c")]),
    row(FullPicks, 0xba6a14dc, 32861, (0x2898, 172), "1d9393dcf3ea84f62b89d6eeec6e0ce300684a1736629e24553450da695b908b", &[(0x28c9, b"\x94\x98")]),
    row(FullPicks, 0x54e02ca3, 248721, (0x17ae4, 290), "4ef2409f29aacaf3590f3d100a43b31116144c4518e81aa39ea365abac565e74", &[(0x17b1e, b"\x94\x98")]),
    row(FullPicks, 0x17ca1d94, 3071533, (0x23d73b, 1617), "04323cde03263928b484091f2e4a0d9165da01ed950443e4fe66bb9caaf1684a", &[
        (0x23d966, b"\x00\x00"), (0x23d9b6, b"\x00\x00"),
    ]),
    row(FullPicks, 0x17ca1d94, 3071533, (0x25facb, 957), "d0929d134a8892ce25db2c5a0833b3624daf2c54dddd8cad2d149d6f1cdcfcf3", &[
        (0x25fbc4, b"\x00\x00"), (0x25fd51, b"\x00\x00"),
    ]),
    row(FullPicks, 0x0e8e47d1, 4507087, (0x41301d, 1343), "136fe1b2b62274ae1f754a3751327979dff70fae2e898fa4c7d344f67ad767a9", &[
        (0x4131c3, b"\x00\x00"),
    ]),
    row(FullPicks, 0x0b496285, 269558, (0x1140c, 1390), "00b2c2f579a4f5d3219fc1fc24b6003bbc43b647b61b01c41861bf5736f0144b", &[
        (0x118cd, b"\x00\x00"),
    ]),
    row(FullPicks, 0x36e7f7bd, 362725, (0x2c5d5, 920), "4ce6fd2b3957ab124fc90eac3f532b11263c0adc5f839e268c2f90ec7a5824a4", &[(0x2c93b, b"\x00\x00")]),
    row(FullPicks, 0x50d5cf7b, 587434, (0x1e82d, 581), "cba68426d810bb6a9e475f0fadf2f295549264cffd707d9bdb0b541e11ae1b4b", &[(0x1e9e2, b"\x00\x00")]),
    row(FullPicks, 0x530a87aa, 586151, (0x801e0, 1024), "5d3438d8730673b6029fb9dcc97a15790c5758fa8d97498cdd2116b275e37189", &[
        (0x8058c, b"\x00\x00"),
    ]),
    row(FullPicks, 0x5cbda7ae, 152835, (0x19761, 3526), "ecee669d4710c3e9f185492535a803b88f3fe73670564ef5ab321d205966a6e3", &[
        (0x199aa, b"\x00\x00"),
    ]),
    row(FullPicks, 0x66ed5774, 414940, (0x3a39, 730), "b27e2bc11d74a86616471f5e11bd0364e6b64c2e47155d2de2125c2657fd3923", &[(0x3c1c, b"\x00\x00")]),
    row(FullPicks, 0x71bd9cf7, 499925, (0x588d, 592), "49ae24d709eb73562a5df37448efc90a964ee0f830e7dd8a8d49c36ff426d687", &[(0x5928, b"\x00\x00")]),
    row(FullPicks, 0x71bd9cf7, 499925, (0x24d09, 3079), "397ec122d48a4ad6982175a30e0e04332122fc284629b08052f5806b411ccaa6", &[
        (0x25649, b"\x00\x00"),
    ]),
    row(FullPicks, 0x87478ab6, 399589, (0x34378, 280), "a4670ba8e6216407d3ff2e334229793eca352717a4187f211d4bea725feefdbd", &[(0x34404, b"\x00\x00")]),
    row(FullPicks, 0x87478ab6, 399589, (0x34518, 70), "344ca08dae6fcfc59324a10ed6a79108ee74805ebb04e7913b0b937dc3afe684", &[(0x34526, b"\x00\x00")]),
    row(FullPicks, 0x99a94129, 780424, (0x6bd6b, 1778), "b1ae16a45befd8e97a49281c7437da86650ff415921d3de597b760190e302868", &[
        (0x6c3b4, b"\x00\x00"),
    ]),
    row(FullPicks, 0xa38f3719, 638284, (0x10082, 458), "faaeea2c8477852dfa2de9daff7baea192a31bd9b2cd00e025b5115770727eac", &[(0x101f2, b"\x00\x00")]),
    row(FullPicks, 0xb87825f4, 381901, (0x19407, 640), "7df19e5ba8d08d5659518ec095ae5bf59e2649acc507e1d080bb51d93ae43499", &[(0x1964e, b"\x00\x00")]),
    row(FullPicks, 0xb87825f4, 381901, (0x1c108, 373), "776bb245736ee3f7f10c6d34828115e1adcf19b2be009b05b17d39a64e14200e", &[(0x1c23c, b"\x00\x00")]),
    row(FullPicks, 0xb87825f4, 381901, (0x1c27d, 1309), "01f03fa875a256c11884f71dc13a673ad6aae5262a5695088ac35dff0bb2c762", &[
        (0x1c759, b"\x00\x00"),
    ]),
    row(FullPicks, 0xb87825f4, 381901, (0x1c79a, 1671), "03ea4f2cf4887cdb51bd5f77fdc4c9bb873195488938a1036273d4917fb66d0c", &[
        (0x1cdda, b"\x00\x00"),
    ]),
    row(FullPicks, 0xe4553628, 73444, (0x6951, 551), "6d52cb556a3c79da8368fafc4f5465cf8c307a75176355c6f8968d08bb91ffb5", &[(0x6b3d, b"\x00\x00")]),
    row(StuckMoments, 0xcf4876ea, 449215, (0x5438c, 2888), "ee74f3b72cc5ebd5332c66bba83364fc4022b771cec91f64c468cd2be36c4b5d", &[
        (0x546e9, b"\x1a\x90"),
    ]),
    row(StuckMoments, 0x0e8e47d1, 4507087, (0x3e8bd, 242), "86386647681cf52a5bed76baf26ba8a45c8a44f7cdb73720e8120927b051f4e0", &[
        (0x3e901, b"\x1a\x90"),
    ]),
    row(SleepScene, 0x08d17348, 10298695, (0x4f662b, 925), "bf6fb061b43469c22f42cbc90e0f1675a38c612e8841625cf0c4f4ebae1676fe", &[
        (0x4f6754, b"\x57\x14"),
    ]),
    row(HideoutRemark, 0x719ec040, 19095, (0x37d4, 4299), "0f980f0d055cb2cf7892baf5b87f8f03a7e92ef23705446025eed519bc6ed901", &[
        (0x3f41, b"\x57\x14"),
    ]),
    row(MiddleLift, 0x9e9018e1, 182945, (0x17f45, 4369), "16f4c138128fcc7e54d98e7dc4e25689a5c3cb0010b62e1b9386edd04fc3faf4", &[
        (0x1888a, b"\x71"), (0x1888e, b"\x80\x5f\xe1\xdf"),
    ]),
    row(ThirdMood, 0x0e8e47d1, 4507087, (0x77446, 365), "627f7c5ccde08c2fb17e51325d05adb99db8312e52639999b6c31d686382ae27", &[
        (0x77569, b"\x94\x98"),
    ]),
    row(WaterLevel, 0x17ca1d94, 3071533, (0xcde34, 177), "72c8c33b15037352b4b46e274843b90985fce6bf06a2da80f3c47b1bcbdb4fd1", &[
        (0xcde69, b"\x94\x98"),
    ]),
    row(MovedFurniture, 0xe01162b1, 120026, (0x12dc9, 4365), "9912f59aa43acb53b01de07847c1043c4faec7ab8ab834b83314eb96bb73450c", &[
        (0x13b8f, b"\x93\x9f\xe6\x22"), (0x13dbf, b"\x93\x9f\xe6\x22"),
    ]),
    row(TvCall, 0x08d17348, 10298695, (0x988ef6, 108), "eee3f6aab39dae7694bbec423502b1392856b8ebe1256a495528c044a44ce23b", &[
        (0x988efe, b"\x51\x3b\x30"),
    ]),
    row(WantedLimit, 0x0b496285, 269558, (0x1914d, 208), "2d75e164719793be8583a836becafda73e78280206cde10d8f93af020eef3ced", &[
        (0x1915e, b"\x0e\xa1"),
    ]),
    row(WantedLimit, 0x0b496285, 269558, (0x1bfdc, 510), "522f0417006fcdede919b3bf1e7363fc318d05400c995194a3dcdb3962da7ae3", &[
        (0x1bff0, b"\x0e\xa1"),
    ]),
    row(WantedLimit, 0x0b496285, 269558, (0x324ac, 2353), "0edc45242de7c1b3643da0b2e8e328ec2bb8b3501912ea86df1b145829a6a667", &[
        (0x32799, b"\x0e\xa1"), (0x32ab7, b"\x0e\xa1"),
    ]),
    row(WantedLimit, 0x0b496285, 269558, (0x32ddd, 423), "2e2c79dcbb7ddfe64df4f5f9d37309cae137362d87e9b76b84c71a711556ddf5", &[
        (0x32e67, b"\x0e\xa1"),
    ]),
    row(WantedLimit, 0x0b496285, 269558, (0x35969, 3365), "2cadf8630a1a930be231167f2fa7ef4181f1c3e4b44fbf41777db35ab300aca5", &[
        (0x35cc8, b"\x0e\xa1"),
    ]),
    row(WantedLimit, 0xedfb7f73, 327182, (0x1e23, 306), "ceac984d6e62b3713a5dc0ff7d9fd2b853c8004c1ac17bfbe5b00ac14e7396fd", &[(0x1e3b, b"\x0e\xa1")]),
    row(WantedLimit, 0xedfb7f73, 327182, (0x35f55, 2084), "a4e2e93a7fe512887d7cea114f23d3faebe46c86a4af0cc617c0cfd755c41e0d", &[
        (0x363d7, b"\x0e\xa1"),
    ]),
    row(WantedLimit, 0xedfb7f73, 327182, (0x45608, 2653), "1d8b345162a3f8b06d6ef5e5f8d3531226527c80530c82b5d10ecd0c647e8bd8", &[
        (0x45a1b, b"\x0e\xa1"),
    ]),
    row(WantedLimit, 0xedfb7f73, 327182, (0x4c656, 3504), "f5289853b121ec8c695a375d232f133e745aca6ff4fb638466057cc221a150e1", &[
        (0x4ce45, b"\x0e\xa1"),
    ]),
    row(WantedLimit, 0x713fd424, 89842, (0xdae4, 813), "760eb4ee8c2fee33d3ee84562ee3c80cb7b3a1d122f2c066a570b9309f6078d3", &[(0xdb1a, b"\x0e\xa1")]),
    row(WantedLimit, 0x4fa9b1f3, 209666, (0x161a, 327), "1f85f0896a87c043d5b9e9ea6c8269e764cd05e98942e280db16dc2b131a74a9", &[(0x161d, b"\x0e\xa1")]),
    row(WantedLimit, 0x4fa9b1f3, 209666, (0x318b1, 3760), "bb37d180263ce336df9de12ea53723c98810bfc2c8edde87c676ddc73c73a7c9", &[
        (0x31a30, b"\x0e\xa1"),
    ]),
    row(WantedLimit, 0xb5ddd565, 348978, (0x3b566, 1711), "cbc73fa6ddefdbfb47c2af054b9a87848441ae5d8c6a2eff0e97aac857471eec", &[
        (0x3b981, b"\x0e\xa1"),
    ]),
    row(WantedLimit, 0x99a94129, 780424, (0xa4881, 3389), "2de1b822bee519f321f11a3944264c0be91c298c4968f4837479ce4a54451078", &[
        (0xa505f, b"\x0e\xa1"),
    ]),
    row(WantedLimit, 0xcf622c02, 175527, (0x1e11b, 292), "611c28f8a7d141ee154aa1f9152d9d472a67f9d62fefd6ba840583099ce2d49f", &[
        (0x1e136, b"\x0e\xa1"),
    ]),
    row(WantedLimit, 0x974213cc, 669879, (0x67e5c, 1899), "2c4ae37f1db455c065bdaa36f540f38fb2ad81ecd7c61674521a9b247b9a169c", &[
        (0x67ea8, b"\x0e\xa1"),
    ]),
    row(HideoutTalks, 0x719ec040, 19095, (0x37d4, 4299), "0f980f0d055cb2cf7892baf5b87f8f03a7e92ef23705446025eed519bc6ed901", &[
        (0x3a3e, b"\x1a\x90"),
    ]),
    row(HideoutTalks, 0x83ed64dd, 18160, (0x341d, 4235), "f84b525381c2285baffd09596547577dd84a65a3aed2936ff66fd60fd51c071d", &[
        (0x3686, b"\x1a\x90"),
    ]),
    row(HideoutTalks, 0x217ef147, 18245, (0x2ffe, 4330), "b18f01cf2312143be753e771541df99663b0a5b7d03991141ea3ffbb53916965", &[
        (0x32c1, b"\x1a\x90"),
    ]),
    row(HideoutTalks, 0xac68011a, 18300, (0x37f3, 3977), "f9acf3861dbfff27b32b2a17287e61a5d32270120b856e210031099a2dd47afa", &[
        (0x3a11, b"\x1a\x90"),
    ]),
    row(HideoutTalks, 0xf0399f7a, 15593, (0x263c, 4375), "cca0f4ec9f19d7387fe5167c340fbc53f7598859c82123e9f56861e6dc880a20", &[
        (0x27bb, b"\x1a\x90"),
    ]),
    row(HideoutTalks, 0xfd270058, 10925, (0x1af1, 4028), "84a467a1af24a3e512e4f6cb4d80af0247d51e779c9cf6712425b4b77fde8c40", &[
        (0x1c20, b"\x1a\x90"),
    ]),
    row(SecondGroup, 0x83742d90, 360666, (0xfee0, 258), "60c744195c7186a90a4fca8097a5af053fa40756f7b2bb6deae55b4df5e51524", &[(0xff80, b"\x2d")]),
    row(OwnDispute, 0x33cd097c, 555973, (0x27bca, 879), "ff36ab6e96d18e2fea96fcd34da2a8c0f93e9deb5ffc1993609fa05c4a6ff8c5", &[
        (0x27f16, b"\x11\x5e"),
    ]),
    row(OwnDispute, 0x33cd097c, 555973, (0x283a5, 842), "fbeeaad6b41c3a1cb152ffe4f77080baa61a743cfe58449b190da3a48775e9a5", &[(0x286cc, b"\xc1")]),
    // The numbers that follow the frame time (`time.rs`).
    row(Time, 0xcf4876ea, 449215, (0x3c51d, 1934), "bab68eb0c22a6942ea1b949ede7892dcd9dc862675ed827ced992fccc0f8df8c", &[(0x3cb32, b"\xe8\x5e\x85")]),
    row(Time, 0xab0000a4, 48617, (0x8d3f, 6716), "69421e51eb9d199f8d1d1ce8a6a563b808e6493d6006a81d0ae584d1fa43b2fb", &[
        (0x92ec, b"\xe8\x5e\xe0"), (0x9300, b"\xe8\x5e\xe0"),
    ]),
    row(Time, 0x4dfbab10, 30918, (0x2167, 1608), "d728fc6f4b29a4e82427efc27e1d8e9cbdbe334bbebd42334981b3334fbfea84", &[(0x2731, b"\xe8\x5e\x4f")]),
    row(Time, 0x974213cc, 669879, (0x1e4, 1440), "f7c8b4ab456f1591ec8fc22804eb47610ead73e178c840cd7b2afdd877014bc8", &[
        (0x3e5, b"\xef\x4d\xaa\x94\xa7\xb6"), (0x491, b"\xef\x4d\x11\x94\xa7\xb6"),
        (0x53d, b"\xef\x4d\x7c\x94\xa7\xb6"), (0x5e9, b"\xef\x4d\xdb\x94\xa7\xb6"),
        (0x695, b"\xef\x4d\x46\x94\xa7\xb6"), (0x73e, b"\xef\x4d\xad\x94\xa7\xb6"),
    ]),
    row(Time, 0x704bf457, 48297, (0xa092, 1299), "3caf42ab0f09e48bb77c0c975f9d04dde0f9a36afc61f136283abf46903612e2", &[
        (0xa46d, b"\xe8\x5e\x39"), (0xa478, b"\xe8\x5e\xa4"), (0xa483, b"\xef\x4d\x03\x94\xa7\xb6"),
        (0xa582, b"\xef\x4d\x6e\x94\xa7\xb6"),
    ]),
    row(Time, 0xc7f64ce1, 90460, (0x10a87, 4246), "264f700a195761edd13c15ba11374a78a0e716f8f223e1b3d31871a987031d4b", &[
        (0x11314, b"\xef\x4d\xd5\x94\xa7\xb6"),
    ]),
    row(Time, 0x17ca1d94, 3071533, (0x1b3092, 331), "174c7c637a4502384da0d1168a3e3b7ad1a8192ee1e8b7a8287f460ad4e5d027", &[(0x1b3113, b"\xe8\x5e\x30")]),
    row(Time, 0x17ca1d94, 3071533, (0x25043a, 696), "a60883e8a513f1929add0e4eb8e6e418c6c9f22b4891d39ca3867ceb98fe75e6", &[(0x2504bb, b"\xe8\x5e\x30")]),
    row(Time, 0xee3186af, 490414, (0x20595, 750), "178df3e7c36a758c107de7a0dd1652ecb5a6d1bec79d953555dfbbec6b8a38eb", &[(0x20804, b"\xe8\x5e\x4f")]),
    row(Time, 0x238addf2, 49113, (0x8ba2, 743), "89384782fd0486857a6eb3cf308b5cf5edd3be525bc5c14f0d4b0b46770b39bf", &[(0x8e55, b"\xe8\x5e\xcc")]),
    row(Time, 0xae520239, 96175, (0x15520, 230), "92cc739f8807eec649431553372329064de49c4e98dfd876ceecd91f324acfd3", &[(0x155c0, b"\xe8\x5e\x2b")]),
    row(Time, 0x6c653e50, 803698, (0x9e0bb, 150), "1cbeb1dd0c14d0b64359561e1f76db75528a2d76c1c3f7acb059d734b2e2bf08", &[
        (0x9e0e1, b"\xe8\x5e\x85"), (0x9e0f7, b"\xe8\x5e\x85"),
    ]),
    row(Time, 0x359b4f78, 406401, (0x4302a, 297), "15f1c087ab8554b9245ae5c04a05c1d0fc7b45fe6f9f11f32156b8d46b48ebd3", &[(0x4310e, b"\xe8\x5e\x96")]),
    row(Time, 0x359b4f78, 406401, (0x61ab7, 2314), "e8e98c25de70cbe6cc1623fc1b8740c737310e3f661708970c3fd98f5371c68d", &[
        (0x61f34, b"\xe8\x5e\xfd"), (0x61f91, b"\xe8\x5e\x58"),
    ]),
    row(Time, 0x0fd9b621, 36207, (0x57a0, 815), "8e1fec9ec92d42fbd941bfca1d8dc108682dc95cad9b666a3d60d48fd6e70053", &[
        (0x5859, b"\xef\x4d\xc7\x94\xa7\xb6"),
    ]),
    row(Time, 0x0fd9b621, 36207, (0x5acf, 751), "63d406316f4824b1c59f48c247134ee3e7d863300b4a08e70478411ad8a4c43d", &[
        (0x5b88, b"\xef\x4d\xc7\x94\xa7\xb6"),
    ]),
    row(Time, 0xcf4876ea, 449215, (0x2b77e, 702), "09ed53f526e03f6e8dd7903aaec249088a54f81dda70e983f49467c0cadd24f7", &[
        (0x2b936, b"\xef\x4d\x22\x94\xa7\xb6"),
    ]),
    row(Time, 0x73e0c081, 2206759, (0x6fedb, 3255), "94f0860fb50bab24b320df533197ace2abd539553b60030672afa37e1c5f4c57", &[
        (0x709a8, b"\xef\x4d\x89\x94\xa7\xb6"),
    ]),
    row(Time, 0x73e0c081, 2206759, (0x64ce9, 644), "40fb893fcfa342ea32192a5fcb99d5263d659f29014497eef32b353625976717", &[
        (0x64f4d, b"\xef\x4d\xf4\x94\xa7\xb6"),
    ]),
    row(Time, 0x73e0c081, 2206759, (0x64f6d, 389), "4a028e4c57fb6a89f16a4cdfcceda2df25c363892527e56942a41918554a29ad", &[
        (0x650d2, b"\xef\x4d\xf4\x94\xa7\xb6"),
    ]),
    row(Time, 0x7937ee84, 809342, (0x2f327, 371), "bdbf8121c7399371e2a4e4b10ace3757ade6f7db90b829da0914fba776655082", &[
        (0x2f473, b"\xef\x4d\xf4\x94\xa7\xb6"),
    ]),
    row(Time, 0x7937ee84, 809342, (0x30053, 766), "65ca42fec90e5554d5777bf9240738759090a83c3cbc61df4bc0ab7602742a6b", &[
        (0x3032a, b"\xef\x4d\xf4\x94\xa7\xb6"),
    ]),
    row(Time, 0x7937ee84, 809342, (0x30351, 393), "502ed77bfc67169ba0019b8a3129a9a4064af9dde357c09b627f70389f43333a", &[
        (0x304ba, b"\xef\x4d\xf4\x94\xa7\xb6"),
    ]),
    row(Time, 0xe991e78d, 444732, (0x18472, 878), "a3b08a822795d22319c50ffe38389fa7657a159bede458ab9a1dbb1d6f25da00", &[
        (0x18711, b"\xef\x4d\xcb\x94\xa7\xb6"),
    ]),
    row(Time, 0xe991e78d, 444732, (0x1fccd, 1080), "eb9bff8bd7e6cf0b62386e13720631c692220a1ebb9d8d63de357bd40ada7310", &[
        (0x1fe51, b"\xef\x4d\xf4\x94\xa7\xb6"),
    ]),
    row(Time, 0xe991e78d, 444732, (0x44061, 1497), "347f1bc1fb030fdfd6aff98fe996637dced732eae35ff9ba133e886c4bb5cfb6", &[
        (0x44386, b"\xef\x4d\xf4\x94\xa7\xb6"),
    ]),
    row(Time, 0xe991e78d, 444732, (0x500c2, 357), "851e09ea62e3099cb625c84f31094c9f12314eae3a2bd78126dd0cc3388491a7", &[
        (0x50207, b"\xef\x4d\xf4\x94\xa7\xb6"),
    ]),
    row(Time, 0xe991e78d, 444732, (0x50227, 386), "5c1ac70b183017c65b226c2c88279e860cdcc0ecafa66cc6eb010c8c0e9c0180", &[
        (0x50389, b"\xef\x4d\xf4\x94\xa7\xb6"),
    ]),
    row(Time, 0xb4a14a2f, 339698, (0x8456, 1051), "fd6a0aceb526c5320f93eb36550c8607b999d4314b356a6dccf8229cd4b1650a", &[
        (0x8678, b"\xef\x4d\x89\x94\xa7\xb6"), (0x8730, b"\xef\x4d\x53\x94\xa7\xb6"),
        (0x874a, b"\xef\x4d\xbe\x94\xa7\xb6"),
    ]),
    row(Time, 0xb4a14a2f, 339698, (0xc680, 1066), "a829d01ca1e5b6e4d2643f8e7041273eff8455a6b80fb5d5f17e1cf40e144789", &[
        (0xca7a, b"\xef\x4d\xf4\x94\xa7\xb6"),
    ]),
    row(Time, 0xb4a14a2f, 339698, (0x33fda, 502), "9dbe45cb33a786432e81f007dfc5b9e3d8e0c7b418e4030a28ae30871e0f37b1", &[
        (0x341a9, b"\xef\x4d\xf4\x94\xa7\xb6"),
    ]),
    row(Time, 0xfedf9406, 231593, (0x38e8, 1820), "e7c2f9a7b6cdd4e64f7bedfb05eb3783ebaca4b015c3273daf3fdddd868a5886", &[
        (0x3b2e, b"\xef\x4d\x25\x94\xa7\xb6"), (0x3bd1, b"\xef\x4d\x80\x94\xa7\xb6"),
        (0x3c38, b"\xef\x4d\x80\x94\xa7\xb6"), (0x3ed8, b"\xef\x4d\x80\x94\xa7\xb6"),
        (0x3f3c, b"\xef\x4d\x80\x94\xa7\xb6"), (0x3f62, b"\xef\x4d\xc7\x94\xa7\xb6"),
        (0x3f88, b"\xef\x4d\xef\x94\xa7\xb6"), (0x3fe6, b"\xef\x4d\x25\x94\xa7\xb6"),
    ]),
    row(Time, 0xfedf9406, 231593, (0x2e7e4, 4585), "25bf6cee74457253279f7ef4e624895fec569611bbc73b9b8c9d516f14f0188f", &[
        (0x2eeb2, b"\xef\x4d\x25\x94\xa7\xb6"), (0x2eecb, b"\xef\x4d\xf4\x94\xa7\xb6"),
    ]),
    row(Time, 0xd8fde5e2, 390094, (0x18edf, 2117), "78108f1f75c08dfd64aa44124534dc87e5d33731dbcd7c5466cdcb4a5e048e70", &[
        (0x1965f, b"\xef\x4d\x4a\x94\xa7\xb6"),
    ]),
    row(Time, 0xd8fde5e2, 390094, (0x31041, 1392), "f4213e075795d68c526fa53b6a292934f9c82aca05bf33c6b1ae2a11d856c2fc", &[
        (0x31417, b"\xef\x4d\x4a\x94\xa7\xb6"), (0x314b1, b"\xef\x4d\x4a\x94\xa7\xb6"),
        (0x3152b, b"\xef\x4d\x4a\x94\xa7\xb6"),
    ]),
    row(Time, 0xd8fde5e2, 390094, (0x4d5d7, 1405), "139f9cd4fa81869537d8e1df8f9ee668ac0819b5f1382884941a91700e7ad338", &[
        (0x4daa3, b"\xef\x4d\xb1\x94\xa7\xb6"),
    ]),
    row(Time, 0xd5eff4b9, 41548, (0x3d08, 346), "37d8e05c5cf0f0bfe7dc4f9d223f2f2f890cffe82cafcdf2258bc4ec216c454b", &[
        (0x3e49, b"\xef\x4d\x25\x94\xa7\xb6"),
    ]),
    row(Time, 0xd5eff4b9, 41548, (0x3e62, 260), "d6973508a9065bfe11e00d7d9af040af0be89a99b9cfec65eac91ebd739cb96a", &[
        (0x3f50, b"\xef\x4d\x25\x94\xa7\xb6"),
    ]),
    row(Time, 0x232799fc, 105385, (0x5aa, 183), "f6792b0ed3102d511f536b96f80d1af9c222ba4b95aac88fec656638f696c47e", &[
        (0x5d6, b"\xef\x4d\x1c\x94\xa7\xb6"), (0x60a, b"\xef\x4d\x1c\x94\xa7\xb6"),
    ]),
    row(Time, 0x0b496285, 269558, (0x33382, 4980), "4f13b19979b17ed36a81ee54bc98e54df01a3e729b65d44b277efa5ecd055407", &[
        (0x33d6a, b"\xef\x4d\x7b\x94\xa7\xb6"), (0x33d80, b"\xef\x4d\x7b\x94\xa7\xb6"),
    ]),
    row(Time, 0x22b017c9, 221046, (0x1fabe, 2796), "e1b86d8a1c75887babb678f1fa39bc1294123275b62d44e37f51b84afd5ef6d5", &[
        (0x2037f, b"\xef\x4d\x4a\x94\xa7\xb6"),
    ]),
    row(Time, 0xd8ead8ed, 122538, (0x9606, 654), "937e9271e746ce528a0dd13bb350bd7fff6cf5ee5de12ecd98840103b43dcdcd", &[
        (0x96ba, b"\xef\x4d\x4d\x94\xa7\xb6"), (0x974b, b"\xef\x4d\x4d\x94\xa7\xb6"),
        (0x983e, b"\xef\x4d\x4d\x94\xa7\xb6"),
    ]),
    row(Time, 0xd8ead8ed, 122538, (0xf4a1, 261), "4211ba85a3ea5cb958b48781799c9f9707f182d2d21b02e14a7c200cce7ba6fc", &[
        (0xf519, b"\xef\x4d\xe6\x94\xa7\xb6"),
    ]),
    row(Time, 0x91247c37, 424291, (0x73af, 441), "4163787fc33d5da000fc9e245515160237cd4769d892efc7e60b331ce1840bde", &[
        (0x742d, b"\xef\x4d\xe6\x94\xa7\xb6"), (0x7433, b"\xef\x4d\xd9\x94\xa7\xb6"),
    ]),
    row(Time, 0xc734c960, 808312, (0x3683d, 1148), "99cdb6454f2e97ab7aadaf57eb839021f89e9c3d589c0b9a882a0f012772c20c", &[
        (0x36a93, b"\xef\x4d\xe6\x94\xa7\xb6"), (0x36a99, b"\xef\x4d\xd9\x94\xa7\xb6"),
    ]),
    row(Time, 0xc734c960, 808312, (0x3931b, 507), "e1b0ab2a180c4b128ffcf3075994e9a12385d666609d55aea18dfbd801b284b6", &[
        (0x39400, b"\xef\x4d\x44\x94\xa7\xb6"),
    ]),
    row(Time, 0x1ad09e00, 484431, (0x5a68, 507), "228c02ea54a5d7c4a9a639e6ebe7d3eb31a3fd04029ebb2908047f30f0c873cd", &[
        (0x5b4d, b"\xef\x4d\xa3\x94\xa7\xb6"),
    ]),
    row(Time, 0xa65f57a9, 246778, (0x299e2, 3375), "5066fb503be7e0ce0b686e017b213a251313ed04c7409435c3cd2f5d31ccc3f2", &[
        (0x2a1ef, b"\xef\x4d\x0e\x94\xa7\xb6"), (0x2a207, b"\xef\x4d\x25\x94\xa7\xb6"), (0x2a22c, b"\xef\x4d\x75\x94\xa7\xb6"),
    ]),
    row(Time, 0x1cce7d2b, 103431, (0x8cee, 865), "34aee36f1ea7cc3ace3d93054815e77f29e4ce8a3029d39e78d78a0e8c4977f0", &[
        (0x8ee8, b"\xef\x4d\x3f\x94\xa7\xb6"), (0x9027, b"\xef\x4d\xa3\x94\xa7\xb6"),
    ]),
    row(Time, 0x21193d88, 356153, (0x4bb7d, 150), "242317375c8a27aeee16fb95d459b9933b638a13c6ff8ef80bcb245dd27e4dcc", &[
        (0x4bba3, b"\xe8\x5e\x85"), (0x4bbb9, b"\xe8\x5e\x85"),
    ]),
    row(Time, 0xa21d5243, 502927, (0x6441b, 150), "7de4d0cd25a6ab776845c979a4676d8fe8745e819e813efdb0c29288ea75ec76", &[
        (0x64441, b"\xe8\x5e\x85"), (0x64457, b"\xe8\x5e\x85"),
    ]),
    row(Time, 0xc8a2cac4, 691246, (0x8bca3, 150), "ec279ce73fd1c45d3492d02469d7e18c940a7c1de1b84a3a18da333e2dfdad75", &[
        (0x8bcc9, b"\xe8\x5e\x85"), (0x8bcdf, b"\xe8\x5e\x85"),
    ]),
    row(Time, 0xca7a0f25, 16344, (0xc26, 219), "f717a8954bc4031bd72752b3b5797efd2c5da8c249594ce7bc916fdaec0e77fb", &[
        (0xc51, b"\xef\x4d\x75\x94\xa7\xb6"), (0xcb4, b"\xef\x4d\x75\x94\xa7\xb6"),
    ]),
    row(Time, 0x774bf99e, 109459, (0x2749, 323), "3df7be06af97ca6b8d4b829da77a0a4830a661a9e9f803e72fa4a2d17965fd56", &[
        (0x277d, b"\xef\x4d\x75\x94\xa7\xb6"), (0x2800, b"\xef\x4d\x75\x94\xa7\xb6"),
    ]),
    row(Time, 0xfb6941c8, 254879, (0x10731, 286), "d43933c4857a427a155d158c25947df965d144127220bfc3087fc6d98c2fcece", &[
        (0x10765, b"\xef\x4d\x75\x94\xa7\xb6"), (0x107e8, b"\xef\x4d\x75\x94\xa7\xb6"),
    ]),
    row(Time, 0x05dfeea1, 258253, (0x6f31, 286), "b490b30ff3e364fdc3213f27f9e4c2084ab774181fa46c4bc28392b7b55396e7", &[
        (0x6f65, b"\xef\x4d\x75\x94\xa7\xb6"), (0x6fe8, b"\xef\x4d\x75\x94\xa7\xb6"),
    ]),
    row(Time, 0x05dfeea1, 258253, (0x214cb, 6027), "f65aace66ee1df1f4e51dafb532850b6ebc9de225c2b303ad678af003c4a2c56", &[
        (0x221a8, b"\xef\x4d\x75\x94\xa7\xb6"), (0x221cc, b"\xef\x4d\x75\x94\xa7\xb6"),
    ]),
    row(Time, 0xfedf9406, 231593, (0x341d6, 1399), "f980ed019d86c587c9e0655fc023592972846cfbd42e8ce8e5379e0daefa7814", &[
        (0x34634, b"\xef\x4d\x75\x94\xa7\xb6"),
    ]),
    row(Time, 0xfedf9406, 231593, (0x34d67, 3865), "7b519100151641b979504e0a38e44c5f361b30c16ec9df6154b4eb169efd5882", &[
        (0x356b7, b"\xef\x4d\x25\x94\xa7\xb6"),
    ]),
    row(Time, 0x73e0c081, 2206759, (0x90eff, 540), "cae4288c5824783375102ba9b61930c7640f239a4833d622b949728879d2b900", &[
        (0x910e0, b"\xef\x4d\x7b\x94\xa7\xb6"),
    ]),
    row(Time, 0x80b5a349, 139013, (0x1e148, 5175), "cdb19144b9fa85718ccf4312eb3a12e1fb434e8edf95c1776573ed4fc817ad37", &[
        (0x1f287, b"\xef\x4d\x1c\x94\xa7\xb6"),
    ]),
    row(Time, 0x557d0eb1, 189832, (0x13619, 3723), "f16cfbc5cac120b24cabaaec7d07065e92eab16f1c569af8b599f6d249edfcba", &[
        (0x13bd8, b"\xef\x4d\x7b\x94\xa7\xb6"),
    ]),
    row(Time, 0x584fb364, 64442, (0x781f, 1355), "4f7ae2bd3a37b5939220a749f94866692678d31f445596c26e787a1eedb773fc", &[
        (0x7b69, b"\xef\x4d\xd0\x94\xa7\xb6"),
    ]),
    row(Time, 0x0d200fdc, 178128, (0x16512, 1488), "3cee6aabe7c652d74a27d6e7418406baadd7a1f4debe5ec06031ddda2c17a167", &[
        (0x1695e, b"\xef\x4d\xef\x94\xa7\xb6"),
    ]),
    row(Time, 0xb5ddd565, 348978, (0x21abf, 611), "74011da23d7b2ecb5078d893e5c7f291e6024e2e8c8546d52cacc8b4d8c79f2e", &[
        (0x21c74, b"\xef\x4d\x9a\x94\xa7\xb6"),
    ]),
    row(Time, 0x8035bc3a, 384823, (0x13df9, 438), "0cbd14e283db0eff08fb63460e98e2fc98dbe17b6c3fdf24b778b01958376de5", &[
        (0x13eb7, b"\xef\x4d\x01\x94\xa7\xb6"),
    ]),
    row(Time, 0x1b8bd131, 717556, (0x6b511, 212), "658c619bbbddf014fcfd6fd9498e02829ea78c879da2848a5d4a8e2dd1f9b56c", &[
        (0x6b525, b"\xef\x4d\xe6\x94\xa7\xb6"), (0x6b533, b"\xef\x4d\xe6\x94\xa7\xb6"),
    ]),
    row(Time, 0x9edaab12, 2350285, (0x19382b, 1025), "477356050555a6a8bb21b693dda44e307cfa718b51f281831509b8776e8d6220", &[
        (0x193a8a, b"\xef\x4d\x4a\x94\xa7\xb6"),
    ]),
    row(Time, 0x9edaab12, 2350285, (0x1ef941, 834), "33b55402771b7ef0b44ffa9112d3f879f697a7879528def245e2a206ff66fb6f", &[
        (0x1efa2e, b"\xef\x4d\x25\x94\xa7\xb6"),
    ]),
    row(Time, 0x9edaab12, 2350285, (0x911aa, 799), "6ab29eaf02b2febd575eaaac861b9621a2b7d5f8e0d912c797e9be1de8bfa3be", &[
        (0x91439, b"\xef\x4d\xb1\x94\xa7\xb6"),
    ]),
    row(Time, 0x9edaab12, 2350285, (0x911aa, 799), "6ab29eaf02b2febd575eaaac861b9621a2b7d5f8e0d912c797e9be1de8bfa3be", &[
        (0x91227, b"\xef\x4d\x7b\x94\xa7\xb6"),
    ]),
];
