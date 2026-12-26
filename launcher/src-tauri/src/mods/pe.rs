//! What a `.dll` or `.asi` says of itself, read from its bytes: nothing of it is loaded or run, and Windows is not asked
//! about it either. Every offset comes from a file nobody checked, so each read stays inside the bytes there are.

/// The machine the game runs on (x64).
pub const X64: u16 = 0x8664;
/// The most libraries read from a file: far more than any mod names.
const MOST_IMPORTS: usize = 512;
const LONGEST_NAME: usize = 260;

#[derive(Debug, PartialEq, Eq)]
pub struct Image {
    pub machine: u16,
    /// A library, not a program.
    pub library: bool,
    /// .NET code: loading it runs nothing of it.
    pub managed: bool,
    /// The libraries Windows must find before it loads this one.
    pub imports: Vec<String>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?)).ok()
}

/// `None` for bytes that are not a Windows library or program.
pub fn read(bytes: &[u8]) -> Option<Image> {
    if !bytes.starts_with(b"MZ") {
        return None;
    }
    let pe = u32_at(bytes, 0x3c)?;
    if bytes.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let coff = pe + 4;
    let (machine, sections) = (u16_at(bytes, coff)?, usize::from(u16_at(bytes, coff + 2)?));
    let (optional_size, flags) = (usize::from(u16_at(bytes, coff + 16)?), u16_at(bytes, coff + 18)?);
    let optional = coff + 20;
    let mut image = Image { machine, library: flags & 0x2000 != 0, managed: false, imports: Vec::new() };
    if u16_at(bytes, optional)? != 0x20b {
        // Not a 64-bit file: the caller has nothing more to ask of it.
        return Some(image);
    }
    let table = optional + optional_size;
    let offset = |rva: usize| {
        (0..sections).find_map(|index| {
            let at = table + index * 40;
            let (start, size, raw) = (u32_at(bytes, at + 12)?, u32_at(bytes, at + 16)?, u32_at(bytes, at + 20)?);
            let into = rva.checked_sub(start).filter(|into| *into < size)?;
            raw.checked_add(into)
        })
    };
    let directories = u32_at(bytes, optional + 108)?;
    let directory = |index: usize| if index < directories { u32_at(bytes, optional + 112 + index * 8) } else { Some(0) };
    image.managed = directory(14)? != 0;
    let imports = directory(1)?;
    if imports == 0 {
        return Some(image);
    }
    let first = offset(imports)?;
    for index in 0..MOST_IMPORTS {
        let name = u32_at(bytes, first + index * 20 + 12)?;
        if name == 0 {
            break;
        }
        let text = bytes.get(offset(name)?..)?;
        let end = text.iter().take(LONGEST_NAME).position(|byte| *byte == 0)?;
        image.imports.push(std::str::from_utf8(&text[..end]).ok()?.to_owned());
    }
    Some(image)
}

/// A library that asks for `imports`, made of headers alone.
#[cfg(test)]
pub fn sample(machine: u16, flags: u16, imports: &[&str]) -> Vec<u8> {
    let mut bytes = vec![0_u8; 0x200];
    let mut put = |at: usize, value: &[u8]| bytes[at..at + value.len()].copy_from_slice(value);
    put(0, b"MZ");
    put(0x3c, &0x40_u32.to_le_bytes());
    put(0x40, b"PE\0\0");
    put(0x44, &machine.to_le_bytes());
    put(0x46, &1_u16.to_le_bytes());
    put(0x54, &240_u16.to_le_bytes());
    put(0x56, &flags.to_le_bytes());
    put(0x58, &(if machine == X64 { 0x20b_u16 } else { 0x10b }).to_le_bytes());
    put(0x58 + 108, &16_u32.to_le_bytes());
    if !imports.is_empty() {
        put(0x58 + 112 + 8, &0x1000_u32.to_le_bytes());
    }
    let section = 0x58 + 240;
    let mut table = vec![0_u8; (imports.len() + 1) * 20];
    for (index, name) in imports.iter().enumerate() {
        let at = u32::try_from(0x1000 + table.len()).unwrap();
        table[index * 20 + 12..index * 20 + 16].copy_from_slice(&at.to_le_bytes());
        table.extend(name.bytes().chain([0]));
    }
    put(section + 12, &0x1000_u32.to_le_bytes());
    put(section + 16, &u32::try_from(table.len()).unwrap().to_le_bytes());
    put(section + 20, &0x200_u32.to_le_bytes());
    bytes.extend(table);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_library_says_its_machine_and_what_it_asks_for() {
        let image = read(&sample(X64, 0x2002, &["KERNEL32.dll", "SampleHook.dll"])).unwrap();
        assert_eq!((image.machine, image.library, image.managed), (X64, true, false));
        assert_eq!(image.imports, ["KERNEL32.dll", "SampleHook.dll"]);
        assert!(!read(&sample(X64, 0x0002, &[])).unwrap().library, "a program");
        assert_eq!(read(&sample(0x14c, 0x2002, &[])).unwrap().machine, 0x14c);
        assert!(read(b"not a library").is_none());
    }

    /// Cut anywhere, or with any of its bytes at its largest, a file is read or refused: never past its end.
    #[test]
    fn a_damaged_file_is_never_read_past_its_end() {
        let whole = sample(X64, 0x2002, &["KERNEL32.dll", "SampleHook.dll"]);
        for end in 0..whole.len() {
            let _ = read(&whole[..end]);
        }
        for at in 0..whole.len() {
            for wide in [1, 2, 4] {
                let mut bytes = whole.clone();
                let end = (at + wide).min(bytes.len());
                bytes[at..end].fill(0xff);
                let _ = read(&bytes);
            }
        }
    }
}
