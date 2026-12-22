//! What a compiled shader says of itself: its bindings, its wave size, its features and its signatures, read from the
//! parts of its container.

/// A register range the root signature must hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub kind: Kind,
    pub register: u32,
    pub space: u32,
    /// `u32::MAX` for an unbounded range.
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Sampler,
    Constants,
    Read,
    Write,
}

/// An element of an input or output signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub index: u32,
    /// The component type: 1 uint, 2 int, 3 float.
    pub component: u32,
    pub register: u32,
    pub mask: u8,
}

#[derive(Debug, Default)]
pub struct Shader {
    pub bindings: Vec<Binding>,
    /// `[WaveSize(n)]`, 0 where the shader asks for none.
    pub wave: u32,
    /// Whether it uses ray queries (ray tracing tier 1.1).
    pub rays: bool,
    pub barycentrics: bool,
    pub inputs: Vec<Element>,
    pub outputs: Vec<Element>,
}

/// Bits of the features a shader asks for (`D3D_SHADER_REQUIRES_*`).
const BARYCENTRICS: u32 = 0x2_0000;
const RAYTRACING_TIER_1_1: u32 = 0x10_0000;

/// `None` where `file` is no whole container.
pub fn read(file: &[u8]) -> Option<Shader> {
    if file.get(..4)? != b"DXBC" {
        return None;
    }
    let mut shader = Shader::default();
    for i in 0..word(file, 28)? as usize {
        let at = word(file, 32 + 4 * i)? as usize;
        let part = file.get(at + 8..)?.get(..word(file, at + 4)? as usize)?;
        match file.get(at..at + 4)? {
            b"PSV0" => (shader.bindings, shader.wave) = validation(part)?,
            b"SFI0" => {
                let asked = word(part, 0)?;
                (shader.rays, shader.barycentrics) = (asked & RAYTRACING_TIER_1_1 != 0, asked & BARYCENTRICS != 0);
            }
            b"ISG1" => shader.inputs = signature(part)?,
            b"OSG1" => shader.outputs = signature(part)?,
            _ => {}
        }
    }
    Some(shader)
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The pipeline validation part: the size of the runtime information and itself (the wave lanes expected are its words 4
/// and 5), then the count of the bindings, the size of one, and them.
fn validation(part: &[u8]) -> Option<(Vec<Binding>, u32)> {
    let info = word(part, 0)? as usize;
    let (least, most) = (word(part, 4 + 16)?, word(part, 4 + 20)?);
    let wave = if least == most { least } else { 0 };
    let count = word(part, 4 + info)? as usize;
    if count == 0 {
        return Some((Vec::new(), wave));
    }
    let size = word(part, 8 + info)? as usize;
    let bindings = (0..count).map(|i| {
        let at = 12 + info + i * size;
        let (first, last) = (word(part, at + 8)?, word(part, at + 12)?);
        Some(Binding {
            kind: match word(part, at)? {
                1 => Kind::Sampler,
                2 => Kind::Constants,
                3..=5 => Kind::Read,
                6..=9 => Kind::Write,
                _ => return None,
            },
            space: word(part, at + 4)?,
            register: first,
            count: if last == u32::MAX { u32::MAX } else { last.checked_sub(first)? + 1 },
        })
    });
    Some((bindings.collect::<Option<_>>()?, wave))
}

fn signature(part: &[u8]) -> Option<Vec<Element>> {
    let first = word(part, 4)? as usize;
    (0..word(part, 0)? as usize)
        .map(|i| {
            let at = first + 32 * i;
            let name = part.get(word(part, at + 4)? as usize..)?;
            let end = name.iter().position(|&b| b == 0)?;
            Some(Element {
                name: String::from_utf8_lossy(&name[..end]).to_ascii_uppercase(),
                index: word(part, at + 8)?,
                component: word(part, at + 16)?,
                register: word(part, at + 20)?,
                mask: *part.get(at + 24)?,
            })
        })
        .collect()
}

/// Whether a vertex shader that writes `outputs` can be linked with a pixel shader that reads `inputs`: each input at its
/// place, but those the rasterizer makes.
pub fn links(outputs: &[Element], inputs: &[Element]) -> bool {
    inputs.iter().filter(|e| !matches!(e.name.as_str(), "SV_ISFRONTFACE" | "SV_BARYCENTRICS")).all(|input| {
        outputs.iter().any(|output| {
            (&output.name, output.index, output.component, output.register)
                == (&input.name, input.index, input.component, input.register)
                && output.mask & input.mask == input.mask
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A container of one part.
    fn container(name: &[u8; 4], part: &[u32]) -> Vec<u8> {
        let mut file = b"DXBC".to_vec();
        file.extend([0; 24]);
        for w in [1, 36] {
            file.extend(u32::to_le_bytes(w));
        }
        file.extend(name);
        file.extend((part.len() as u32 * 4).to_le_bytes());
        file.extend(part.iter().flat_map(|w| w.to_le_bytes()));
        file
    }

    #[test]
    fn the_bindings_and_the_wave_size_are_read() {
        // 24 bytes of runtime information, then two bindings of 16 bytes.
        let part = [24, 0, 0, 0, 0, 32, 32, 2, 16, 2, 0, 1, 1, 4, 1, 248, u32::MAX];
        let shader = read(&container(b"PSV0", &part)).unwrap();
        assert_eq!(shader.wave, 32);
        assert_eq!(
            shader.bindings,
            [
                Binding { kind: Kind::Constants, register: 1, space: 0, count: 1 },
                Binding { kind: Kind::Read, register: 248, space: 1, count: u32::MAX },
            ]
        );
        assert_eq!(read(&container(b"PSV0", &[24, 0, 0, 0, 0, 0, u32::MAX, 0])).unwrap().wave, 0, "none asked for");
    }

    #[test]
    fn the_features_are_seen_and_a_cut_file_is_refused() {
        let file = container(b"SFI0", &[0x10_4000, 0]);
        let asked = |file: &[u8]| read(file).map(|s| (s.rays, s.barycentrics));
        assert_eq!(asked(&file), Some((true, false)));
        assert_eq!(asked(&container(b"SFI0", &[0x2_4000, 0])), Some((false, true)));
        assert!(read(&file[..file.len() - 4]).is_none());
        assert!(read(b"PK").is_none());
    }

    #[test]
    fn a_vertex_shader_links_only_with_each_input_at_its_place() {
        let element = |name: &str, register, mask| Element { name: name.into(), index: 0, component: 3, register, mask };
        let outputs = [element("SV_POSITION", 0, 15), element("TEXCOORD", 1, 15)];
        assert!(links(&outputs, &[element("TEXCOORD", 1, 7), element("SV_BARYCENTRICS", 9, 7)]));
        assert!(!links(&outputs, &[element("TEXCOORD", 2, 7)]));
        assert!(!links(&outputs[..1], &outputs));
    }
}
