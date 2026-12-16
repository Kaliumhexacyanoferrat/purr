//! Give the terminal back once the window opens.
//!
//! `purr` re-runs itself as a child in its own session. The child does the
//! real work (git, diffing) with the terminal's stderr, so errors still show
//! up and exit 1. Once the window is about to open, the child writes `ok` to a
//! pipe and points its stdio at /dev/null; the parent then exits 0. If the
//! child exits without saying `ok`, the parent exits with the child's code.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

/// Set on the child, so it knows to release the terminal instead of detaching again.
const CHILD_ENV: &str = "PURR_DETACHED_CHILD";
const READY: &[u8] = b"ok";

pub fn is_child() -> bool {
    std::env::var_os(CHILD_ENV).is_some()
}

/// Run purr as a detached child and wait until its window is about to open.
/// Returns the exit code for this (parent) process.
pub fn spawn_and_wait() -> i32 {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("purr: can't find my own executable to detach ({e}); use --foreground");
            return 1;
        }
    };
    let mut cmd = Command::new(exe);
    cmd.args(std::env::args_os().skip(1))
        .env(CHILD_ENV, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    // A new session: closing the terminal (SIGHUP) or Ctrl-C won't reach the window.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("purr: could not start the window process ({e}); use --foreground");
            return 1;
        }
    };
    let mut got = Vec::new();
    let _ = child.stdout.take().expect("piped stdout").read_to_end(&mut got);
    if got == READY {
        return 0;
    }
    match child.wait() {
        Ok(status) => status.code().unwrap_or(1),
        Err(_) => 1,
    }
}

/// In the child: tell the parent the window is opening and drop the terminal.
pub fn release_terminal() {
    let mut out = std::io::stdout();
    let _ = out.write_all(READY);
    let _ = out.flush();
    unsafe {
        let fd = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
        if fd >= 0 {
            libc::dup2(fd, 0);
            libc::dup2(fd, 1);
            libc::dup2(fd, 2);
            if fd > 2 {
                libc::close(fd);
            }
        }
    }
}
