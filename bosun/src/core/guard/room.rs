//! What one judgement of a command may spend on values put in for names, and what it has seen.
//! One count for every segment, reading and program of the command: a few short assignments can
//! stand for gigabytes of text. State of the thread, as the judges have no context to share.

use std::cell::Cell;

/// Units of a judgement: a byte of expanded text is 1, a word [`WORD`], a filled hole [`HOLE`].
const ROOM: usize = 64 * 1024;
pub(super) const WORD: usize = 16;
pub(super) const HOLE: usize = 8;

pub(super) const TOO_LONG: &str = "its variables expand to more text than the guard reads: split \
    the command into several calls, or write the values out as literals";

thread_local! {
    static LEFT: Cell<usize> = const { Cell::new(ROOM) };
    static HOST: Cell<bool> = const { Cell::new(false) };
}

/// Starts the judgement of `command`.
pub(super) fn begin(command: &str) {
    LEFT.set(ROOM);
    HOST.set(false);
    see(command);
}

/// Notes a text the command runs (a script file).
pub(super) fn see(text: &str) {
    if !HOST.get() {
        let named = super::api::norm(text).to_ascii_lowercase();
        HOST.set(named.contains("api.github.com"));
    }
}

/// Whether a text of the command names the API host: a tunnel may then serve it on `localhost`.
pub(super) fn names_host() -> bool {
    HOST.get()
}

/// Takes `n` units; `false` once they are used up, for every later call too.
pub(super) fn spend(n: usize) -> bool {
    let left = LEFT.get().checked_sub(n);
    LEFT.set(left.unwrap_or(0));
    left.is_some()
}
