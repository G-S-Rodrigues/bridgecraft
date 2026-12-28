//! Photos kept in memory beyond those on the graphics chip, so that going to them needs no decoding:
//! how much memory they may take, and which of them.
use crate::thumbs::{PREVIEW, SHARP};
use bridgecraft_core::background;
use eframe::egui::{self, ColorImage};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What can be chosen, in GB.
pub const CHOICES: [u64; 6] = [2, 3, 4, 6, 8, 10];
pub const USUAL: u64 = 4;
const G: u64 = 1 << 30;
/// Set aside for what is on the graphics chip: 12 large pictures, 100 small ones and 200 icons.
const ON_THE_CHIP: u64 = 3 * G / 10;
/// A photo of 3 by 2 as it is kept: its large picture and its small one, 4 bytes a pixel.
const USUAL_PHOTO: u64 = (PREVIEW as u64 * (PREVIEW as u64 * 2 / 3) + SHARP as u64 * (SHARP as u64 * 2 / 3)) * 4;
/// The most a kept photo can take, that of a square one.
pub const LARGEST_PHOTO: u64 = (PREVIEW as u64 * PREVIEW as u64 + SHARP as u64 * SHARP as u64) * 4;

/// Free memory that kept photos never take.
pub const SPARE: u64 = 2 * G;
/// Nothing grows until more than this is free.
const CALM: u64 = 5 * G / 2;
/// How many readings in a row have to be that good after memory was given up.
const CALM_READINGS: u32 = 10;

/// How much of so many GB pictures being decoded may hold together.
pub fn decoding(gb: u64) -> u64 { (gb * G / 2).min(2 * G) }
/// How much of so many GB the kept photos may take.
pub fn most_kept(gb: u64) -> u64 { gb * G - decoding(gb) - ON_THE_CHIP }
/// About how many photos that is, rounded down to tens.
pub fn about(gb: u64) -> u64 { most_kept(gb) / USUAL_PHOTO / 10 * 10 }

/// Places from the current photo after the fixed ones, nearest first: three ahead for each one behind,
/// and only the other side once one is used up.
pub fn further(cursor: usize, all: usize) -> impl Iterator<Item = usize> {
    // The fixed ones are the 8 after and the 3 before.
    let (mut ahead, mut behind) = (cursor.saturating_add(9)..all, (0..cursor.saturating_sub(3)).rev());
    let mut n = 0u64;
    std::iter::from_fn(move || {
        n += 1;
        if n.is_multiple_of(4) { behind.next().or_else(|| ahead.next()) } else { ahead.next().or_else(|| behind.next()) }
    })
}

/// How many fit: `sizes` are the bytes of each photo in order, None for one that isn't made yet, which
/// counts at the largest it can be.
pub fn fits(sizes: impl Iterator<Item = Option<u64>>, room: u64) -> usize {
    let mut taken = 0u64;
    sizes.take_while(|size| { taken = taken.saturating_add(size.unwrap_or(LARGEST_PHOTO)); taken <= room }).count()
}

/// What the free memory has said so far.
#[derive(Default)]
pub struct Free {
    /// The room that the readings allow. Nothing until one is known.
    limit: u64,
    /// Readings with little free, in a row.
    low: u32,
    /// Good readings in a row since memory was given up.
    calm: u32,
    gave_up: bool,
    /// How many times memory was given up.
    gave_ups: u32,
    /// Whether the last reading was between the two marks, where the room stays as it was on entering.
    between: bool,
}

impl Free {
    /// The room for kept photos after one more reading: `free` memory, the bytes `kept` now, and the
    /// `most` that the setting allows.
    #[cfg(test)]
    pub fn room(&mut self, free: Option<u64>, kept: u64, most: u64) -> u64 {
        self.heed(free, kept);
        self.at_most(most)
    }

    /// Takes in the readings since the last time, the newest last. All of them count, so that a dip between
    /// two frames is not missed; how much is given up, at most once, goes by the newest.
    pub fn after(&mut self, readings: &[Option<u64>], kept: u64) {
        let before = self.gave_ups;
        for &free in readings { self.heed(free, kept) }
        if let (true, Some(&Some(newest))) = (self.gave_ups != before, readings.last()) {
            if newest < SPARE { self.limit = kept.saturating_sub(SPARE - newest) }
        }
    }

    /// As if the readings allowed so much.
    #[cfg(test)]
    pub fn allow(&mut self, bytes: u64) { self.limit = bytes }

    /// The room without a new reading.
    pub fn at_most(&self, most: u64) -> u64 { self.limit.min(most) }

    fn heed(&mut self, free: Option<u64>, kept: u64) {
        let Some(free) = free else { return *self = Free::default() };
        if free < SPARE {
            (self.calm, self.between) = (0, false);
            self.low += 1;
            // One low reading only stops it from growing. At the second, that much is given up, and the
            // count begins anew, since the memory just let go needs a moment to come back.
            if self.low < 2 { self.limit = kept }
            else {
                (self.limit, self.low, self.gave_up) = (kept.saturating_sub(SPARE - free), 0, true);
                self.gave_ups = self.gave_ups.wrapping_add(1);
            }
            return
        }
        self.low = 0;
        if free <= CALM {
            self.calm = 0;
            // Only on entering: set anew at each reading, it would shrink with every step.
            if !self.between { (self.limit, self.between) = (kept, true) }
            return
        }
        self.between = false;
        if self.gave_up {
            self.calm += 1;
            if self.calm < CALM_READINGS { return }
            (self.gave_up, self.calm) = (false, 0);
        }
        self.limit = kept.saturating_add(free - CALM);
    }
}

/// Whether the window has to draw a frame for this reading.
/// Without a reason an app at rest draws no frames: with memory between the two marks it never does.
pub fn wakes(free: Option<u64>, can_drop: bool, wants_more: bool) -> bool {
    free.is_some_and(|f| f < SPARE && can_drop || f > CALM + LARGEST_PHOTO && wants_more)
}

/// What the thread that reads the free memory shares with the window.
#[derive(Default)]
pub struct Watch {
    /// The readings that no frame has taken yet, the newest last.
    pub readings: Vec<Option<u64>>,
    /// Whether something is kept that may be dropped, and whether far photos lack only room.
    pub can_drop: bool,
    pub wants_more: bool,
}

impl Watch {
    /// Notes a reading. Says whether the window should be woken for it.
    pub fn heard(&mut self, free: Option<u64>) -> bool {
        // Without a frame for longer than it takes to be calm again, the oldest no longer count.
        if self.readings.len() == CALM_READINGS as usize { self.readings.remove(0); }
        self.readings.push(free);
        wakes(free, self.can_drop, self.wants_more)
    }
}

/// A photo as it is kept: its large picture, and the small one of the size named.
#[derive(Default)]
struct Both { large: Option<Arc<ColorImage>>, small: Option<(u32, Arc<ColorImage>)> }

impl Both {
    fn bytes(&self) -> u64 { [self.large.as_ref(), self.small.as_ref().map(|s| &s.1)].into_iter().flatten().map(|i| bytes_of(i)).sum() }
}
fn bytes_of(i: &ColorImage) -> u64 { i.pixels().len() as u64 * 4 }

/// The pictures kept in ordinary memory, which become textures when they come near.
#[derive(Default)]
pub struct Ahead {
    /// To make textures with, once a frame has been drawn.
    pub ctx: Option<egui::Context>,
    kept: HashMap<PathBuf, Both>,
    bytes: u64,
    /// The most that the kept pictures may take together.
    pub room: u64,
    /// What the free memory has said, and what it has said since.
    pub free: Free,
    /// Whether the newest reading found less free than what kept photos never take.
    pub low: bool,
    pub watch: Arc<Mutex<Watch>>,
    /// The nearer a photo, the lower its number. The furthest go first.
    pub rank: HashMap<PathBuf, usize>,
    /// The photo in sight and its neighbours, which are never dropped.
    pub in_sight: Option<PathBuf>,
    pub near: Vec<PathBuf>,
    /// Those that the photo bar shows ahead, which are never dropped either.
    pub shown: Vec<PathBuf>,
    /// The requests for pictures that nobody waits for: they become no texture.
    pub only: HashSet<u64>,
    /// How many pictures have arrived, so that one may look again at what to ask for.
    pub arrived: u64,
    /// Small textures made from what is kept, in this frame.
    pub small_uploads: u8,
    /// Whether the window is closed to the tray.
    pub hidden: bool,
}

impl Ahead {
    pub fn large(&self, path: &Path) -> Option<&Arc<ColorImage>> { self.kept.get(path)?.large.as_ref() }
    pub fn small(&self, path: &Path, side: u32) -> Option<&Arc<ColorImage>> { self.kept.get(path)?.small.as_ref().filter(|s| s.0 == side).map(|s| &s.1) }

    pub fn put_large(&mut self, path: PathBuf, img: Arc<ColorImage>) { self.put(path, |both| both.large = Some(img)) }
    pub fn put_small(&mut self, path: PathBuf, side: u32, img: Arc<ColorImage>) { self.put(path, |both| both.small = Some((side, img))) }
    fn put(&mut self, path: PathBuf, change: impl FnOnce(&mut Both)) {
        let both = self.kept.entry(path).or_default();
        self.bytes -= both.bytes();
        change(both);
        self.bytes += both.bytes();
    }

    /// Whether any picture of this file is kept.
    pub fn holds(&self, path: &Path) -> bool { self.kept.contains_key(path) }

    /// What all the kept pictures take together.
    pub fn bytes(&self) -> u64 { self.bytes }
    #[cfg(test)]
    pub fn photos(&self) -> usize { self.kept.values().filter(|b| b.large.is_some()).count() }

    /// What a photo takes, if its large picture is kept.
    pub fn size(&self, path: &Path) -> Option<u64> { self.kept.get(path).filter(|b| b.large.is_some()).map(Both::bytes) }

    /// The file has changed.
    pub fn forget(&mut self, path: &Path) {
        if let Some(both) = self.kept.remove(path) { self.bytes -= both.bytes() }
        self.arrived += 1;
    }
    /// The same for all of these at once.
    pub fn forget_where(&mut self, gone: impl Fn(&Path) -> bool) {
        let paths: Vec<PathBuf> = self.kept.keys().filter(|p| gone(p)).cloned().collect();
        let out: Vec<Both> = paths.iter().filter_map(|p| self.kept.remove(p)).collect();
        self.bytes -= out.iter().map(Both::bytes).sum::<u64>();
        let_go(out);
        self.arrived += 1;
    }
    /// These photos have other names now. All change at once, and what is kept takes as much as before.
    pub fn follow(&mut self, to: &HashMap<&Path, &Path>) {
        let new = |p: PathBuf| to.get(p.as_path()).map_or(p, |new| new.to_path_buf());
        self.kept = std::mem::take(&mut self.kept).into_iter().map(|(p, both)| (new(p), both)).collect();
        self.rank = std::mem::take(&mut self.rank).into_iter().map(|(p, rank)| (new(p), rank)).collect();
        self.in_sight = self.in_sight.take().map(new);
        self.near = std::mem::take(&mut self.near).into_iter().map(new).collect();
        self.shown = std::mem::take(&mut self.shown).into_iter().map(new).collect();
        self.arrived += 1;
    }
    pub fn forget_all(&mut self) {
        let_go(self.kept.drain().map(|k| k.1).collect());
        self.bytes = 0;
        self.rank.clear();
        (self.in_sight, self.near, self.shown) = (None, vec![], vec![]);
        self.only.clear();
        self.arrived += 1;
    }

    /// Whether anything is kept that may be dropped.
    pub fn can_drop(&self) -> bool {
        let held: HashSet<&PathBuf> = self.in_sight.iter().chain(&self.near).chain(&self.shown).collect();
        self.kept.len() > held.iter().filter(|p| self.kept.contains_key(**p)).count()
    }

    /// Drops what goes over the room: first what has no place in line, then the furthest. Never the photo
    /// in sight, its neighbours, or what the bar shows ahead.
    pub fn trim(&mut self) {
        if self.bytes <= self.room { return }
        let held: HashSet<&PathBuf> = self.in_sight.iter().chain(&self.near).chain(&self.shown).collect();
        let mut out: Vec<(usize, PathBuf)> = self.kept.keys().filter(|p| !held.contains(p))
            .map(|p| (self.rank.get(p).copied().unwrap_or(usize::MAX), p.clone())).collect();
        out.sort_by_key(|(rank, _)| *rank);
        let mut gone = vec![];
        while self.bytes > self.room {
            let Some(both) = out.pop().and_then(|(_, path)| self.kept.remove(&path)) else { break };
            self.bytes -= both.bytes();
            gone.push(both);
        }
        let_go(gone);
    }
}

/// Giving much memory back to the system could cost a frame, so many at once go on a thread of their own.
fn let_go(gone: Vec<Both>) {
    if gone.len() > 8 { background::once("letting go of pictures", move || drop(gone)); }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;
    /// Tenths of a GB.
    fn g(tenths: u64) -> u64 { tenths * G / 10 }
    const MOST: u64 = 10 * G;

    #[test]
    fn the_setting_is_shared_out() {
        for (gb, decodes) in [(2, g(10)), (4, g(20)), (10, g(20))] {
            assert_eq!(decoding(gb), decodes, "{gb} GB");
            assert_eq!(most_kept(gb), gb * G - decodes - g(3), "{gb} GB");
        }
        assert_eq!([2, 4, 10].map(about), [70, 180, 820]);
    }

    #[test]
    fn three_ahead_for_one_behind() {
        let first = |cursor, all, n| further(cursor, all).take(n).collect::<Vec<_>>();
        assert_eq!(first(50, 1000, 8), [59, 60, 61, 46, 62, 63, 64, 45]);
        assert_eq!(first(0, 1000, 4), [9, 10, 11, 12]);
        assert_eq!(first(999, 1000, 3), [995, 994, 993], "only below");
        for (cursor, all) in [(0, 40), (20, 40), (39, 40), (2, 5), (0, 0)] {
            let mut places: Vec<usize> = further(cursor, all).collect();
            let fixed = |at: usize| at + 3 >= cursor && at <= cursor + 8;
            let wanted: Vec<usize> = (0..all).filter(|&at| !fixed(at)).collect();
            places.sort();
            assert_eq!(places, wanted, "every place once, from {cursor} of {all}");
        }
    }

    #[test]
    fn one_not_made_yet_counts_at_its_largest() {
        let made = Some(10 * MB);
        assert_eq!(fits([made, None, made, made].into_iter(), 40 * MB), 3);
        assert_eq!(fits([made, made, None, made].into_iter(), 40 * MB), 3);
        assert_eq!(fits([made; 4].into_iter(), 40 * MB), 4);
    }

    #[test]
    fn memory_is_given_up_when_little_is_free() {
        let mut f = Free::default();
        assert_eq!(f.room(Some(g(15)), g(30), MOST), g(30), "one reading gives nothing up");
        assert_eq!(f.room(Some(g(15)), g(30), MOST), g(30) - (2 * G - g(15)));
        let mut f = Free::default();
        for _ in 0..2 { f.room(Some(0), g(10), MOST); }
        assert_eq!(f.room(Some(0), 0, MOST), 0, "never below nothing");
    }

    #[test]
    fn it_grows_again_only_after_a_calm_time() {
        let mut f = Free::default();
        for _ in 0..2 { f.room(Some(g(15)), g(30), MOST); }
        let after = g(30) - (2 * G - g(15));
        for reading in 0..9 { assert_eq!(f.room(Some(g(40)), after, MOST), after, "reading {reading}") }
        assert_eq!(f.room(Some(g(40)), after, MOST), after + (g(40) - g(25)));

        for _ in 0..2 { f.room(Some(g(15)), g(30), MOST); }
        for _ in 0..5 { f.room(Some(g(40)), after, MOST); }
        f.room(Some(g(22)), after, MOST);
        for reading in 0..9 { assert_eq!(f.room(Some(g(40)), after, MOST), after, "counted anew, reading {reading}") }
        assert!(f.room(Some(g(40)), after, MOST) > after);
    }

    /// A computer on which what the app keeps lowers what is free. `others` says at each reading how much
    /// would be free with nothing kept. Gives the room at each reading.
    fn on_a_computer(others: impl Fn(usize) -> u64) -> Vec<u64> {
        let (mut f, mut kept, mut low, mut rooms) = (Free::default(), 0u64, 0, vec![]);
        for reading in 0..200 {
            let free = others(reading).saturating_sub(kept);
            low = if free < 2 * G { low + 1 } else { 0 };
            assert!(low <= 3, "little is free for {low} readings at reading {reading}");
            let room = f.room(Some(free), kept, MOST);
            // It fills a bit at a time, and lets go at once.
            kept = room.min(kept + g(2));
            rooms.push(room);
        }
        rooms
    }

    #[test]
    fn nothing_swings() {
        let rooms = on_a_computer(|_| 8 * G);
        assert!(rooms[50..].iter().all(|&r| r == rooms[50]) && rooms[50] > 0, "{:?}", &rooms[..60]);
        let rooms = on_a_computer(|reading| 8 * G - if reading / 3 % 2 == 1 { G } else { 0 });
        let grown = rooms.windows(2).skip(50).filter(|w| w[1] > w[0]).count();
        assert!(grown <= 20 && rooms[199] > 0, "grew {grown} times, and ends at {}", rooms[199]);
    }

    #[test]
    fn the_window_is_woken_only_for_a_reason() {
        for (can_drop, wants_more) in [(false, false), (false, true), (true, false), (true, true)] {
            assert_eq!(wakes(Some(g(15)), can_drop, wants_more), can_drop, "little is free");
            assert!(!wakes(Some(g(22)), can_drop, wants_more), "between the two marks nothing changes");
            assert_eq!(wakes(Some(g(26)), can_drop, wants_more), wants_more, "plenty is free");
            assert!(!wakes(None, can_drop, wants_more), "not known");
        }
    }

    #[test]
    fn unknown_means_nothing_further() {
        let mut f = Free::default();
        assert_eq!(f.room(None, 0, MOST), 0);
        f.room(Some(8 * G), 0, MOST);
        assert_eq!(f.room(None, G, MOST), 0, "also after it was known");
    }

    #[test]
    fn steps_in_between_do_not_wear_it_down() {
        let mut f = Free::default();
        let first = f.room(Some(g(22)), g(30), MOST);
        let mut last = first;
        for _ in 1..100 { last = f.room(Some(g(22)), last - 10 * MB, MOST) }
        assert_eq!((first, last), (g(30), g(30)));
    }
}
