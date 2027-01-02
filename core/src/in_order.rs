//! Hands numbers to workers and takes what they make of them in order, under two bounds:
//! how far ahead of the next one anyone may go, and how much memory all of them hold together.

use crate::background;
use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{mpsc, Condvar, Mutex, MutexGuard, PoisonError};

/// How far past the next result a worker may begin, for each worker.
const AHEAD: usize = 4;

struct Bounds { ahead: usize, limit: u64, next: usize, taken: usize, held: u64, ended: bool }

impl Bounds {
    fn new(workers: usize, limit: u64) -> Bounds { Bounds { ahead: workers * AHEAD, limit, next: 0, taken: 0, held: 0, ended: false } }
    /// The next number of `all`. None when there is none left, and `Some(None)` while it is too far ahead.
    fn number(&mut self, all: usize) -> Option<Option<usize>> {
        if self.next >= all { return None }
        if self.next >= self.taken + self.ahead { return Some(None) }
        self.next += 1;
        Some(Some(self.next - 1))
    }
    /// Takes this much memory, if there is room for it. One that is over the limit goes alone.
    fn enter(&mut self, bytes: u64) -> bool {
        let room = self.held == 0 || self.held.saturating_add(bytes) <= self.limit;
        if room { self.held += bytes }
        room
    }
    fn leave(&mut self, bytes: u64) { self.held -= bytes }
    /// A result was used, in its turn.
    fn take_one(&mut self) { self.taken += 1 }
}

struct Shared { bounds: Mutex<Bounds>, changed: Condvar }

impl Shared {
    fn bounds(&self) -> MutexGuard<'_, Bounds> { self.bounds.lock().unwrap_or_else(PoisonError::into_inner) }
    fn change(&self, how: impl FnOnce(&mut Bounds)) {
        how(&mut self.bounds());
        self.changed.notify_all();
    }
    /// Tries until `with` gives something. None if the work has ended meanwhile.
    fn when<T>(&self, stop: &AtomicBool, mut with: impl FnMut(&mut Bounds) -> Option<T>) -> Option<T> {
        let mut bounds = self.bounds();
        loop {
            if bounds.ended || stop.load(SeqCst) { return None }
            if let Some(got) = with(&mut bounds) { return Some(got) }
            bounds = background::until(&self.changed, bounds)?;
        }
    }
}

/// Wakes those who wait at the bounds, however the one who holds this comes to an end.
struct Ends<'a>(&'a Shared);
impl Drop for Ends<'_> {
    fn drop(&mut self) { self.0.change(|b| b.ended = true) }
}

/// How many numbers there are and on how many threads, how much memory they may hold together, and
/// what the one who waits for them sees and says meanwhile.
pub struct Run<'a> { pub all: usize, pub workers: usize, pub memory: u64, pub count: &'a AtomicUsize, pub stop: &'a AtomicBool }

/// Does `work` for each number below `all` on `workers` threads, each with what `keep` makes for it,
/// and hands the results to `each` on this thread, in order. `needs` says how much memory a number
/// holds while it is worked on; together they stay under `memory`. A panic gives `None`.
/// `count` goes up with each one that was worked on. False if not all reached `each`: it broke off,
/// or `stop` was set.
pub fn in_order<K, T: Send>(run: Run, needs: impl Fn(usize) -> u64 + Sync, keep: impl Fn() -> K + Sync, work: impl Fn(&K, usize) -> T + Sync,
    mut each: impl FnMut(usize, Option<T>) -> ControlFlow<()>) -> bool {
    let Run { all, workers, memory, count, stop } = run;
    let workers = workers.max(1);
    let shared = Shared { bounds: Mutex::new(Bounds::new(workers, memory)), changed: Condvar::new() };
    let (made, inbox) = mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..workers.min(all) {
            let (made, shared, needs, keep, work) = (made.clone(), &shared, &needs, &keep, &work);
            scope.spawn(move || {
                let kept = keep();
                // None from `number`: nothing is left, and others may still be at work.
                while let Some(Some(n)) = shared.when(stop, |b| match b.number(all) { None => Some(None), Some(n) => n.map(Some) }) {
                    let bytes = catch_unwind(AssertUnwindSafe(|| needs(n))).ok();
                    if shared.when(stop, |b| b.enter(bytes.unwrap_or(0)).then_some(())).is_none() { break }
                    let result = bytes.and_then(|_| catch_unwind(AssertUnwindSafe(|| work(&kept, n))).ok());
                    shared.change(|b| b.leave(bytes.unwrap_or(0)));
                    count.fetch_add(1, SeqCst);
                    if made.send((n, result)).is_err() { break }
                }
                // A stop leaves numbers that nobody will make, which others would wait behind.
                if stop.load(SeqCst) { drop(Ends(shared)) }
            });
        }
        drop(made);
        let _ends = Ends(&shared);
        let mut early = BTreeMap::new();
        for n in 0..all {
            let result = loop {
                if let Some(result) = early.remove(&n) { break result }
                let Ok((i, result)) = background::take(&inbox) else { return false };
                early.insert(i, result);
            };
            if each(n, result).is_break() { return false }
            shared.change(Bounds::take_one);
        }
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bounds_hold() {
        let mut b = Bounds::new(2, 100);
        // Nobody goes further ahead than four times the workers.
        for n in 0..8 { assert_eq!(b.number(20), Some(Some(n))) }
        assert_eq!(b.number(20), Some(None));
        b.take_one();
        assert_eq!(b.number(20), Some(Some(8)));
        assert_eq!(b.number(20), Some(None));
        assert_eq!(Bounds::new(2, 100).number(0), None);
        // Together they stay under the limit, and leaving gives back.
        assert!(b.enter(60) && b.enter(40));
        assert!(!b.enter(1));
        b.leave(40);
        assert!(!b.enter(41));
        assert!(b.enter(40));
        b.leave(60);
        b.leave(40);
        // One that is over it goes alone.
        assert!(b.enter(500));
        assert!(!b.enter(1));
        b.leave(500);
        assert!(b.enter(1));
        assert!(!b.enter(500));
    }
}
