//! What a program can do once and not twice is off by itself, and each of the ten is on where it is asked for, alone: each in a process of its own, for a switch
//! is read once.

use leonida_native_shader::{SWITCHES, emit::done_once};
use std::process::Command;

/// In the process started for it: the one that is asked for there, or none.
const ASKED: &str = "TEST_ASKED_FOR";
const NAME: &str = "what_can_be_done_once_is_done_where_it_is_asked_for_alone";

#[test]
fn what_can_be_done_once_is_done_where_it_is_asked_for_alone() {
    if let Ok(one) = std::env::var(ASKED) {
        return done_once().into_iter().for_each(|(name, on)| assert_eq!(on, name == one, "{name}"));
    }
    let names = done_once().map(|(name, _)| name);
    assert!(names.iter().all(|name| SWITCHES.contains(name)));
    let in_a_process = |one: &str, value: &str| {
        let mut of_its_own = Command::new(std::env::current_exe().unwrap());
        names.iter().for_each(|name| _ = of_its_own.env_remove(name));
        if !value.is_empty() {
            names.iter().filter(|&&name| one.is_empty() || name == one).for_each(|name| _ = of_its_own.env(name, value));
        }
        let out = of_its_own.args(["--exact", NAME]).env(ASKED, one).output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{one:?} {value:?}:\n{said}");
    };
    in_a_process("", "");
    in_a_process("", "0");
    names.iter().for_each(|one| in_a_process(one, "1"));
}
