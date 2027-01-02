// The entries of `by_hash::MOVED`: data only, read by the code there (which says what
// an entry means); not part of the translator's identity (`crate::sources`): each
// program's cache key takes what applies to it (`crate::emit::rules_for`).
&[
    // A lens's pictures (binoculars, scopes) on a screen wider than 16:9. Each is square, and
    // the title spreads it over the screen's width: its rows are picked at height / width
    // about the middle, so on 32:9 it is twice as large as on 16:9 and its rim leaves the
    // picture's smeared ends in sight. Here both coordinates are divided about the middle by
    // m = min(1, height / width * 16 / 9): the picture keeps the size it has on a 16:9 screen
    // of this height. At 16:9 and narrower m is 1. New are the coordinates' words alone;
    // the console's leading words, which do nothing, make the room.
    // black around a lens, edge carried on, under a mask (4feb144b)
    Moved {
        len: 448,
        fnv: 0xbebc0b7fcb19f686,
        from: 0,
        to: 0x100,
        parts: &[
            New(&[0xbf800000, 0xbf800000, 0xbf800000, 0xbf800000, 0xbf800000]),
            Own(0x6, 0x21),
            New(&[
                0xd5070005, 0x00003218, 0x0e020aff, 0x3fe38e39, 0x1e0202f2, 0x7e025501,
                0x060404f1, 0x0e040302, 0x060404f0, 0x060000f1, 0x0e000300, 0x0e000b00,
                0x060000f0, 0x06060408, 0x060c0009,
            ]),
            Own(0x27, 0x2a),
            Own(0x2d, 0x30),
            Own(0x31, 0x34),
            New(&[0x060e000d, 0x0608040c]),
            Own(0x3a, 0x40),
        ],
    },
    // a lens's picture, clear outside, under a mask (c5ed13ea)
    Moved {
        len: 448,
        fnv: 0x3c4272770e90b152,
        from: 0,
        to: 0xf8,
        parts: &[
            New(&[0xbf800000, 0xbf800000, 0xbf800000, 0xbf800000, 0xbf800000]),
            Own(0x6, 0x21),
            New(&[
                0xd5070005, 0x00003218, 0x0e020aff, 0x3fe38e39, 0x1e0202f2, 0x7e025501,
                0x060404f1, 0x0e040302, 0x060404f0, 0x060000f1, 0x0e000300, 0x0e000b00,
                0x060000f0, 0x06060408, 0x060c0009,
            ]),
            Own(0x27, 0x2a),
            Own(0x2d, 0x30),
            Own(0x31, 0x34),
            New(&[0x0606000d, 0x0604040c]),
            Own(0x3a, 0x3e),
        ],
    },
    // a lens's picture, edge carried on (768b3b09)
    Moved {
        len: 384,
        fnv: 0x4e838529bccc0319,
        from: 0,
        to: 0xb0,
        parts: &[
            Own(0x6, 0x1a),
            New(&[
                0xd5070005, 0x00001208, 0x0e020aff, 0x3fe38e39, 0x1e0202f2, 0x7e025501,
                0x060404f1, 0x0e040302, 0x060404f0, 0x060000f1, 0x0e000300, 0x0e000b00,
                0x060000f0, 0x0606000b,
            ]),
            Own(0x1f, 0x23),
            New(&[0xbe8b0380]),
            Own(0x27, 0x2c),
        ],
    },
    // the picture put back under a mask (d7754b8e)
    Moved {
        len: 448,
        fnv: 0xe58a7edc2d951432,
        from: 0,
        to: 0xbc,
        parts: &[
            New(&[0xbf800000]),
            Own(0x6, 0x17),
            New(&[0xf4080308]),
            Own(0x1b, 0x1d),
            New(&[0xf4240386]),
            Own(0x1e, 0x23),
            New(&[
                0xd5070002, 0x00001e0e, 0x0e0204ff, 0x3fe38e39, 0x1e0202f2, 0x7e025501,
                0x06060ef1, 0x0e060303, 0x060606f0, 0x06080cf1, 0x0e080304, 0x0e080504,
                0x060808f0, 0x06060608, 0x06080809, 0xb00801b6,
            ]),
            Own(0x2a, 0x2e),
        ],
    },
    // a lens's bent picture (9932994f)
    Moved {
        len: 1088,
        fnv: 0x034d950b8851e23d,
        from: 0,
        to: 0x118,
        parts: &[
            New(&[
                0xbf800000, 0xbf800000, 0xbf800000, 0xbf800000, 0xbf800000, 0xbf800000,
                0xbf800000,
            ]),
            Own(0x6, 0x28),
            New(&[
                0xd5070005, 0x00006a34, 0x0e0c0aff, 0x3fe38e39, 0x1e0c0cf2, 0x7e0c5506,
                0x061608f1, 0x0e160d0b, 0x061616f0, 0x061a14f1, 0x0e1a0d0d, 0x0e1a0b0d,
                0x061a1af0,
            ]),
            Own(0x28, 0x2a),
            New(&[0x060e1608, 0x06101a09]),
            Own(0x32, 0x34),
            New(&[0x06101a0b, 0x060e160a]),
            Own(0x3a, 0x3c),
            New(&[0x06101a0d, 0x060e160c, 0xbe8c047e]),
            Own(0x43, 0x46),
        ],
    },
    // a lens's picture, clear outside (67f588b1)
    Moved {
        len: 384,
        fnv: 0x9c59a45ae5beea9b,
        from: 0,
        to: 0xb0,
        parts: &[
            Own(0x6, 0x1a),
            New(&[
                0xd5070005, 0x00001208, 0x0e020aff, 0x3fe38e39, 0x1e0202f2, 0x7e025501,
                0x060404f1, 0x0e040302, 0x060404f0, 0x060000f1, 0x0e000300, 0x0e000b00,
                0x060000f0, 0x0606000b,
            ]),
            Own(0x1f, 0x23),
            New(&[0xbe8b0380]),
            Own(0x27, 0x2c),
        ],
    },
    // black around a lens, clear outside (d70ec263)
    Moved {
        len: 384,
        fnv: 0xce9121cb8767210d,
        from: 0,
        to: 0xb0,
        parts: &[
            Own(0x6, 0x1a),
            New(&[
                0xd5070005, 0x00001208, 0x0e020aff, 0x3fe38e39, 0x1e0202f2, 0x7e025501,
                0x060404f1, 0x0e040302, 0x060404f0, 0x060000f1, 0x0e000300, 0x0e000b00,
                0x060000f0, 0x0606000b,
            ]),
            Own(0x1f, 0x23),
            New(&[0xbe8b0380]),
            Own(0x27, 0x2c),
        ],
    },
    // black around a lens, edge carried on (640b1ce3)
    Moved {
        len: 384,
        fnv: 0x54225e9e732407da,
        from: 0,
        to: 0xb0,
        parts: &[
            Own(0x6, 0x1a),
            New(&[
                0xd5070005, 0x00001208, 0x0e020aff, 0x3fe38e39, 0x1e0202f2, 0x7e025501,
                0x060404f1, 0x0e040302, 0x060404f0, 0x060000f1, 0x0e000300, 0x0e000b00,
                0x060000f0, 0x0606000b,
            ]),
            Own(0x1f, 0x23),
            New(&[0xbe8b0380]),
            Own(0x27, 0x2c),
        ],
    },
    // black around a lens, clear outside, under a mask (48753c13)
    Moved {
        len: 448,
        fnv: 0x06b98b8b3e29bc83,
        from: 0,
        to: 0x100,
        parts: &[
            New(&[0xbf800000, 0xbf800000, 0xbf800000, 0xbf800000, 0xbf800000]),
            Own(0x6, 0x21),
            New(&[
                0xd5070005, 0x00003218, 0x0e020aff, 0x3fe38e39, 0x1e0202f2, 0x7e025501,
                0x060404f1, 0x0e040302, 0x060404f0, 0x060000f1, 0x0e000300, 0x0e000b00,
                0x060000f0, 0x06060408, 0x060c0009,
            ]),
            Own(0x27, 0x2a),
            Own(0x2d, 0x30),
            Own(0x31, 0x34),
            New(&[0x060e000d, 0x0608040c]),
            Own(0x3a, 0x40),
        ],
    },
    // a lens's picture, edge carried on, under a mask (0fe2a2b5)
    Moved {
        len: 448,
        fnv: 0x045086e41b2cf679,
        from: 0,
        to: 0xf8,
        parts: &[
            New(&[0xbf800000, 0xbf800000, 0xbf800000, 0xbf800000, 0xbf800000]),
            Own(0x6, 0x21),
            New(&[
                0xd5070005, 0x00003218, 0x0e020aff, 0x3fe38e39, 0x1e0202f2, 0x7e025501,
                0x060404f1, 0x0e040302, 0x060404f0, 0x060000f1, 0x0e000300, 0x0e000b00,
                0x060000f0, 0x06060408, 0x060c0009,
            ]),
            Own(0x27, 0x2a),
            Own(0x2d, 0x30),
            Own(0x31, 0x34),
            New(&[0x0606000d, 0x0604040c]),
            Own(0x3a, 0x3e),
        ],
    },
    // The blur around a lens: its mask is spread like the lens's pictures above, by a scale and
    // an offset the title gives (1, height / width), and gets the same m from them. Room: the
    // leading words, the loop's alignment, and two literals that a register already holds.
    // blur under a mask, along a row (a8c15d25)
    Moved {
        len: 832,
        fnv: 0x8ef316e9ad1b1c54,
        from: 0,
        to: 0x260,
        parts: &[
            New(&[0xbf800000]),
            Own(0x6, 0x20),
            New(&[
                0x7e0a5403, 0x0e0a0a02, 0x0e0a0aff, 0x3f100000, 0x200a0af2, 0xd54b0000,
                0x03c20af1, 0xd54b0001, 0x04021f05, 0x56002105, 0xd54b0003, 0x002a0202,
                0xd54b0002, 0x002e0003,
            ]),
            Own(0x24, 0x43),
            New(&[0xbf880007, 0xb0280092, 0xbea9031d]),
            Own(0x47, 0x4d),
            New(&[0xbf880049]),
            Own(0x4e, 0x64),
            New(&[0xbf88002f]),
            Own(0x65, 0x6c),
            New(&[0xbe8a031e]),
            Own(0x6e, 0x73),
            New(&[0xbf820001, 0x87fe1608]),
            Own(0x78, 0x97),
            New(&[0xbf85ffdf]),
        ],
    },
    // blur under a mask, along a column (467e87cc)
    Moved {
        len: 832,
        fnv: 0x8dcbda3bf141feb8,
        from: 0,
        to: 0x260,
        parts: &[
            New(&[0xbf800000]),
            Own(0x6, 0x20),
            New(&[
                0x7e0a5403, 0x0e0a0a02, 0x0e0a0aff, 0x3f100000, 0x200a0af2, 0xd54b0000,
                0x03c20af1, 0xd54b0001, 0x04021f05, 0x56002505, 0xd54b0003, 0x002a0202,
                0xd54b0004, 0x002e0003,
            ]),
            Own(0x24, 0x42),
            New(&[0xbf880008, 0xb0280092, 0xbea9031d]),
            Own(0x46, 0x4d),
            New(&[0xbf880049]),
            Own(0x4e, 0x64),
            New(&[0xbf88002f]),
            Own(0x65, 0x6c),
            New(&[0xbe8a031e]),
            Own(0x6e, 0x73),
            New(&[0xbf820001, 0x87fe1608]),
            Own(0x78, 0x97),
            New(&[0xbf85ffdf]),
        ],
    },
    // a camera's sign added to the picture (46cb8297)
    // The "PAUSE" of the phone's camera on a screen wider than 16:9: its picture stands in the
    // 16:9 middle (`leonida-wide` `overlays`: the scale across it, s16, is then above 1) and its
    // edges are carried on to the sides. Its first 31 columns of 2048 are the bright noise of a
    // tape's edge; the picture starts after them there, so that they are not carried on.
    Moved {
        len: 1280,
        fnv: 0x00d9bd1b642960bf,
        from: 0,
        to: 0x88,
        parts: &[
            New(&[0xbf800000]),
            Own(0x6, 0x22),
            New(&[0xd54b8000, 0x03ddec10, 0x0e0000ff, 0x3c780000, 0x20080900]),
        ],
    },
    // The maps of the simulated water near the player, 64 metres wide, have 512 texels a side at every setting, and the simulation 128, 256, 512 or 1024 cells.
    // Three programs take the side of a cell for that of a texel, which is so at high alone: what looks a height up finds it at a quarter or half of the way
    // or twice as far, and what makes the maps has the water rise and fall at a quarter or half of its speed or twice as fast. Now a side under a metre is an
    // eighth of one. The coarse square around has 256 of both with a metre each, and stays as it is.
    // (What looks up rounds the square's corner to whole cells, as the title moves it: that stays, and the corner is counted in texels behind it, v3, as the
    // square's width is, v2. s34 is the side of both axes, which the title takes them for in places, too. Its jump past everything is six words longer.)
    Moved { len: 1344, fnv: 0xb06d1baa0343e836, from: 0, to: 0x2a8, parts: &[
        Own(0x6, 0x10), New(&[0xbf85011a]), Own(0x11, 0x29), New(&[0x7e005422, 0x7e040c20, 0x7e0c0c21, 0x0e0a0422, 0x0e2e0c23]), Own(0x2f, 0x30),
        New(&[0x0e080001]), Own(0x31, 0x36), New(&[0xbf0af222, 0x852222ff, 0x3e000000, 0x7e005422, 0x7e025422, 0x0e040b00, 0x0e060107]), Own(0x36, 0x86),
        New(&[0x06262c22]), Own(0x87, 0xa9), New(&[0x06222c22]),
    ] }, // 92b4790e
    // (What makes them asks behind it whether a cell has half a metre or more: so the side stays, and s[100:101], nobody's there, have the texel's.)
    Moved { len: 1920, fnv: 0x0bcb69d0dda18705, from: 0, to: 0x4b0, parts: &[
        New(&[0xbf800000]), Own(0x6, 0x126), New(&[0xbf0af202, 0x856402ff, 0x3e000000, 0x856503ff, 0x3e000000, 0x7e145464]), Own(0x127, 0x12b), New(&[0x7e125465]),
    ] }, // d98ec8f2
    Moved { len: 1920, fnv: 0x7b3e56e4bb5493c9, from: 0, to: 0x4b4, parts: &[
        New(&[0xbf800000]), Own(0x6, 0x129), New(&[0xbf0af202, 0x856402ff, 0x3e000000, 0x856503ff, 0x3e000000, 0x7e145464]), Own(0x12a, 0x12c), New(&[0x7e125465]),
    ] }, // ee153b91
]
