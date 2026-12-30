//! `make-pack <the game's folder, or a created-shaders.bin> <render.pack> [--check] [--against <a ready pack>] [--threads n] [--amd | --rdna2 | --rdna3 | --intel | --other] [--raw | --packed | --woven] [--before <a pack> --since <its number>]`: makes the pack from
//! the game's files or collected containers. `--raw` makes the raw forms alone, for Ray Reconstruction (`render.raw.pack`), `--packed` the forms with
//! 16-bit values two to a dword (`render.packed.pack`), `--woven` some mesh programs with several lanes in a thread (`render.woven.pack`). `--check` has each program looked at by Microsoft's validator (of the Windows SDK), `--against` says what a
//! ready pack has and ours has not (it is only looked at for its list).
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

use leonida_native_shader::emit::validator::Validator;
use leonida_native_pack::{Card, Made, has_raw, hash, make, make_packed, make_raw, make_woven, of_game, of_game_raw, of_game_woven};

/// The mark at the front of a pack, and the most programs its list has room for (`leonida-native-pack`).
const PACK_TAG: &[u8; 8] = b"LNPACK02";
const PACK_ROOM: usize = 1 << 16;

/// The containers of an earlier port's file: `LNPSHD01`, then each behind its length.
fn collected(data: &[u8]) -> Result<Vec<&[u8]>, String> {
    let mut rest = data.strip_prefix(b"LNPSHD01").ok_or("no file of collected programs")?;
    let mut out = Vec::new();
    while let Some((len, behind)) = rest.split_first_chunk::<4>() {
        let len = u32::from_le_bytes(*len) as usize;
        let Some((one, behind)) = behind.split_at_checked(len) else {
            return Err(format!("the file ends in the middle of a container ({} of {len} bytes)", behind.len()));
        };
        out.push(one);
        rest = behind;
    }
    if !rest.is_empty() {
        return Err(format!("the file ends with {} bytes of a cut length", rest.len()));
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
    if head[..8] != *PACK_TAG {
        return Err(format!("{path}: not a render pack"));
    }
    let count = u32::from_le_bytes(head[8..12].try_into().expect("four")) as usize;
    if count > PACK_ROOM {
        return Err(format!("{path}: {count} programs, more than a pack list has room for"));
    }
    let mut list = vec![0; 56 * count];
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
fn seconds_left(gone: f64, done: u64, all: u64) -> u64 {
    if done == 0 || gone < 5.0 { 0 } else { (gone * all.saturating_sub(done) as f64 / done as f64).ceil() as u64 }
}

fn run() -> Result<(), String> {
    let (mut files, mut check, mut against, mut threads) = (Vec::new(), false, None, std::thread::available_parallelism().map_or(4, |n| n.get()));
    let (mut raw, mut packed, mut woven, mut before) = (false, false, false, None);
    let mut since = None;
    let mut card = Card { nvidia: true, amd: false, rdna2: false, rdna3: false, intel: false, lanes: 32, rays: true };
    let mut arguments = std::env::args().skip(1);
    while let Some(a) = arguments.next() {
        match a.as_str() {
            "--check" => check = true,
            "--raw" => raw = true,
            "--packed" => packed = true,
            "--woven" => woven = true,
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
            // (All of it in one word, as `leonida-native card` says it.)
            "--card" => card = arguments.next().and_then(|word| word.parse().ok()).ok_or("--card wants a kind of card, such as nvidia-32")?,
            _ => files.push(a),
        }
    }
    let before = match (&before, since) {
        (Some(before), Some(since)) => Some((before.as_path(), since)),
        (None, None) => None,
        _ => return Err("--before <pack> and --since <its number> go together".to_owned()),
    };
    let [from, to] = &files[..] else { return Err("make-pack <created-shaders.bin> <render.pack> [--check] [--against <pack>] [--threads n] [--card <kind> | --amd | --rdna2 | --rdna3 | --intel | --other] [--no-rays] [--raw | --packed | --woven] [--before <pack> --since <its number>]".to_owned()) };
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
    let tell = |done: u64, all: u64| {
        if shows && all > 0 && (done >= all || shown.get().is_none_or(|at| at.elapsed().as_millis() >= 250)) {
            shown.set(Some(Instant::now()));
            println!("@progress shaders {done} {all} {}", seconds_left(began.elapsed().as_secs_f64(), done, all));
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
    println!("{} containers in {:.0} s: quad {}, vertex {}, pixel {}, compute {}, mesh {} made ({} ours), {} joined, {} packed, {} with several lanes in a thread, {} kept from a stopped start, {} taken from the pack before", containers.len(), began.elapsed().as_secs_f64(), went.made[0], went.made[1], went.made[2], went.made[3], went.made[4], went.ours, went.joined, went.packed, went.woven, went.kept, went.taken);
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
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A file under the temporary folder, removed at the end of the test.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str, bytes: &[u8]) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("leonida-make-pack-{name}-{}-{n}", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            Self(path)
        }

        fn path(&self) -> &str {
            self.0.to_str().unwrap()
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    #[test]
    fn the_rest_goes_by_what_is_done() {
        assert_eq!([super::seconds_left(60.0, 100, 400), super::seconds_left(60.0, 400, 400), super::seconds_left(60.0, 0, 400), super::seconds_left(1.0, 10, 400)], [180, 0, 0, 0]);
    }

    fn head(tag: &[u8], count: u32) -> Vec<u8> {
        let mut out = tag.to_vec();
        out.extend(count.to_le_bytes());
        out.extend([0u8; 4]);
        out
    }

    #[test]
    fn a_cut_file_of_collected_programs_is_refused() {
        let mut cut_data = b"LNPSHD01".to_vec();
        cut_data.extend(8u32.to_le_bytes());
        cut_data.extend([1u8, 2, 3]);
        let cut = Temp::new("cut", &cut_data);
        assert!(collected(&std::fs::read(cut.path()).unwrap()).unwrap_err().contains("middle of a container"));
        let stub = Temp::new("stub", b"LNPSHD01\x02\x00");
        assert!(collected(&std::fs::read(stub.path()).unwrap()).unwrap_err().contains("cut length"));
        assert_eq!(collected(b"LNPSHD01\x02\x00\x00\x00ab"), Ok(vec![&b"ab"[..]]));
    }

    #[test]
    fn a_pack_list_is_read_and_a_malformed_pack_is_refused() {
        let row = |hash: u64, stage: u8, form: u8| {
            let mut r = [0u8; 56];
            r[..8].copy_from_slice(&hash.to_le_bytes());
            (r[8], r[9]) = (stage, form);
            r
        };
        let rows = [row(1, 2, 0), row(2, 3, 2), row(3, 1, 1)];
        let mut pack = head(b"LNPACK02", rows.len() as u32);
        rows.iter().for_each(|r| pack.extend(r));
        let good = Temp::new("good", &pack);
        assert_eq!(listed(good.path()).unwrap(), [(1, 2, 0), (2, 3, 2)].into_iter().collect());
        let wrong = Temp::new("wrong", &head(b"NOTAPACK", 0));
        assert!(listed(wrong.path()).unwrap_err().contains("not a render pack"));
        let huge = Temp::new("huge", &head(b"LNPACK02", u32::MAX));
        assert!(listed(huge.path()).unwrap_err().contains("room for"));
        let short = Temp::new("short", &head(b"LNPACK02", 1));
        assert!(listed(short.path()).is_err());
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
