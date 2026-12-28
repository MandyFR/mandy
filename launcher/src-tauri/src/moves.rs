//! Folders that take another's place, with a way back.
//!
//! A folder that a window of the Explorer or another program keeps open cannot be renamed, however long one waits. What is in
//! it is moved one by one then, and the folder stays. With a file in use everything goes back to where it was.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::settings::{is_held, rename_patiently};

/// The renames made so far, so that they can be taken back.
#[derive(Default)]
pub struct Moves {
    done: Vec<(PathBuf, PathBuf)>,
    /// Folders made for what was moved one by one, and those it left empty.
    made: Vec<PathBuf>,
    left: Vec<PathBuf>,
}

impl Moves {
    /// Moves a folder: whole, or what is in it one by one where somebody keeps it open, or keeps one at `to`.
    pub fn put(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        if !to.is_dir() {
            match rename_patiently(from, to) {
                Ok(()) => {
                    self.done.push((from.to_owned(), to.to_owned()));
                    return Ok(());
                }
                Err(error) if !is_held(&error) => return Err(error),
                Err(_) => {}
            }
        }
        self.each(from, to)
    }

    fn each(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        if !to.is_dir() {
            fs::create_dir(to)?;
            self.made.push(to.to_owned());
        }
        self.left.push(from.to_owned());
        for entry in fs::read_dir(from)?.collect::<io::Result<Vec<_>>>()? {
            let (from, to) = (entry.path(), to.join(entry.file_name()));
            if entry.file_type()?.is_dir() {
                // (Who is in the way has been waited for already.)
                if to.is_dir() || fs::rename(&from, &to).is_err() {
                    self.each(&from, &to)?;
                    continue;
                }
            } else {
                rename_patiently(&from, &to)?;
            }
            self.done.push((from, to));
        }
        Ok(())
    }

    /// Everything where it was; the first thing that would not go back.
    pub fn undo(self) -> io::Result<()> {
        let mut first = Ok(());
        for (from, to) in self.done.into_iter().rev() {
            first = first.and(rename_patiently(&to, &from));
        }
        // (Only what is empty goes.)
        self.made.iter().rev().for_each(|dir| _ = fs::remove_dir(dir));
        first
    }

    /// The folders that were left empty go, but for those somebody keeps.
    pub fn finish(self) {
        self.left.iter().rev().for_each(|dir| _ = fs::remove_dir(dir));
    }
}
