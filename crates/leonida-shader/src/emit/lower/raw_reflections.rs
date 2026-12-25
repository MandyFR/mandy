//! The instructions a program of the reflections' second translation has in place of the title's
//! ([`super::super::raw_reflections`]: which, where and why).
//!
//! Adapted from GPL-3.0-or-later ports (docs/credits.md).

use super::*;
use crate::emit::raw_reflections::*;

/// What is left to change in the program being lowered.
#[derive(Default, Debug, PartialEq, Eq)]
pub(super) struct Changes {
    /// The program, where it is made its second way ([`is_raw`]); 0: nothing is changed.
    hash: u64,
    /// A bit for each change made: all of them must be ([`Changes::all_made`]).
    made: u8,
    /// Whether the program counts the places of its pixels in whole numbers.
    whole: bool,
}

impl Changes {
    pub(super) fn of_this_program() -> Self {
        let hash = crate::emit::by_hash::current_hash();
        Self { hash: if is_raw(hash) { hash } else { 0 }, made: 0, whole: counts_whole(hash) }
    }

    fn wanted(&self) -> u8 {
        match self.hash {
            OPAQUE | OPAQUE_SSR => 0b111,
            WATER | WATER_SSR => 0b011,
            CULL => 0b001,
            MATERIAL => 0xff,
            _ => 0,
        }
    }

    /// An error where an instruction to change was not met.
    pub(super) fn all_made(&self) -> Result<(), Stop> {
        if self.made == self.wanted() { Ok(()) } else { Err(unsupported(0, "a program of the reflections of another shape")) }
    }
}

impl Lower<'_> {
    /// The instruction at byte `at` of the program's code.
    fn at(&self, at: usize) -> Result<(Site, &Inst), Why> {
        let blocks = &self.x.p.blocks;
        let of = |(b, block): (usize, &crate::ir::Block)| Some((b, block.insts.iter().position(|i| i.machine.offset == at)?));
        let (b, i) = blocks.iter().enumerate().find_map(of).ok_or("a program of the reflections of another shape")?;
        Ok(((b, i), &blocks[b].insts[i]))
    }

    /// What `reg` holds where the instruction at byte `at` reads it.
    fn read_at(&mut self, at: usize, reg: Reg) -> Result<V, Why> {
        let value = self.at(at)?.1.read(reg).ok_or("a program of the reflections of another shape")?;
        self.i32_of(value)
    }

    /// The dword `byte` bytes into the constants the scalar load at byte `at` reads.
    fn constant_at(&mut self, at: usize, byte: i32) -> Result<V, Why> {
        let (site, load) = self.at(at)?;
        let mut load = load.clone();
        let Fields::Smem { offset, .. } = &mut load.fields else {
            return Err("a program of the reflections of another shape");
        };
        *offset = byte;
        // (Its own lowering, whose registers go here and not to the program's.)
        let before = self.taken.replace(Vec::new());
        let done = self.smem_lowered(&load, site);
        let words = std::mem::replace(&mut self.taken, before).unwrap_or_default();
        done?;
        match words[..] {
            [word] => Ok(word),
            _ => Err("a program of the reflections of another shape"),
        }
    }

    /// Behind a whole-number operation of three operands: the opaque rays' place in their table (a
    /// 128 x 128 tile), moved by the frame.
    pub(super) fn reflections_place(&mut self, inst: &Inst, place: V) -> Result<V, Why> {
        let hash = self.reflections.hash;
        let here = opaque(hash).is_some_and(|of| of.place == inst.machine.offset);
        let Some(of) = rays(hash).filter(|_| here && inst.name() == "v_and_or_b32") else {
            return Ok(place);
        };
        let (at, reg) = of.frame;
        let frame = self.read_at(at, reg)?;
        self.reflections.made |= 0b100;
        let c = self.cur;
        let m = &mut self.s.m;
        // (Eight frames a step: the title's own pattern goes round in the eight.)
        let (three, seven, side) = (m.i32(3), m.i32(7), m.i32(127));
        let step = m.bin(c, Bin::LShr, frame, three);
        let step = m.bin(c, Bin::And, step, seven);
        let [across, down] = [37, 89].map(|by| {
            let by = m.i32(by);
            m.bin(c, Bin::Mul, step, by)
        });
        let x = m.bin(c, Bin::Add, place, across);
        let x = m.bin(c, Bin::And, x, side);
        let y = m.bin(c, Bin::LShr, place, seven);
        let y = m.bin(c, Bin::Add, y, down);
        let y = m.bin(c, Bin::And, y, side);
        let y = m.bin(c, Bin::Shl, y, seven);
        Ok(m.bin(c, Bin::Or, y, x))
    }

    /// What tells a ray of the water from the others: the word of the table its random numbers come
    /// from with its place there, and the thread's own number.
    fn water_ray(&mut self, inst: &Inst, table: usize) -> Result<(V, V), Why> {
        const SHAPE: Why = "a program of the reflections of another shape";
        let load = self.at(table)?.1;
        let vector = |r: &&(Reg, Value)| matches!(r.0, Reg::V(_));
        let word = inst.reads.iter().find(vector).filter(|r| load.writes.contains(r)).ok_or(SHAPE)?.1;
        let index = load.reads.iter().find(vector).ok_or(SHAPE)?.1;
        if load.name() != "buffer_load_format_x" {
            return Err(SHAPE);
        }
        let (word, index) = (self.i32_of(word)?, self.i32_of(index)?);
        let Val::I32(group) = self.compute_id("groupId.i32", 94, 0) else {
            return Err(SHAPE);
        };
        let thread = self.s.op(self.s.entry, "flattenedThreadIdInGroup.i32", Attr::ReadNone, self.s.t.i32, 96, &[]);
        let c = self.cur;
        let m = &mut self.s.m;
        let (golden, eight) = (m.i32(0x9e37_79b9), m.i32(8));
        let x = m.bin(c, Bin::Mul, word, golden);
        let x = m.bin(c, Bin::Add, x, index);
        let y = m.bin(c, Bin::Shl, group, eight);
        Ok((x, m.bin(c, Bin::Add, y, thread)))
    }

    /// Behind a byte made a float: one of a ray's two random numbers, from -0.5 up to 255.5 as the
    /// byte and the title's own spread over it are, by three numbers hashed into three (PCG3D).
    pub(super) fn reflections_ray(&mut self, inst: &Inst, byte: V) -> Result<V, Why> {
        let hash = self.reflections.hash;
        let Some(of) = rays(hash) else {
            return Ok(byte);
        };
        let Some(which) = of.bytes.iter().position(|&at| at == inst.machine.offset) else {
            return Ok(byte);
        };
        if inst.name() != ["v_cvt_f32_ubyte0", "v_cvt_f32_ubyte1"][which] {
            return Err("a program of the reflections of another shape");
        }
        let (x, y) = if let Some(opaque) = opaque(hash) {
            let [x, y] = [10, 11].map(|v| self.read_at(opaque.pixel, Reg::V(v)));
            let attempt = self.read_at(opaque.attempt.0, opaque.attempt.1)?;
            let c = self.cur;
            let sixteen = self.s.m.i32(16);
            let attempt = self.s.m.bin(c, Bin::Shl, attempt, sixteen);
            (self.s.m.bin(c, Bin::Xor, x?, attempt), y?)
        } else {
            self.water_ray(inst, of.table)?
        };
        let frame = self.read_at(of.frame.0, of.frame.1)?;
        let picture = self.constant_at(of.constants, 0x308)?;
        self.reflections.made |= 1 << which;
        let c = self.cur;
        let f32t = self.s.t.f32;
        let m = &mut self.s.m;
        let sixteen = m.i32(16);
        let frame = m.bin(c, Bin::Shl, frame, sixteen);
        let z = m.bin(c, Bin::Xor, picture, frame);
        let (mul, add) = (m.i32(1_664_525), m.i32(1_013_904_223));
        let mut v = [x, y, z].map(|a| {
            let a = m.bin(c, Bin::Mul, a, mul);
            m.bin(c, Bin::Add, a, add)
        });
        for round in 0..2 {
            for (i, j, k) in [(0, 1, 2), (1, 2, 0), (2, 0, 1)] {
                let p = m.bin(c, Bin::Mul, v[j], v[k]);
                v[i] = m.bin(c, Bin::Add, v[i], p);
            }
            if round == 0 {
                v = v.map(|a| {
                    let high = m.bin(c, Bin::LShr, a, sixteen);
                    m.bin(c, Bin::Xor, a, high)
                });
            }
        }
        // (24 bits: as many as a float has.)
        let eight = m.i32(8);
        let bits = m.bin(c, Bin::LShr, v[which], eight);
        let u = m.cast(c, Cast::UiToFp, bits, f32t);
        let scale = m.f32((256.0f32 / 16_777_216.0).to_bits());
        let half = m.f32((-0.5f32).to_bits());
        let u = m.bin(c, Bin::Mul, u, scale);
        Ok(m.bin(c, Bin::Add, u, half))
    }

    /// Behind a compare: a ray the budget would leave out is kept, and a material's dots go.
    pub(super) fn reflections_compare(&mut self, inst: &Inst, answer: V) -> Result<V, Why> {
        let at = inst.machine.offset;
        match self.reflections.hash {
            CULL if at == CULL_KEEPS && inst.name() == "v_cmpx_ne_u32" => {
                let kind = self.read_at(CULL_KIND, Reg::S(6))?;
                self.reflections.made |= 1;
                let c = self.cur;
                let three = self.s.m.i32(3);
                let ours = self.s.m.cmp(c, pred::IULT, kind, three);
                let kept = self.s.m.bool(true);
                Ok(self.s.m.select(c, ours, kept, answer))
            }
            MATERIAL if inst.name() == "v_cmp_gt_f32" => {
                let Some(dot) = MATERIAL_DOTS.iter().position(|&d| d == at) else {
                    return Ok(answer);
                };
                let share = self.fsrc(inst, 0)?;
                self.reflections.made |= 1 << dot;
                let one = self.s.m.f32(1.0f32.to_bits());
                Ok(self.s.m.cmp(self.cur, pred::OGE, share, one))
            }
            _ => Ok(answer),
        }
    }

    /// The whole number of a pixel's place where `v_cvt_u32_f32` is about to make it of the float
    /// `at` the title counted it in ([`count_places_whole`]).
    pub(super) fn reflections_whole_place(&mut self, name: &str, at: V, guard: Option<V>) -> Option<V> {
        if !self.reflections.whole || name != "v_cvt_u32_f32" {
            return None;
        }
        let (words, pixel) = self.s.m.float_place(at, guard)?;
        let c = self.cur;
        let pixel = self.s.m.cast(c, Cast::FpToUi, pixel, self.s.t.i32);
        let words = self.s.m.i32(words);
        Some(self.s.m.bin(c, Bin::Mul, pixel, words))
    }
}
