//! The raw forms of the programs behind the reflections, made by the first start that wants them.
//!
//! `make-pack --raw` makes them out of the player's own files within seconds, as it made the pack itself. `leonida-native play` leaves word how it is
//! asked: a game that starts itself again, because a row of the menu wants it, doesn't come by there.
use std::io::{BufRead as _, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// `make-pack.exe`, the game's folder and what the pack is made for (the game's build, the kind of card and the pack's number), with `|` between them.
const BY: &str = "LEONIDA_NATIVE_RAW_BY";
/// The game does not wait for ever for something it can do without.
const PATIENCE: Duration = Duration::from_secs(90);
/// What a maker that has gone said is in its pipes already. They end when nobody holds them any more, and that may be somebody else.
const LAST_WORDS: Duration = Duration::from_secs(2);

/// Has `pack` made if the player wants raw reflections and there is none for this game, this card and this version.
pub(in crate::render) fn if_wanted(pack: &Path) {
    if !super::raw_wanted() {
        return;
    }
    let by = std::env::var(BY).unwrap_or_default();
    if by.is_empty() && !pack.is_file() {
        return tracing::warn!("Ray Reconstruction: no raw forms of the programs behind the reflections: nobody said who makes them ({BY})");
    }
    if by.is_empty() || is_there(&by, pack) {
        return;
    }
    let since = Instant::now();
    match ask(&by, pack, PATIENCE) {
        Ok(said) => {
            tracing::info!("Ray Reconstruction: the raw forms of the programs behind the reflections were made now, in {:.1} s", since.elapsed().as_secs_f32());
            said.iter().for_each(|line| tracing::info!("Ray Reconstruction: their maker: {line}"));
        }
        Err(why) => tracing::warn!("Ray Reconstruction: no raw forms of the programs behind the reflections: {why}"),
    }
}

/// `<pack>.<more>`: what the pack was made for lies in `.from`, as beside the pack itself, and it is made as `.part`.
fn beside(pack: &Path, more: &str) -> PathBuf {
    let mut name = pack.as_os_str().to_owned();
    name.push(".");
    name.push(more);
    name.into()
}

fn made_for(by: &str) -> &str {
    by.splitn(3, '|').nth(2).unwrap_or_default().trim()
}

fn is_there(by: &str, pack: &Path) -> bool {
    pack.is_file() && std::fs::read_to_string(beside(pack, "from")).is_ok_and(|from| from.trim() == made_for(by))
}

/// The lines of a pipe, once it ends.
fn lines_of(pipe: impl Read + Send + 'static) -> Receiver<Vec<String>> {
    let (tell, told) = channel();
    std::thread::spawn(move || drop(tell.send(BufReader::new(pipe).lines().map_while(Result::ok).filter(|line| !line.trim().is_empty()).collect())));
    told
}

/// Has them made. What the maker said, line by line: which programs it could not make, or made at the second try, and where.
fn ask(by: &str, pack: &Path, patience: Duration) -> Result<Vec<String>, String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut parts = by.splitn(3, '|');
    let (Some(maker), Some(game), Some(kind)) = (parts.next(), parts.next(), made_for(by).split_whitespace().nth(1)) else { return Err("it is not known who makes them".into()) };
    // (One of another version is of no use to this one.)
    let (part, from) = (beside(pack, "part"), beside(pack, "from"));
    for old in [pack, &part, &from] {
        let _ = std::fs::remove_file(old);
    }
    let mut other = Command::new(maker);
    // (What it says of how far it is would be taken for the pack's own.)
    other.arg(game).arg(&part).args(["--raw", "--card", kind]).env_remove("MANDY_LAUNCHER");
    other.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW);
    let mut other = other.spawn().map_err(|e| format!("starting {maker}: {e}"))?;
    // (Read while it runs: it would wait for ever behind a full pipe. What it says at the end names every program it gave up, and where.)
    let (says, complains) = (other.stdout.take().map(lines_of), other.stderr.take().map(lines_of));
    let since = Instant::now();
    let ended = loop {
        match other.try_wait().map_err(|e| e.to_string())? {
            Some(ended) => break ended,
            None if since.elapsed() >= patience => {
                let _ = other.kill();
                let _ = other.wait();
                return Err(format!("they were not made within {} s", patience.as_secs()));
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let until = Instant::now() + LAST_WORDS;
    let all = |from: Option<Receiver<Vec<String>>>| from.and_then(|from| from.recv_timeout(until.saturating_duration_since(Instant::now())).ok()).unwrap_or_default();
    let (mut said, complained) = (all(says), all(complains));
    if !ended.success() || !part.is_file() {
        // (Why it failed stands at the end of what it complains of, behind how far it came.)
        said.extend_from_slice(&complained[complained.len().saturating_sub(3)..]);
        return Err(format!("they were not made ({ended}) {}", said.join(" | ")));
    }
    std::fs::rename(&part, pack).and_then(|()| std::fs::write(&from, made_for(by))).map_err(|e| format!("{}: {e}", pack.display()))?;
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whoever_is_named_makes_them() {
        let at = std::env::temp_dir().join(format!("mandy raw made {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at).unwrap();
        let pack = at.join("render.raw.pack");
        let maker = |name: &str, text: &str| {
            let file = at.join(name);
            std::fs::write(&file, text).unwrap();
            format!("{}|D:\\the game|0f nvidia-32 3", file.display())
        };
        let long = Duration::from_secs(60);
        assert!(ask("nobody", &pack, long).is_err() && ask(r"C:\there is no such program.exe|a|0f nvidia-32 3", &pack, long).is_err());
        assert!(ask(&maker("makes.cmd", ""), &pack, long).is_err() && ask("makes.cmd|a|b", &pack, long).unwrap_err().contains("not known"));
        assert!(ask(&maker("fails.cmd", "@exit /b 1\r\n"), &pack, long).unwrap_err().contains("not made"));
        assert!(ask(&maker("lies.cmd", "@exit /b 0\r\n"), &pack, long).is_err(), "nothing is there");
        assert!(ask(&maker("slow.cmd", "@ping -n 20 127.0.0.1 >nul\r\n"), &pack, Duration::from_millis(300)).unwrap_err().contains("within"));
        // (It writes down what it was given, where it was told to.)
        let by = maker("makes.cmd", "@echo %1 %3 %4 %5> \"%~2\"\r\n@exit /b 0\r\n");
        assert!(!is_there(&by, &pack));
        assert_eq!(ask(&by, &pack, long), Ok(Vec::new()), "a maker that says nothing");
        let said = std::fs::read_to_string(&pack).unwrap();
        assert!(said.contains(r"D:\the game") && said.contains("--raw --card nvidia-32"), "{said}");
        assert!(is_there(&by, &pack) && !beside(&pack, "part").exists());
        // Another version of the pack, another card or no word of what it was made for: it is made again.
        assert!(!is_there(&by.replace(" 3", " 4"), &pack) && !is_there(&by.replace("nvidia-32", "amd-64-later"), &pack));
        std::fs::remove_file(beside(&pack, "from")).unwrap();
        assert!(!is_there(&by, &pack));
        // What it says comes back, for the game's log; also more than a pipe holds, which would keep it waiting for ever if nobody read it.
        let says = maker("says.cmd", "@echo 1 made at the second try, 0 given up twice\r\n@echo   0f: the converter gave up at values.rs:75:45\r\n@echo.\r\n@echo x> \"%~2\"\r\n@exit /b 0\r\n");
        assert_eq!(ask(&says, &pack, long).unwrap(), ["1 made at the second try, 0 given up twice", "  0f: the converter gave up at values.rs:75:45"]);
        let much = maker("much.cmd", "@for /L %%n in (1,1,3000) do @echo line %%n of a maker that has a great deal to say about it\r\n@echo x> \"%~2\"\r\n@exit /b 0\r\n");
        assert_eq!(ask(&much, &pack, long).unwrap().len(), 3000);
        // And a maker that fails is not silent about it: it says why where errors are said, behind how far it came.
        let fails = "@echo 2 not made\r\n@for /L %%n in (1,1,9) do @echo %%n of 10 1>&2\r\n@echo the disk is full 1>&2\r\n@exit /b 1\r\n";
        let why = ask(&maker("gives up.cmd", fails), &pack, long).unwrap_err();
        assert!(why.contains("not made (") && why.contains("2 not made") && why.contains("the disk is full") && why.contains("9 of 10") && !why.contains("3 of 10"), "{why}");
        // Somebody else may hold the maker's pipe when it has gone. The game does not wait for him.
        let since = Instant::now();
        ask(&maker("held.cmd", "@start /b ping -n 30 127.0.0.1\r\n@echo x> \"%~2\"\r\n@exit /b 0\r\n"), &pack, long).unwrap();
        assert!(since.elapsed() < Duration::from_secs(15), "{:?}", since.elapsed());
        let _ = std::fs::remove_dir_all(&at);
    }
}
