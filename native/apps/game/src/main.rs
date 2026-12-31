//! `leonida-native <what>`:
//!
//! * `play <the game's exe>`: plays the game with this engine, and makes what that needs first ([`play`]).
//! * `prepare <the game's exe>`: makes what that needs, its pipelines too, and starts no game.
//! * `card`: which card of this PC it would draw with, or what each lacks.
//! * `pc-program <the game's exe> <the PC program> [<the version's name>]`: makes the game's program into one Windows starts
//!   (`leonida_native_pc::system::program`, docs/PC_SYSTEM.md). The new file belongs beside `leonida_native.dll`, in which it begins, and stays on this
//!   computer: it is the player's own game.
mod kept;
mod play;

use std::path::Path;
use std::process::ExitCode;

use leonida_native_pc::system::program;
use leonida_native_pc::{render, title};

/// Microsoft's runtime this program asks its questions of: the one the game's program gets (`build.rs` exports both).
#[unsafe(no_mangle)]
#[used]
pub static D3D12SDKVersion: u32 = program::D3D12_VERSION;
#[unsafe(no_mangle)]
#[used]
pub static D3D12SDKPath: Text = Text(c".\\D3D12\\".as_ptr());

/// An address others read.
#[repr(transparent)]
pub struct Text(*const std::ffi::c_char);
// SAFETY: a text of the program's own, which nobody writes.
unsafe impl Sync for Text {}

fn main() -> ExitCode {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let what = arguments.first().and_then(|what| what.to_str()).unwrap_or_default();
    let done = match (what, arguments.get(1..).unwrap_or_default()) {
        ("play", [exe]) => return play::play(exe.as_ref(), false).into(),
        ("prepare", [exe]) => return play::play(exe.as_ref(), true).into(),
        ("textures", [exe, gigabytes, only @ ..]) if only.len() < 3 => {
            // (`all`: every texture, and not only those that take long.)
            let every = only.first().is_some_and(|word| word == "all");
            play::textures(exe.as_ref(), gigabytes, only[usize::from(every)..].first().and_then(|only| only.to_str()), every)
        }
        ("card", []) => render::enough(|can| eprintln!("{can}")).map(|card| {
            card.passed.iter().for_each(|why| eprintln!("passed over: {why}"));
            println!("{}, programs for {}", card.name, card.kind);
        }),
        ("pc-program", [exe, out]) => make(exe.as_ref(), out.as_ref(), ""),
        ("pc-program", [exe, out, name]) => make(exe.as_ref(), out.as_ref(), &name.to_string_lossy()),
        _ => {
            eprintln!("leonida-native play|prepare <the game's {}> | textures <the game's exe> <GB at the most> [all] [<part of a file's name>] | card | pc-program <the game's exe> <the PC program> [<the version's name>]", title::PROGRAM);
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

/// Writes the program, unless it is there already.
fn make(exe: &Path, out: &Path, name: &str) -> Result<(), String> {
    let of = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let bytes = std::fs::read(exe).map_err(|e| of(exe, e))?;
    let hash = blake3::hash(&bytes);
    if hash.to_hex().as_str() != title::BUILD {
        return Err(format!("{} is not the build of the game this is for (its BLAKE3 is {hash}, not {})", exe.display(), title::BUILD));
    }
    leonida_native_core::ensure_outside_repo(out).map_err(|e| e.to_string())?;
    let made = program::make(&bytes, *hash.as_bytes(), name, &program::windows_has)?;
    if std::fs::read(out).is_ok_and(|there| there == made.bytes) {
        return Ok(());
    }
    // (Whole or not at all.)
    let new = out.with_extension("new");
    std::fs::write(&new, &made.bytes).map_err(|e| of(&new, e))?;
    std::fs::rename(&new, out).map_err(|e| of(out, e))?;
    println!("native: made {} ({} MB; it asks Windows for {} functions, us for {})", out.display(), made.bytes.len() >> 20, made.from_windows, made.from_us);
    Ok(())
}
