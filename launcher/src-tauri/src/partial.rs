//! A zip on a server, read only where it is needed: its directory (at its end) and the members asked for. Some archives
//! are ten times the files the launcher takes out of them.
//!
//! What comes out is checked by the caller against each file's own SHA-256; the archive's cannot be, it is never whole.

use std::{
    cell::Cell,
    io::{self, Read, Seek, SeekFrom},
    rc::Rc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use reqwest::{
    StatusCode,
    blocking::{Client, Response},
    header::{CONTENT_RANGE, RANGE},
};

/// The end of the archive asked at once: the directory of any archive we take is in it.
const TAIL: u64 = 1024 * 1024;
/// A gap this small is read through rather than asked around.
const GAP: u64 = 256 * 1024;

/// Opens the file from a byte to its end.
type Open<'a> = Box<dyn FnMut(u64) -> Result<Box<dyn Read>> + 'a>;

pub(crate) struct Remote<'a> {
    open: Open<'a>,
    length: u64,
    at: u64,
    tail: Vec<u8>,
    /// An answer being read, and the byte it is at.
    stream: Option<(u64, Box<dyn Read>)>,
    received: Rc<Cell<u64>>,
}

impl<'a> Remote<'a> {
    fn new(open: Open<'a>, length: u64, tail: Vec<u8>) -> Self {
        let received = Rc::new(Cell::new(tail.len() as u64));
        Self { open, length, at: 0, tail, stream: None, received }
    }

    /// The file at `url`, when its server gives parts of it.
    pub(crate) fn at(client: &'a Client, url: &'a str) -> Result<Self> {
        // The length first: GitHub's storage does not take "the last bytes" (`bytes=-n`).
        let (_, length) = part(&ask(client, url, "bytes=0-0")?)?;
        let from = length.saturating_sub(TAIL);
        let answer = ask(client, url, &format!("bytes={from}-"))?;
        ensure!(part(&answer)? == (from, length), "The server gave another part of the archive");
        let mut tail = Vec::new();
        answer.take(TAIL + 1).read_to_end(&mut tail).context("Reading the archive's directory")?;
        ensure!(from + tail.len() as u64 == length, "The archive's end was cut");
        let open = move |from: u64| -> Result<Box<dyn Read>> {
            let answer = ask(client, url, &format!("bytes={from}-"))?;
            ensure!(part(&answer)? == (from, length), "The server gave another part of the archive");
            Ok(Box::new(answer))
        };
        Ok(Self::new(Box::new(open), length, tail))
    }

    /// The bytes received so far, kept up to date while the file is read.
    pub(crate) fn received(&self) -> Rc<Cell<u64>> {
        self.received.clone()
    }

    #[cfg(test)]
    pub(crate) fn length(&self) -> u64 {
        self.length
    }

    fn tail_from(&self) -> u64 {
        self.length - self.tail.len() as u64
    }

    /// The answer to read from, at `self.at`.
    fn stream(&mut self) -> Result<&mut Box<dyn Read>> {
        let near = |from: u64| from <= self.at && self.at - from <= GAP;
        if !self.stream.as_ref().is_some_and(|&(from, _)| near(from)) {
            self.stream = None;
            self.stream = Some((self.at, (self.open)(self.at)?));
        }
        let (from, stream) = self.stream.as_mut().expect("opened above");
        let gap = self.at - *from;
        if gap > 0 {
            let skipped = io::copy(&mut stream.by_ref().take(gap), &mut io::sink())?;
            self.received.set(self.received.get() + skipped);
            ensure!(skipped == gap, "The archive was cut");
            *from = self.at;
        }
        Ok(stream)
    }
}

impl Read for Remote<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.length || buf.is_empty() {
            return Ok(0);
        }
        if self.at >= self.tail_from() {
            let from = (self.at - self.tail_from()) as usize;
            let read = (&self.tail[from..]).read(buf)?;
            self.at += read as u64;
            return Ok(read);
        }
        let most = buf.len().min((self.tail_from() - self.at) as usize);
        let read = self.stream().map_err(io::Error::other)?.read(&mut buf[..most])?;
        if read == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the archive was cut"));
        }
        self.at += read as u64;
        self.received.set(self.received.get() + read as u64);
        if let Some((from, _)) = &mut self.stream {
            *from = self.at;
        }
        Ok(read)
    }
}

impl Seek for Remote<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.length.checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = at.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.at)
    }
}

fn ask(client: &Client, url: &str, range: &str) -> Result<Response> {
    let answer = client.get(url).header(RANGE, range).send()?.error_for_status()?;
    ensure!(answer.status() == StatusCode::PARTIAL_CONTENT, "The server does not give parts of a file");
    Ok(answer)
}

/// The first byte of a partial answer, and the length of the whole file.
fn part(answer: &Response) -> Result<(u64, u64)> {
    let said = answer.headers().get(CONTENT_RANGE).and_then(|value| value.to_str().ok()).unwrap_or_default();
    parse_range(said).with_context(|| format!("The server's Content-Range is not readable: {said:?}"))
}

/// `bytes 10-19/200`: 10, of 200.
fn parse_range(said: &str) -> Option<(u64, u64)> {
    let (range, length) = said.strip_prefix("bytes ")?.split_once('/')?;
    let (from, to) = range.split_once('-')?;
    let (from, to, length): (u64, u64, u64) = (from.parse().ok()?, to.parse().ok()?, length.parse().ok()?);
    (from <= to && to < length).then_some((from, length))
}

/// Reads `inner`, telling `on_progress` what the network brought: at most every 100 ms.
pub(crate) struct Told<'p, R> {
    pub(crate) inner: R,
    pub(crate) received: Rc<Cell<u64>>,
    pub(crate) total: u64,
    pub(crate) last: &'p mut Instant,
    pub(crate) on_progress: &'p mut dyn FnMut(u64, Option<u64>),
}

impl<R: Read> Read for Told<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        if self.last.elapsed() >= Duration::from_millis(100) {
            (self.on_progress)(self.received.get().min(self.total), Some(self.total));
            *self.last = Instant::now();
        }
        Ok(read)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    use super::*;

    /// `file` as a server gives it: the parts asked are noted, and the answer of the `cut`-th one stops after 10 bytes.
    pub(crate) fn served(file: Vec<u8>, tail: usize, cut: Option<usize>) -> (Remote<'static>, Rc<RefCell<Vec<u64>>>) {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let (length, end) = (file.len() as u64, file[file.len() - tail.min(file.len())..].to_vec());
        let noted = asked.clone();
        let open = move |from: u64| -> Result<Box<dyn Read>> {
            noted.borrow_mut().push(from);
            let rest = file[from as usize..].to_vec();
            let most = if cut == Some(noted.borrow().len() - 1) { 10 } else { rest.len() };
            Ok(Box::new(io::Cursor::new(rest).take(most as u64)))
        };
        (Remote::new(Box::new(open), length, end), asked)
    }

    fn bytes(count: usize) -> Vec<u8> {
        (0..count).map(|i| (i * 7 % 251) as u8).collect()
    }

    #[test]
    fn any_place_reads_as_the_file_does() {
        let file = bytes(1_000_000);
        let (mut remote, asked) = served(file.clone(), 1000, None);
        for (from, count) in [(999_500, 500), (0, 10), (10, 90), (5_000, 100), (900_000, 50), (998_990, 1010), (3, 7)] {
            let mut read = vec![0; count];
            remote.seek(SeekFrom::Start(from)).unwrap();
            remote.read_exact(&mut read).unwrap();
            assert_eq!(read, file[from as usize..][..count], "{from}");
        }
        // The end is not asked again; a small gap is read through; going far or back asks anew.
        assert_eq!(*asked.borrow(), [0, 900_000, 3]);
        remote.seek(SeekFrom::End(0)).unwrap();
        assert_eq!(remote.read(&mut [0; 8]).unwrap(), 0);
        assert!(remote.seek(SeekFrom::Current(-2_000_000)).is_err());
    }

    #[test]
    fn a_cut_answer_is_an_error_and_never_a_short_file() {
        let (mut remote, _) = served(bytes(10_000), 100, Some(0));
        assert!(remote.read_exact(&mut [0; 200]).is_err());
    }

    #[test]
    fn only_a_whole_content_range_is_read() {
        assert_eq!(parse_range("bytes 10-19/200"), Some((10, 200)));
        for said in ["", "bytes */200", "bytes 10-19/*", "bytes 19-10/200", "bytes 10-200/200", "10-19/200", "bytes -5/200"] {
            assert_eq!(parse_range(said), None, "{said}");
        }
    }
}
