//! `make-pack <the game's folder, or a created-shaders.bin> <render.pack> [--check] [--against <a ready pack>] [--threads n] [--amd | --rdna2 | --rdna3 | --intel | --other] [--raw | --packed | --woven] [--before <a pack> --since <its number>]`: makes the pack from
//! the game's files or collected containers. `--raw` makes the raw forms alone, for Ray Reconstruction (`render.raw.pack`), `--packed` the forms with
//! 16-bit values two to a dword (`render.packed.pack`), `--woven` some mesh programs with several lanes in a thread (`render.woven.pack`). `--check` has each program looked at by Microsoft's validator (of the Windows SDK), `--against` says what a
//! ready pack has and ours has not (it is only looked at for its list).
//! `make-pack --count <a pack> [<another>]` says what the translated programs of a pack are made of, and how another one differs (`count.rs`).
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use leonida_native_shader::emit::validator::Validator;
use leonida_native_pack::{Card, Far, Made, has_raw, hash, make, make_packed, make_raw, make_woven, of_game, of_game_raw, of_game_woven};

/// Every thread takes memory from a store of its own. Translating a program is asking for memory and giving it back more than anything else, and with the system's all threads wait for one
/// lock. (Under Wine on a Mac they once waited for good, for the one that had it went round and round inside.)
#[global_allocator]
static MEMORY: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// The containers of an earlier port's file: `LNPSHD01`, then each behind its length.
fn collected(data: &[u8]) -> Result<Vec<&[u8]>, String> {
    let mut rest = data.strip_prefix(b"LNPSHD01").ok_or("no file of collected programs")?;
    let mut out = Vec::new();
    while let Some((len, behind)) = rest.split_first_chunk::<4>() {
        let Some((one, behind)) = behind.split_at_checked(u32::from_le_bytes(*len) as usize) else { break };
        out.push(one);
        rest = behind;
    }
    Ok(out)
}

/// The programs of a pack that the renderer looks for: hash, stage, form.
fn listed(path: &str) -> Result<BTreeSet<(u64, u8, u8)>, String> {
    use std::io::Read;
    let of = |e: std::io::Error| format!("{path}: {e}");
    let mut file = std::fs::File::open(path).map_err(of)?;
    let mut head = [0; 16];
    file.read_exact(&mut head).map_err(of)?;
    let mut list = vec![0; 56 * u32::from_le_bytes(head[8..12].try_into().expect("four")) as usize];
    file.read_exact(&mut list).map_err(of)?;
    Ok(list.chunks_exact(56).map(|e| (u64::from_le_bytes(e[..8].try_into().expect("eight")), e[8], e[9])).filter(|e| matches!(e.2, 0 | 2)).collect())
}

/// The validator of the Windows SDK: `dxil.dll`, or the compiler, which has had it inside since.
fn validator() -> Option<PathBuf> {
    Validator::default_path().or_else(|| {
        let kits = std::fs::read_dir(r"C:\Program Files (x86)\Windows Kits\10\bin").ok()?;
        kits.flatten().map(|v| v.path().join(r"x64\dxcompiler.dll")).filter(|p| p.is_file()).max()
    })
}

/// How long the rest takes, going by what is done; 0: that is not known yet, or nothing is left.
fn seconds_left(gone: f64, done: f64, all: f64) -> u64 {
    if done <= 0.0 || gone < 5.0 { 0 } else { (gone * (all - done).max(0.0) / done).ceil() as u64 }
}

fn run() -> Result<(), String> {
    let (mut files, mut check, mut against, mut threads) = (Vec::new(), false, None, std::thread::available_parallelism().map_or(4, |n| n.get()));
    let (mut raw, mut packed, mut woven, mut before) = (false, false, false, None);
    let (mut since, mut count) = (None, false);
    let mut card = Card { nvidia: true, amd: false, rdna2: false, rdna3: false, intel: false, lanes: 32, mac: false, rays: true, barycentrics: true };
    let mut arguments = std::env::args().skip(1);
    while let Some(a) = arguments.next() {
        match a.as_str() {
            "--check" => check = true,
            "--raw" => raw = true,
            "--packed" => packed = true,
            "--woven" => woven = true,
            "--count" => count = true,
            "--against" => against = arguments.next(),
            // (The pack of an earlier version, for the same game and card, and its number: what has not changed since comes from it.)
            "--before" => before = arguments.next().map(PathBuf::from),
            "--since" => since = Some(arguments.next().and_then(|n| n.parse().ok()).ok_or("--since wants the number of the pack before")?),
            "--threads" => threads = arguments.next().and_then(|n| n.parse().ok()).ok_or("--threads wants a number")?,
            "--amd" => card = Card { nvidia: false, amd: true, lanes: 64, ..card },
            "--rdna2" => card = Card { nvidia: false, amd: true, rdna2: true, lanes: 64, ..card },
            "--rdna3" => card = Card { nvidia: false, amd: true, rdna3: true, lanes: 64, ..card },
            "--intel" => card = Card { nvidia: false, amd: false, intel: true, lanes: 32, ..card },
            "--other" => card = Card { nvidia: false, amd: false, lanes: 32, ..card },
            "--no-rays" => card.rays = false,
            "--no-barycentrics" => card.barycentrics = false,
            // (All of it in one word, as `leonida-native card` says it.)
            "--card" => card = arguments.next().and_then(|word| word.parse().ok()).ok_or("--card wants a kind of card, such as nvidia-32")?,
            _ => files.push(a),
        }
    }
    if count {
        let packs: Vec<&std::path::Path> = files.iter().map(std::path::Path::new).collect();
        if !matches!(packs.len(), 1 | 2) {
            return Err("make-pack --count <pack> [<another>]".to_owned());
        }
        print!("{}", leonida_native_pack::count::report(&packs, threads).map_err(|e| e.to_string())?);
        return Ok(());
    }
    let before = match (&before, since) {
        (Some(before), Some(since)) => Some((before.as_path(), since)),
        (None, None) => None,
        _ => return Err("--before <pack> and --since <its number> go together".to_owned()),
    };
    let [from, to] = &files[..] else { return Err("make-pack <created-shaders.bin> <render.pack> [--check] [--against <pack>] [--threads n] [--card <kind> | --amd | --rdna2 | --rdna3 | --intel | --other] [--no-rays] [--no-barycentrics] [--raw | --packed | --woven] [--before <pack> --since <its number>]".to_owned()) };
    let of = |e: std::io::Error| format!("{from}: {e}");
    let containers = if std::path::Path::new(from).is_dir() {
        if raw { of_game_raw(from.as_ref(), threads) } else if woven { of_game_woven(from.as_ref(), threads) } else { of_game(from.as_ref(), threads) }.map_err(of)?
    } else {
        collected(&std::fs::read(from).map_err(of)?)?.into_iter().map(|c| (hash(c), c.to_vec())).filter(|c| !raw || has_raw(c.0)).collect()
    };
    // (One each: a validator takes one program at a time.)
    let validators: Vec<Mutex<Validator>> = if check { (0..threads).map(|_| Validator::load(validator().as_deref()).map(Mutex::new)).collect::<Result<_, _>>()? } else { Vec::new() };
    let turn = AtomicUsize::new(0);
    let refused = Mutex::new(Vec::new());
    std::panic::set_hook(Box::new(|_| {}));
    let began = Instant::now();
    let (out, work) = (std::path::Path::new(to), std::path::PathBuf::from(format!("{to}.work")));
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let said = std::cell::Cell::new(0);
    let looked_at = |m: &Made| {
        if check {
            let v = &validators[turn.fetch_add(1, Relaxed) % validators.len()];
            // (A copy: the validator writes its own digest into what it is shown.)
            if let Err(why) = v.lock().unwrap_or_else(|e| e.into_inner()).validate(&mut m.code.clone()) {
                refused.lock().unwrap_or_else(|e| e.into_inner()).push((m.hash, m.stage, why));
            }
        }
        Ok(())
    };
    // (For the launcher that shows it: `apps/game/src/play.rs`.)
    let shows = std::env::var("MANDY_LAUNCHER").is_ok_and(|v| v.trim() == "1");
    let shown = std::cell::Cell::new(None::<Instant>);
    let tell = |far: Far| {
        let Far { done, all, made, to_make, same } = far;
        if shows && all > 0 && (done >= all || shown.get().is_none_or(|at| at.elapsed().as_millis() >= 250)) {
            shown.set(Some(Instant::now()));
            println!("@progress shaders {done} {all} {} {made:.1} {to_make:.1} {same}", seconds_left(began.elapsed().as_secs_f64(), made, to_make));
        }
        if 10 * done / all.max(1) > said.replace(10 * done / all.max(1)) {
            eprintln!("{done} of {all}, {:.0} s", began.elapsed().as_secs_f64());
        }
    };
    let went = if raw {
        make_raw(&containers, card, &work, out, threads, &looked_at, &tell)?
    } else if packed {
        make_packed(&containers, card, &work, out, threads, &looked_at, &tell)?
    } else if woven {
        make_woven(&containers, card, &work, out, threads, &looked_at, &tell)?
    } else {
        make(&containers, card, before, &work, out, threads, &looked_at, &tell)?
    };
    std::fs::remove_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    println!("{} containers in {:.0} s: quad {}, vertex {}, pixel {}, compute {}, mesh {} made ({} ours), {} joined, {} packed, {} with several lanes in a thread, {} by their depth, {} kept from a stopped start, {} taken from the pack before", containers.len(), began.elapsed().as_secs_f64(), went.made[0], went.made[1], went.made[2], went.made[3], went.made[4], went.ours, went.joined, went.packed, went.woven, went.by_depth, went.kept, went.taken);
    let mut why: BTreeMap<&str, usize> = BTreeMap::new();
    went.missing.iter().for_each(|m| *why.entry(&m.why).or_default() += 1);
    println!("{} not made", went.missing.len());
    why.iter().for_each(|(why, n)| println!("  {n}: {why}"));
    let refused = refused.into_inner().unwrap_or_else(|e| e.into_inner());
    if check {
        println!("{} refused by the validator", refused.len());
        let mut kinds: BTreeMap<String, (usize, String)> = BTreeMap::new();
        for (hash, stage, why) in &refused {
            let first = why.lines().find(|l| l.contains("error")).or(why.lines().next()).unwrap_or_default();
            let class: String = first.chars().filter(|c| !c.is_ascii_digit()).take(150).collect();
            kinds.entry(class).or_insert_with(|| (0, format!("{hash:016x} {stage:?}: {first}"))).0 += 1;
        }
        kinds.values().for_each(|(n, one)| println!("  {n}: such as {one}"));
    }
    if let Some(ready) = against {
        let (ready, made) = (listed(&ready)?, listed(to)?);
        let lacks: Vec<_> = ready.difference(&made).collect();
        println!("the ready pack has {}, ours {}; {} of the ready one's are not in ours, {} of ours not in the ready one", ready.len(), made.len(), lacks.len(), made.difference(&ready).count());
        for form in [0, 2] {
            println!("  form {form}: {:?}", (0..5).map(|s| lacks.iter().filter(|l| l.1 == s && l.2 == form).count()).collect::<Vec<_>>());
        }
        lacks.iter().filter(|l| l.2 == 0).take(40).for_each(|l| println!("  {:016x} stage {}", l.0, l.1));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_rest_goes_by_what_is_done() {
        assert_eq!([(60.0, 100.0), (60.0, 400.0), (60.0, 0.0), (1.0, 10.0)].map(|(gone, done)| super::seconds_left(gone, done, 400.0)), [180, 0, 0, 0]);
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}