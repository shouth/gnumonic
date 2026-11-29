// SPDX-License-Identifier: Apache-2.0
//
// What a long piece of work is at, on stderr: on a terminal one line, written
// over as the work goes on and cleared at the end; elsewhere (a log) a line
// for each stage. Nothing is shown unless `start` was called.

use std::io::{IsTerminal, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

static ON: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<Option<State>> = Mutex::new(None);
static DONE: AtomicUsize = AtomicUsize::new(0);

struct State {
    what: String,
    stage: String,
    total: usize,
    terminal: bool,
    started: Instant,
    /// When a count was last shown: not more often than ten times a second.
    shown: Instant,
}

/// Clears the progress when it goes, however the work ends.
#[must_use]
pub struct Shown;

impl Drop for Shown {
    fn drop(&mut self) {
        finish();
    }
}

/// Shows progress of `what` ("writing the report") until what it returns goes.
pub fn start(what: &str) -> Shown {
    let now = Instant::now();
    *STATE.lock().unwrap() = Some(State {
        what: what.to_owned(),
        stage: String::new(),
        total: 0,
        terminal: std::io::stderr().is_terminal(),
        started: now,
        shown: now,
    });
    ON.store(true, Ordering::Relaxed);
    Shown
}

/// Now at `stage`, of `total` items to count (0: none).
pub fn stage(stage: &str, total: usize) {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let mut state = STATE.lock().unwrap();
    let Some(s) = state.as_mut() else { return };
    s.stage = stage.to_owned();
    s.total = total;
    DONE.store(0, Ordering::Relaxed);
    let elapsed = s.started.elapsed().as_secs_f64();
    if s.terminal {
        line(s, 0);
    } else {
        eprintln!("gnumonic: {}: {stage} ({elapsed:.1} s)", s.what);
    }
}

/// One more of the stage's items is done; from any thread.
pub fn tick() {
    if !ON.load(Ordering::Relaxed) {
        return;
    }
    let done = DONE.fetch_add(1, Ordering::Relaxed) + 1;
    let Ok(mut state) = STATE.try_lock() else {
        return;
    };
    let Some(s) = state.as_mut() else { return };
    if s.terminal && (s.shown.elapsed().as_millis() >= 100 || done == s.total) {
        s.shown = Instant::now();
        line(s, done);
    }
}

/// The work is done: the line goes.
fn finish() {
    if !ON.swap(false, Ordering::Relaxed) {
        return;
    }
    if let Some(s) = STATE.lock().unwrap().take()
        && s.terminal
    {
        eprint!("\r\x1b[2K");
        let _ = std::io::stderr().flush();
    }
}

fn line(s: &State, done: usize) {
    let count = match s.total {
        0 => String::new(),
        total => format!(" {done}/{total}"),
    };
    eprint!(
        "\r\x1b[2Kgnumonic: {}: {}{count} ({:.0} s)",
        s.what,
        s.stage,
        s.started.elapsed().as_secs_f64()
    );
    let _ = std::io::stderr().flush();
}
