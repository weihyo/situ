//! Supervised process I/O and timeout handling.
#![cfg(unix)]
use situ_pal::process::{run, run_input};
use std::{process::Command, time::Duration};
#[test]
fn pipes_make_progress_in_both_directions() -> std::io::Result<()> {
    let bytes = vec![65; 1024 * 1024];
    let o = run_input(Command::new("/bin/cat"), Duration::from_secs(5), &bytes)?;
    assert!(o.status.success());
    assert_eq!(o.stdout, bytes);
    Ok(())
}
#[test]
fn timeout_cancels_background_work_as_well_as_leader() -> std::io::Result<()> {
    let d = tempfile::tempdir()?;
    let mut c = Command::new("/bin/sh");
    c.current_dir(d.path())
        .args(["-c", "(sleep 0.50; echo late > unexpected) & wait"]);
    let e = run(c, Duration::from_millis(80))
        .err()
        .ok_or_else(|| std::io::Error::other("expected failure"))?;
    assert_eq!(e.to_string(), "E_PROCESS_TIMEOUT");
    std::thread::sleep(Duration::from_millis(550));
    assert!(!d.path().join("unexpected").exists());
    Ok(())
}
