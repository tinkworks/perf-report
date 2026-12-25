//! Runs a command to its end in a process group of its own, so that it can be stopped with everything it started: when
//! it takes too long, and when perf-report itself is told to stop.

use std::io::Read;
use std::mem;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

/// How often to look whether to stop.
const LOOK: Duration = Duration::from_millis(50);
/// How long what a command left behind may hold its output after it ended.
const LEFT_BEHIND: Duration = Duration::from_millis(250);

/// Set once this process is told to stop, by a terminal, a build scheduler or `kill`.
#[derive(Default)]
pub(crate) struct Stop(Arc<AtomicBool>);

impl Stop {
    pub(crate) fn on_signals() -> Result<Self, String> {
        let flag = Arc::new(AtomicBool::new(false));
        for signal in [SIGTERM, SIGINT, SIGHUP] {
            signal_hook::flag::register(signal, Arc::clone(&flag)).map_err(|e| format!("can't wait for signals: {e}"))?;
        }
        Ok(Self(flag))
    }

    /// An error once this process is told to stop. Whatever can take long asks this, as the signals no longer end the
    /// process by themselves.
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.0.load(Ordering::Relaxed) { Err("stopped, as perf-report was told to stop".into()) } else { Ok(()) }
    }

    /// One that was told to stop.
    #[cfg(test)]
    pub(crate) fn told() -> Self {
        Self(Arc::new(AtomicBool::new(true)))
    }
}

pub(crate) struct Finished {
    pub(crate) status: ExitStatus,
    /// From the start of the command to its end, whatever it left behind.
    pub(crate) took: Duration,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

enum Event {
    Exit(std::io::Result<ExitStatus>, Duration),
    Stdout(Vec<u8>),
    Stderr(Vec<u8>),
}

/// Kills the group that `leader` leads. `kill` is asked, as the call itself is `unsafe` in Rust.
fn kill_group(leader: u32) {
    let _ = Command::new("/bin/kill").args(["-KILL", "--", &format!("-{leader}")]).stderr(Stdio::null()).status();
}

fn read(mut from: impl Read + Send + 'static, to: Sender<Event>, event: fn(Vec<u8>) -> Event) {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = from.read_to_end(&mut bytes);
        let _ = to.send(event(bytes));
    });
}

fn wait(mut child: Child, started: Instant, to: Sender<Event>) {
    thread::spawn(move || {
        let status = child.wait();
        let _ = to.send(Event::Exit(status, started.elapsed()));
    });
}

/// Runs `command` for at most `limit`. The error says why there is no result, for after the command's name.
pub(crate) fn run(command: &mut Command, limit: Duration, stop: &Stop) -> Result<Finished, String> {
    let started = Instant::now();
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't run {}: {e}", command.get_program().display()))?;
    let leader = child.id();
    let (to, events) = mpsc::channel();
    read(child.stdout.take().expect("piped"), to.clone(), Event::Stdout);
    read(child.stderr.take().expect("piped"), to.clone(), Event::Stderr);
    wait(child, started, to);

    let (mut exit, mut stdout, mut stderr) = (None, None, None);
    let mut last = started + limit;
    let mut stopped_rest = false;
    loop {
        match events.recv_timeout(LOOK) {
            Ok(Event::Exit(status, took)) => {
                exit = Some((status.map_err(|e| format!("can't wait for the command: {e}"))?, took));
                last = Instant::now() + LEFT_BEHIND;
            }
            Ok(Event::Stdout(bytes)) => stdout = Some(bytes),
            Ok(Event::Stderr(bytes)) => stderr = Some(bytes),
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {}
        }
        if let (Some((status, took)), Some(stdout), Some(stderr)) = (exit, &mut stdout, &mut stderr) {
            return Ok(Finished { status, took, stdout: mem::take(stdout), stderr: mem::take(stderr) });
        }
        if let Err(stopped) = stop.check() {
            kill_group(leader);
            return Err(stopped);
        }
        if Instant::now() >= last {
            kill_group(leader);
            if exit.is_none() {
                return Err(format!("stopped after {} s, the limit for one run. Give --timeout for a longer one", limit.as_secs()));
            }
            if stopped_rest {
                return Err("ended, but something it started still holds its output and can't be stopped".into());
            }
            stopped_rest = true;
            last = Instant::now() + LEFT_BEHIND;
        }
    }
}
