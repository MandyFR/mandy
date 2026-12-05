#![cfg(windows)]

use leonida_hle::modules::kernel::SetThreadPriority;
use std::{env, process::Command};
use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadPriority};

#[test]
fn highest_request_obeys_the_selected_ceiling() {
    const EXPECTED: &str = "TEST_EXPECTED_TITLE_THREAD_PRIORITY";
    if let Ok(expected) = env::var(EXPECTED) {
        // SAFETY: this pseudo-handle belongs to the calling test thread.
        let thread = unsafe { GetCurrentThread() };
        assert_ne!(SetThreadPriority(thread, 2), 0);
        // SAFETY: the calling thread is still running.
        assert_eq!(unsafe { GetThreadPriority(thread) }, expected.parse::<i32>().unwrap());
        return;
    }

    // The runtime reads its priority policy once per process, as it does on a game launch.
    // (Not in an A/B run: its first phase would have the switch off.)
    for ceiling in ["0", "1", "2"] {
        let output = Command::new(env::current_exe().unwrap())
            .args(["--exact", "highest_request_obeys_the_selected_ceiling"])
            .env_remove("LEONIDA_AB")
            .env("LEONIDA_TITLE_PRIORITY_MAX", ceiling)
            .env("LEONIDA_TITLE_PRIORITIES", "1")
            .env(EXPECTED, ceiling)
            .output()
            .unwrap();
        assert!(output.status.success(), "highest request with ceiling {ceiling}");
        let said = String::from_utf8_lossy(&output.stdout);
        assert!(said.contains(" 1 passed"), "the child ran the test (ceiling {ceiling}): {said}");
    }
}
