//! Reads and writes ratings, labels and keywords away from the window.
use crate::lang::t;
use bridgecraft_core::arranged;
use bridgecraft_core::background::{self, Next, Worker};
use bridgecraft_core::facts::{self, Facts};
use bridgecraft_core::entry::{self, Stamp};
use bridgecraft_core::kept::Kept;
use bridgecraft_core::meta::{self, Edit, Opened};
use bridgecraft_core::xmp::Tags;
use eframe::egui;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};

/// Every read takes a ticket when it starts and every write when it ends, so
/// the higher ticket is the newer truth, in whatever order they arrive.
pub type Ticket = u64;

/// What to do to a file. All of it waits in one line, so that two never write one file at once.
pub enum Work { Edit(Edit), /** A quarter turn, to the right or else to the left. */ Turn(bool), /** The path is that of the folder. */ Arrange(Vec<PathBuf>) }

/// What was done.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Did { Read, Tagged, /** So its picture has to be made again. */ Turned, Arranged }

pub struct Done {
    pub path: PathBuf,
    pub ticket: Ticket,
    pub result: Result<Tags, String>,
    pub did: Did,
    /// The file before and after a write that worked.
    pub stamps: Option<Stamps>,
}

/// How a file was before and after a write, told in two ways. They can differ: Windows dates a
/// file with a second stream anew while the new one takes its place. The watcher has to know what
/// is on the disk, and a thumbnail is only carried along with what the write itself put there.
pub struct Stamps {
    /// Looked up around the write.
    pub looked_up: (Stamp, Stamp),
    /// As the write made the file, if it replaced the photo with one of the same picture.
    /// The window doesn't go by these yet: the writer has used them already.
    #[cfg_attr(not(test), expect(dead_code))]
    pub written: Option<(Stamp, Stamp)>,
}

/// Reads files in the background and sends the window what it finds.
#[derive(Clone)]
pub struct Reports { pub tags: mpsc::Sender<Done>, facts: mpsc::Sender<(PathBuf, Ticket, Facts)>, tickets: Arc<AtomicU64>, ctx: egui::Context }

impl Reports {
    fn ticket(&self) -> Ticket { self.tickets.fetch_add(1, Ordering::SeqCst) }
    pub fn repaint(&self) { self.ctx.request_repaint() }
    /// Whether the file could be read. If not, the window is only told on the last
    /// try, since the file may be halfway through a save.
    pub fn read_tags(&self, path: &Path, last_try: bool) -> bool {
        let ticket = self.ticket();
        let result = guarded(|| meta::read(path));
        let ok = result.is_ok();
        if ok || last_try {
            let _ = self.tags.send(Done { path: path.into(), ticket, result, did: Did::Read, stamps: None });
            self.repaint();
        }
        ok
    }
    pub fn read_facts(&self, path: &Path) {
        let ticket = self.ticket();
        // One strange file must not cost the rest theirs.
        let found = std::panic::catch_unwind(|| facts::read(path)).unwrap_or_else(|_| unread());
        let _ = self.facts.send((path.into(), ticket, found));
        self.repaint();
    }
    /// Both from one opening of the file, with one ticket, taken before it is opened.
    fn read_both(&self, path: &Path, tags: impl Fn(&mut Opened) -> Result<Tags, String>, facts: impl Fn(&mut Opened) -> Facts) {
        let ticket = self.ticket();
        let mut o = Opened::at(path);
        // Each on its own, so that what trips up one doesn't cost the other.
        let result = guarded(|| tags(&mut o));
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| facts(&mut o))).unwrap_or_else(|_| unread());
        // The facts first, so that a window that has a file's tags has its facts too.
        let _ = self.facts.send((path.into(), ticket, found));
        let _ = self.tags.send(Done { path: path.into(), ticket, result, did: Did::Read, stamps: None });
        self.repaint();
    }
}

/// The facts of a file that couldn't be read.
fn unread() -> Facts { Facts { unreadable: true, ..Default::default() } }

/// One strange file must never stop the thread that reads or saves the others.
pub(crate) fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err(t("BridgeCraft couldn't make sense of this file").into()))
}

/// What is left to read in one folder: first what is on screen, then the rest in order.
#[derive(Default)]
struct Line { left: HashSet<PathBuf>, order: std::vec::IntoIter<PathBuf>, first: VecDeque<PathBuf> }

impl Line {
    fn new(paths: Vec<PathBuf>) -> Self { Line { left: paths.iter().cloned().collect(), order: paths.into_iter(), first: Default::default() } }
    fn next(&mut self) -> Option<PathBuf> {
        while let Some(p) = self.first.pop_front() {
            if self.left.remove(&p) { return Some(p) }
        }
        self.order.find(|p| self.left.remove(p))
    }
}

/// A write that waits, with the store of thumbnails that goes along with it.
type Job = (PathBuf, Work, Option<Arc<Kept>>);

pub struct Tagger {
    /// Where thumbnails are kept, if they are.
    pub kept: Option<Arc<Kept>>,
    line: Arc<Mutex<Line>>,
    edits: Option<mpsc::Sender<Job>>,
    writer: Option<Worker<()>>,
    pub reports: Reports,
    pub done: mpsc::Receiver<Done>,
    pub facts: mpsc::Receiver<(PathBuf, Ticket, Facts)>,
    reading: Arc<AtomicU64>,
    pub pending: usize,
}

impl Tagger {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, done) = mpsc::channel();
        let (facts_tx, facts) = mpsc::channel();
        let (edits, inbox) = mpsc::channel::<Job>();
        let reports = Reports { tags: tx, facts: facts_tx, tickets: Default::default(), ctx: ctx.clone() };
        let out = reports.clone();
        let writer = background::keep(move || {
            let (path, work, kept) = match background::take(&inbox) { Ok(e) => e, Err(next) => return next };
            let before = entry::stamp(&path);
            let did = match work { Work::Edit(_) => Did::Tagged, Work::Turn(_) => Did::Turned, Work::Arrange(_) => Did::Arranged };
            let mut written = None;
            let result = guarded(|| match work { Work::Edit(e) => meta::edit_seen(&path, &[e]).map(|done| { written = done.rewritten; done.new }), Work::Turn(right) => meta::turn::turn(&path, right).and_then(|_| meta::read(&path)), Work::Arrange(all) => arranged::save(&path, &all).map(|_| Tags::default()).map_err(|e| e.to_string()) });
            // Its size, and for a RAW photo which way up it goes.
            if did == Did::Turned && result.is_ok() { out.read_facts(&path) }
            let looked_up = if result.is_ok() { before.zip(entry::stamp(&path)) } else { None };
            // Here and not in the window, which takes in no reports while it closes. And before the
            // report, after which the window asks for the thumbnail again.
            if let Some(kept) = kept {
                // Whatever goes wrong here changes nothing about the write, and the next one still comes.
                let _ = guarded(|| {
                    match (written, looked_up) {
                        (Some((was, is)), _) => kept.carry((&path, was), (&path, is)),
                        // The turns of a RAW photo are part of the names, and its file stays as it was.
                        (None, Some((was, is))) if did == Did::Turned && !entry::is_raw(&entry::ext_of(&path)) => kept.turned(&path, [was, is]),
                        _ => {}
                    }
                    Ok(())
                });
            }
            let stamps = looked_up.map(|looked_up| Stamps { looked_up, written });
            let _ = out.tags.send(Done { path, ticket: out.ticket(), result, did, stamps });
            out.repaint();
            Next::Again
        });
        Tagger { kept: None, line: Default::default(), edits: Some(edits), writer: Some(writer), reports, done, facts, reading: Default::default(), pending: 0 }
    }

    /// Says whether it was sent. If so, one `Done` comes back for it.
    pub fn edit(&mut self, path: PathBuf, edit: Edit) -> bool { self.work(path, Work::Edit(edit)) }
    pub fn turn(&mut self, path: PathBuf, right: bool) { self.work(path, Work::Turn(right)); }
    pub fn arrange(&mut self, folder: PathBuf, order: Vec<PathBuf>) { self.work(folder, Work::Arrange(order)); }
    fn work(&mut self, path: PathBuf, work: Work) -> bool {
        let sent = self.edits.as_ref().is_some_and(|e| e.send((path, work, self.kept.clone())).is_ok());
        self.pending += usize::from(sent);
        sent
    }

    /// Starts reading a folder's tags and what the headers say. A newer call
    /// stops an older one. Gives the ticket from which on its readings count.
    pub fn read(&mut self, paths: Vec<PathBuf>) -> Ticket { self.share(paths, background::many(), |o| o.tags(), facts::of) }

    /// The same, with so many readers and with these readings.
    pub fn share<T, F>(&mut self, paths: Vec<PathBuf>, readers: usize, tags: T, facts: F) -> Ticket
    where T: Fn(&mut Opened) -> Result<Tags, String> + Clone + Send + 'static, F: Fn(&mut Opened) -> Facts + Clone + Send + 'static {
        let mine = self.reading.fetch_add(1, Ordering::SeqCst) + 1;
        let readers = readers.min(paths.len());
        // Every file it reads is opened after this.
        let from = self.reports.tickets.load(Ordering::SeqCst);
        // A list for each folder, so that readers stuck on the one before aren't missing from this one.
        self.line = Arc::new(Mutex::new(Line::new(paths)));
        for _ in 0..readers {
            let (latest, reports, line) = (self.reading.clone(), self.reports.clone(), self.line.clone());
            let (tags, facts) = (tags.clone(), facts.clone());
            background::keep(move || {
                if latest.load(Ordering::SeqCst) != mine { return Next::Stop }
                // Held only for this.
                let next = line.lock().unwrap().next();
                let Some(path) = next else { return Next::Stop };
                reports.read_both(&path, &tags, &facts);
                Next::Again
            });
        }
        from
    }

    /// What to read before the rest, in place of what was asked for last.
    pub fn read_first(&self, on_screen: Vec<PathBuf>) { self.line.lock().unwrap().first = on_screen.into() }
}

impl Drop for Tagger {
    /// Finishes queued writes before the app closes.
    fn drop(&mut self) {
        self.edits = None;
        if let Some(w) = self.writer.take() { let _ = w.join(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridgecraft_core::clock::Instant;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Condvar;
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(20);

    #[test]
    fn a_panic_becomes_an_error() {
        assert_eq!(super::guarded(|| Ok(1)), Ok(1));
        assert!(super::guarded(|| -> Result<(), String> { panic!("on purpose, for a test") }).is_err());
    }

    fn tagger() -> Tagger { Tagger::new(&egui::Context::default()) }
    /// Names of files that the readings of these tests never open.
    fn files(folder: &str, n: usize) -> Vec<PathBuf> { (0..n).map(|i| Path::new(folder).join(format!("{i}.jpg"))).collect() }
    fn reports_of(t: &Tagger, n: usize) -> Vec<Done> { (0..n).map(|i| t.done.recv_timeout(WAIT).unwrap_or_else(|_| panic!("only {i} of {n} arrived"))).collect() }

    #[test]
    fn readers_share_a_folder() {
        let mut t = tagger();
        // How many are inside a reading, and the most there have been.
        let inside = Arc::new((Mutex::new((0, 0)), Condvar::new()));
        let (seen, until) = (inside.clone(), Instant::now() + WAIT);
        t.share(files("a", 100), 4, move |_| {
            let (count, bell) = &*seen;
            let mut n = count.lock().unwrap();
            *n = (n.0 + 1, n.1.max(n.0 + 1));
            bell.notify_all();
            let (mut n, _) = bell.wait_timeout_while(n, until.saturating_duration_since(Instant::now()), |n| n.1 < 4).unwrap();
            n.0 -= 1;
            Ok(Tags::default())
        }, |_| Facts::default());
        let paths: HashSet<PathBuf> = reports_of(&t, 100).into_iter().map(|d| d.path).collect();
        assert_eq!(inside.0.lock().unwrap().1, 4, "readers inside a reading at once");
        assert_eq!(paths.len(), 100);
    }

    #[test]
    fn tags_never_arrive_before_the_facts() {
        let mut t = tagger();
        // So many, since the two reports of one file are only a moment apart.
        t.share(files("a", 20_000), 4, |_| Ok(Tags::default()), |_| Facts::default());
        let mut facts = std::collections::HashMap::new();
        for _ in 0..20_000 {
            let d = reports_of(&t, 1).remove(0);
            facts.extend(t.facts.try_iter().map(|(p, ticket, _)| (p, ticket)));
            assert_eq!(facts.get(&d.path), Some(&d.ticket), "the facts of {:?}", d.path);
        }
    }

    #[test]
    fn a_newer_folder_stops_every_reader_of_the_older_one() {
        let mut t = tagger();
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (entered, held) = mpsc::channel::<()>();
        let (shut, count) = (gate.clone(), Arc::new(AtomicUsize::new(0)));
        let read = count.clone();
        t.share(files("old", 20), 4, move |_| {
            read.fetch_add(1, Ordering::SeqCst);
            let _ = entered.send(());
            drop(shut.1.wait_timeout_while(shut.0.lock().unwrap(), WAIT, |open| !*open).unwrap());
            Ok(Tags::default())
        }, |_| Facts::default());
        let inside = (0..4).take_while(|_| held.recv_timeout(WAIT).is_ok()).count();
        assert_eq!(inside, 4, "readers held inside the older folder");
        t.share(files("new", 10), 4, |_| Ok(Tags::default()), |_| Facts::default());
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        // The channel closes when the last of the older readers is gone.
        let ended = Instant::now();
        while held.recv_timeout(WAIT) != Err(mpsc::RecvTimeoutError::Disconnected) { assert!(ended.elapsed() < WAIT, "the older readers go on") }
        assert!(count.load(Ordering::SeqCst) <= 4, "the older folder had {} files read", count.load(Ordering::SeqCst));
        let mut new = HashSet::new();
        while new.len() < 10 {
            let d = reports_of(&t, 1).remove(0);
            if d.path.starts_with("new") { new.insert(d.path); }
        }
    }

    #[test]
    fn a_file_that_panics_costs_only_itself() {
        let mut t = tagger();
        let all = files("a", 20);
        let (bad_tags, bad_facts) = (all[3].clone(), all[7].clone());
        let (in_tags, in_facts) = (bad_tags.clone(), bad_facts.clone());
        t.share(all, 3,
            move |o| { assert!(o.path() != in_tags, "on purpose, for a test"); Ok(Tags { rating: 2, ..Default::default() }) },
            move |o| { assert!(o.path() != in_facts, "on purpose, for a test"); Facts { bits: Some(8), ..Default::default() } });
        let done = reports_of(&t, 20);
        let facts: std::collections::HashMap<PathBuf, Facts> = t.facts.try_iter().map(|(p, _, f)| (p, f)).collect();
        assert_eq!((done.len(), facts.len()), (20, 20));
        for d in done {
            assert_eq!(d.result.is_err(), d.path == bad_tags, "the tags of {:?}", d.path);
            assert_eq!(facts[&d.path].bits, (d.path != bad_facts).then_some(8), "the facts of {:?}", d.path);
        }
    }

    #[test]
    fn facts_that_panic_count_as_unreadable() {
        let mut t = tagger();
        let all = files("a", 3);
        let bad = all[1].clone();
        let in_facts = bad.clone();
        t.share(all, 2, |_| Ok(Tags::default()), move |o| { assert!(o.path() != in_facts, "on purpose, for a test"); Facts::default() });
        reports_of(&t, 3);
        let facts: Vec<(PathBuf, bool)> = t.facts.try_iter().map(|(p, _, f)| (p, f.unreadable)).collect();
        assert_eq!(facts.len(), 3);
        for (p, unreadable) in facts { assert_eq!(unreadable, p == bad, "{p:?}") }
    }

    #[test]
    fn a_reading_says_from_which_ticket_on_it_counts() {
        let mut t = tagger();
        let (inside, entered) = mpsc::channel();
        let (go, told) = mpsc::channel::<()>();
        let told = Arc::new(Mutex::new(told));
        let first = t.share(files("old", 1), 1, move |_| {
            let _ = inside.send(());
            let _ = told.lock().unwrap().recv_timeout(WAIT);
            Ok(Tags::default())
        }, |_| Facts::default());
        entered.recv_timeout(WAIT).unwrap();
        let second = t.share(files("new", 4), 2, |_| Ok(Tags::default()), |_| Facts::default());
        go.send(()).unwrap();
        let done = reports_of(&t, 5);
        assert!(second > first);
        for d in done { assert_eq!(d.ticket >= second, d.path.starts_with("new"), "{:?} with {} from {second}", d.path, d.ticket) }
    }

    #[test]
    fn what_is_on_screen_comes_first() {
        let all = files("a", 10);
        let mut line = Line::new(all.clone());
        for p in &all[..3] { assert_eq!(line.next().as_ref(), Some(p)) }
        line.first = [all[7].clone(), all[1].clone(), PathBuf::from("unknown"), all[5].clone()].into();
        let rest: Vec<PathBuf> = std::iter::from_fn(|| line.next()).collect();
        assert_eq!(rest, [7, 5, 3, 4, 6, 8, 9].map(|i| all[i].clone()));
    }
}
