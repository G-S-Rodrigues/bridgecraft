//! Pictures are decoded on background threads; the window only uploads them.
#[cfg(not(target_arch = "wasm32"))]
use bridgecraft_core::background;
use bridgecraft_core::entry::{self, ext_of, Entry, Kind, Stamp};
use bridgecraft_core::icons::Session;
use crate::ahead::{self, Ahead, Watch};
use bridgecraft_core::clock::Instant;
use bridgecraft_core::kept::Kept;
use bridgecraft_core::meta::turn;
use bridgecraft_core::sheet::{self, SIDE};
use bridgecraft_core::rename::Step;
use bridgecraft_core::pictures::{self, can_show, Ours};
use eframe::egui::{self, ColorImage, Rect, TextureFilter, TextureHandle, TextureOptions};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

/// The sizes of thumbnails, and those of them that are saved for the next time.
pub use bridgecraft_core::kept::{SHARP, THUMB, TIERS as KEPT_SIZES};
pub const PREVIEW: u32 = 1800;
const KEEP_THUMBS: usize = 400;
const KEEP_SHARP: usize = 100;
/// The one in sight and those prepared around it. A browser prepares only one each side.
const KEEP_PREVIEWS: usize = if cfg!(target_arch = "wasm32") { 6 } else { 12 };
pub use bridgecraft_core::pictures::OWN_SIZE;
/// Graphics cards have a largest size, so a full-size picture comes in pieces.
const PIECE: usize = 2048;
/// The size system icons are fetched at.
const ICON: u32 = 256;
const KEEP_ICONS: usize = 200;
/// Small pictures that are kept in ordinary memory, made into textures in one frame.
const SMALL_A_FRAME: u8 = 4;
/// Pictures being decoded at the same time may hold this much together. Named once, where the workers are started.
const MOST_DECODING: u64 = 2 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Want {
    Icon,
    /// The file's contents, no wider or higher than this.
    Picture(u32),
}
/// An icon that a whole file type shares has a relative name, `*.txt`, which no
/// real path here has.
type Key = (PathBuf, Want);
/// What is known about the memory that a job takes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Needs { Unknown, /** A worker is reading the file's header. */ BeingRead, Known(u64) }
/// A picture to make, the file to make it from, and which request it answers.
#[derive(Clone)]
struct Job { key: Key, from: PathBuf, request: u64, needs: Needs, /** A smaller picture of it that comes from the same decoding. */ also: Option<u32>, bar: Option<BarJob> }
impl Job {
    fn new(key: Key, from: PathBuf, request: u64) -> Job {
        // An icon has no size to read.
        let needs = if key.1 == Want::Icon { Needs::Known(0) } else { Needs::Unknown };
        Job { key, from, request, needs, also: None, bar: None }
    }
}
/// Of a job for the photo bar: any worker may do it, or only the one that asks the system.
#[derive(Clone, Copy, Debug, PartialEq)]
enum BarJob { Any, System, Far }
/// What came of a job, and which request it answers.
type Made = (Key, u64, Option<Vec<Piece>>);
/// Part of a picture, and where in it that begins. Small ones are one piece.
type Piece = ([usize; 2], ColorImage);
/// Only one worker asks the system for pictures. That can be slow, and our own
/// decoders go on in the others.
#[derive(Clone, Copy, PartialEq)]
enum Worker { Quick, AsksSystem }
#[derive(Default)]
struct Jobs {
    /// Jobs nobody has looked at.
    new: VecDeque<Job>,
    /// Those our own decoders can't do.
    system: VecDeque<Job>,
    /// Held by what is being decoded now.
    in_use: u64,
    /// What the photo bar would like, the nearest first. Made when nothing else waits.
    bar: VecDeque<Job>,
    /// How many of the bar's are being done, and how many may be at once.
    bar_begun: usize,
    most_for_bar: usize,
    /// Workers with nothing to do, counted around the wait in `next`, and how many of them the bar has to leave so.
    resting: usize,
    leave: usize,
    /// Photos to be kept, the nearest first: what the bar shows ahead, marked `Any`, and those further
    /// away, marked `Far`.
    ahead: VecDeque<Job>,
    /// How many of the far ones are being done, and how many may be at once.
    ahead_begun: usize,
    most_ahead: usize,
    /// The share of the setting that decoding may hold, and of the free memory that far ones may.
    limit: Option<u64>,
    far_memory: Option<u64>,
    /// The pictures that were decoded, or begun.
    #[cfg(test)]
    decoded: Vec<(PathBuf, u32)>,
}
/// The lines that wait for those that are wanted, in the order they are taken from.
#[derive(Clone, Copy, PartialEq)]
enum Waiting { Shown, Bar, Far }
/// What a worker does with a job.
#[derive(Debug, PartialEq)]
enum Task { /** It stays in line meanwhile. */ Size, Make, AskSystem }

impl Jobs {
    /// Newest first. A photo that has to wait for memory holds up older ones that need some, or it could
    /// wait for ever. It never holds up those that need none, nor the system's.
    fn pick(&mut self, worker: Worker, most: u64) -> Option<(Job, Task)> {
        let most = self.limit.map_or(most, |limit| most.min(limit));
        // The mark of a photo to be kept counts only while it waits.
        if worker == Worker::AsksSystem { if let Some(job) = self.system.pop_back() { return Some((Job { bar: None, ..job }, Task::AskSystem)) } }
        let mut one_waits = false;
        for i in (0..self.new.len()).rev() {
            match self.new[i].needs {
                Needs::Unknown => { self.new[i].needs = Needs::BeingRead; return Some((self.new[i].clone(), Task::Size)) }
                Needs::Known(n) if n == 0 || !one_waits && (self.in_use == 0 || self.in_use + n <= most) => {
                    self.in_use += n;
                    #[cfg(test)]
                    if let Want::Picture(side) = self.new[i].key.1 { self.decoded.push((self.new[i].from.clone(), side)) }
                    return self.new.remove(i).map(|job| (job, Task::Make));
                }
                Needs::Known(_) => one_waits = true,
                Needs::BeingRead => {}
            }
        }
        if !self.new.is_empty() { return None }
        [Waiting::Shown, Waiting::Bar, Waiting::Far].into_iter().find_map(|which| self.pick_waiting(which, worker, most))
    }

    /// What nothing waits for comes last: only a few at a time, with a worker left over for the next photo,
    /// and never with more than half of the memory.
    fn pick_waiting(&mut self, which: Waiting, worker: Worker, most: u64) -> Option<(Job, Task)> {
        let far = which == Waiting::Far;
        let (begun, places) = if far { (self.ahead_begun, self.most_ahead) } else { (self.bar_begun, self.most_for_bar) };
        if begun >= places || self.resting < self.leave { return None }
        // Far ones may also not take the last of the free memory, though one alone always may.
        let room = if far && begun > 0 { (most / 2).min(self.far_memory.unwrap_or(u64::MAX)) } else { most / 2 };
        let line = if which == Waiting::Bar { &mut self.bar } else { &mut self.ahead };
        for i in 0..line.len() {
            let mark = line[i].bar;
            if which != Waiting::Bar && (mark == Some(BarJob::Far)) != far { continue }
            let for_system = mark == Some(BarJob::System);
            // The system's worker makes what others can only when it is the only one.
            if match worker { Worker::Quick => for_system, Worker::AsksSystem => !for_system && self.leave > 0 } { continue }
            let (job, task) = match line[i].needs {
                Needs::Unknown => {
                    line[i].needs = Needs::BeingRead;
                    (line[i].clone(), Task::Size)
                }
                Needs::Known(n) if for_system || n == 0 || self.in_use + n <= room => {
                    let job = line.remove(i)?;
                    if for_system {
                        (job, Task::AskSystem)
                    } else {
                        self.in_use += n;
                        #[cfg(test)]
                        if let Want::Picture(side) = job.key.1 { self.decoded.push((job.from.clone(), side)) }
                        (job, Task::Make)
                    }
                }
                Needs::Known(_) | Needs::BeingRead => continue,
            };
            *(if far { &mut self.ahead_begun } else { &mut self.bar_begun }) += 1;
            return Some((job, task))
        }
        None
    }

    /// A photo to be kept that is looked at after all goes with those that are wanted.
    fn wanted(&mut self, request: u64) {
        if let Some(job) = self.ahead.iter().position(|j| j.request == request).and_then(|at| self.ahead.remove(at)) {
            self.new.push_back(Job { bar: None, ..job });
        } else if let Some(job) = self.system.iter_mut().find(|j| j.request == request) {
            job.bar = None;
        }
    }

    /// Writes down what a job's header said, unless the job is gone by now.
    fn looked(&mut self, request: u64, needs: u64) {
        if let Some(job) = self.new.iter_mut().chain(&mut self.bar).chain(&mut self.ahead).find(|j| j.request == request) { job.needs = Needs::Known(needs) }
    }
}

/// The memory that a job holds while it is decoded. Dropping it gives it back, also after a panic.
struct Held<'a> { queue: &'a (Mutex<Jobs>, Condvar), bytes: u64, /** One of the bar's places. */ bar: bool }
impl Drop for Held<'_> {
    fn drop(&mut self) {
        if self.bytes == 0 && !self.bar { return }
        let mut queue = self.queue.0.lock().unwrap_or_else(PoisonError::into_inner);
        queue.in_use -= self.bytes;
        if self.bar { queue.bar_begun -= 1 }
        drop(queue);
        self.queue.1.notify_all();
    }
}

/// The place of a far photo among those that are being done.
struct FarPlace<'a>(&'a (Mutex<Jobs>, Condvar));
impl Drop for FarPlace<'_> {
    fn drop(&mut self) {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner).ahead_begun -= 1;
        self.0.1.notify_all();
    }
}

/// How much memory decoding a picture may take: 4 bytes a pixel, 8 at its own size. Small ones aren't counted.
fn needs_for(pixels: Option<u64>, kind: Kind, side: u32) -> u64 {
    const NOT_COUNTED: u64 = 16_000_000;
    /// A RAW photo's header may name only its small picture, or nothing.
    const LEAST_RAW: u64 = 40_000_000;
    if !can_show(kind) { return 0 }
    let pixels = match pixels { Some(n) if kind == Kind::Raw => n.max(LEAST_RAW), Some(n) => n, None => LEAST_RAW };
    let bytes = pixels.saturating_mul(if side == OWN_SIZE { 8 } else { 4 });
    // A header may claim any size, and what is in use is added to this.
    if bytes <= NOT_COUNTED { 0 } else { bytes.min(1 << 40) }
}

/// Reads the file's header, so never under the lock.
pub(crate) fn needs(path: &Path, side: u32) -> u64 { pictures::pixels(path).map_or(0, |n| needs_for(n, Kind::of(path), side)) }
type Queue = Arc<(Mutex<Jobs>, Condvar)>;

/// Takes on the small picture of a photo whose large one is about to be asked for, unless it is there or has
/// been begun. The large one is `request`, and the size given back goes on its job.
fn claim_small(slots: &mut HashMap<Key, Slot>, jobs: &mut Jobs, small: Option<u32>, path: &Path, request: u64, clock: u64) -> Option<u32> {
    let side = small?;
    let kind = Kind::of(path);
    if !can_show(kind) { return None }
    let key = (path.to_path_buf(), Want::Picture(side));
    // The small picture of a RAW photo is another, smaller one inside the file, which is quick to read.
    // One that waits for the bar is let go, so that it is asked for again, ahead of the bar.
    if kind == Kind::Raw {
        if let Some(at) = jobs.bar.iter().position(|j| j.key == key) {
            jobs.bar.remove(at);
            slots.remove(&key);
        }
        return None
    }
    let Some(slot) = slots.get_mut(&key) else {
        slots.insert(key, Slot { pic: Pic::Loading, used: clock, request });
        return Some(side)
    };
    if !matches!(slot.pic, Pic::Loading) { return None }
    // Only one that still waits: the large one's job makes it.
    [&mut jobs.new, &mut jobs.system, &mut jobs.bar].into_iter().find_map(|line| line.iter().position(|j| j.key == key).and_then(|at| line.remove(at)))?;
    (slot.request, slot.used) = (request, clock);
    Some(side)
}

#[derive(Clone)]
pub enum Pic { Loading, Failed, Ready(TextureHandle), /** One in its own size, which is the first of these. */ Pieces(egui::Vec2, Arc<Vec<(Rect, TextureHandle)>>) }

/// In the thread that decodes, since a large one takes a moment.
fn cut(img: ColorImage, want: Want) -> Vec<Piece> {
    let [w, h] = img.resolution();
    if want != Want::Picture(OWN_SIZE) { return vec![([0, 0], img)] }
    let all = (0..h).step_by(PIECE).flat_map(|y| (0..w).step_by(PIECE).map(move |x| [x, y]));
    all.map(|[x, y]| {
        let (wide, high) = (PIECE.min(w - x), PIECE.min(h - y));
        ([x, y], ColorImage::new([wide, high], (y..y + high).flat_map(|row| img.pixels()[row * w + x..][..wide].iter().copied()).collect()))
    }).collect()
}
struct Slot { pic: Pic, used: u64, request: u64 }

pub struct Thumbs {
    queue: Queue,
    pub kept: Option<Arc<Kept>>,
    results: mpsc::Receiver<Made>,
    slots: HashMap<Key, Slot>,
    clock: u64,
    requests: u64,
    /// The size of the small pictures. One comes along with every large one. None: each is made by itself, as in a browser.
    pub small: Option<u32>,
    /// How many GB the photos may be kept and decoded in.
    pub memory: u64,
    /// Photos kept in ordinary memory, beyond those that are textures.
    ahead: Ahead,
    /// How each file was when it was listed, before any picture of it in memory was read.
    /// None: one of them may be older than the file.
    seen: HashMap<PathBuf, Option<Stamp>>,
}

/// Programs, shortcuts and folders each have their own icon. So may files with
/// no ending. Everything else shares one with its type.
fn has_own_icon(path: &Path, kind: Kind) -> bool {
    kind == Kind::Folder || matches!(ext_of(path).as_str(), "" | "app" | "cur" | "exe" | "ico" | "lnk" | "msi" | "scr" | "url")
}

/// What an icon is remembered by.
fn icon_name(path: &Path, kind: Kind) -> PathBuf {
    if has_own_icon(path, kind) { path.to_path_buf() } else { format!("*.{}", ext_of(path)).into() }
}

impl Thumbs {
    /// Thumbnails that took a while are `kept` for the next time, if there is a place for them.
    pub fn new(ctx: &egui::Context, kept: Option<Kept>) -> Self {
        let kept = kept.map(Arc::new);
        let queue: Queue = Default::default();
        let (tx, results) = mpsc::channel();
        start_workers(&queue, &tx, ctx, kept.clone(), MOST_DECODING);
        let mut ahead = Ahead::default();
        ahead.ctx = Some(ctx.clone());
        Thumbs { queue, kept, results, slots: HashMap::new(), clock: 0, requests: 0, small: None, memory: ahead::USUAL, ahead, seen: HashMap::new() }
    }

    pub fn get(&mut self, path: &Path, size: u32) -> &Pic { self.request((path.to_path_buf(), Want::Picture(size)), path) }

    /// Asks for the large pictures of the photos that may be shown next, and puts what waits in order:
    /// first what is still to be made of the photo `in_sight`, then `nearest_first`. The photo in
    /// sight is only moved up, never asked for: it may be online only, and asking would download it.
    pub fn prepare(&mut self, in_sight: Option<&Path>, nearest_first: &[PathBuf]) {
        let clock = self.clock;
        // The last to be put in line is the first to be made.
        let near = nearest_first.iter().rev().map(|p| (p.as_path(), PREVIEW, true));
        let shown = in_sight.into_iter().flat_map(|p| [THUMB, SHARP, OWN_SIZE, PREVIEW].map(|side| (p, side, false)));
        let mut waiting = vec![];
        // Those of the near ones that need only a texture, the furthest first.
        let mut kept = vec![];
        let jumped = self.ahead.in_sight.as_deref() != in_sight;
        self.ahead.in_sight = in_sight.map(Path::to_path_buf);
        self.ahead.near = nearest_first.to_vec();
        let mut queue = self.queue.0.lock().unwrap();
        for (from, side, ask) in near.chain(shown) {
            let key = (from.to_path_buf(), Want::Picture(side));
            if let Some(slot) = self.slots.get_mut(&key) {
                slot.used = clock;
                if self.ahead.only.remove(&slot.request) { queue.wanted(slot.request) }
                if matches!(slot.pic, Pic::Loading) { waiting.push((key, from, None)) }
            } else if ask && self.ahead.large(from).is_some() {
                kept.push(key);
            } else if ask {
                self.requests += 1;
                let also = claim_small(&mut self.slots, &mut queue, self.small, from, self.requests, clock);
                self.slots.insert(key.clone(), Slot { pic: Pic::Loading, used: clock, request: self.requests });
                waiting.push((key, from, Some((self.requests, also))));
            }
        }
        // The frame that shows a new photo uploads only that one, and each frame after it one more.
        if !jumped {
            if let Some(key) = kept.pop() {
                if let Some(pic) = self.pic_of_kept(&key) { self.slots.insert(key, Slot { pic, used: clock, request: 0 }); }
            }
        }
        if !kept.is_empty() { if let Some(ctx) = &self.ahead.ctx { ctx.request_repaint() } }
        if waiting.is_empty() { return }
        let Jobs { new: line, system, .. } = &mut *queue;
        for (key, from, new) in waiting {
            match new {
                Some((request, also)) => line.push_back(Job { also, ..Job::new(key, from.to_path_buf(), request) }),
                // One that a worker has taken stays with it. Any other moves up in the line it waits in.
                None => for jobs in [&mut *line, &mut *system] {
                    if let Some(at) = jobs.iter().position(|j| j.key == key) {
                        let job = jobs.remove(at);
                        jobs.extend(job);
                        break
                    }
                }
            }
        }
        self.queue.1.notify_all();
    }

    /// What is there of a photo: small, or else large. Asks for nothing.
    pub fn there(&mut self, path: &Path) -> Option<&TextureHandle> {
        let small = self.small.unwrap_or(SHARP);
        let wanted = (path.to_path_buf(), Want::Picture(small));
        if !self.slots.contains_key(&wanted) && self.ahead.small(path, small).is_some() {
            // Only a few a frame: a wide bar full of them would hold up the frame that shows the photo.
            if self.ahead.small_uploads < SMALL_A_FRAME {
                self.ahead.small_uploads += 1;
                if let Some(pic) = self.pic_of_kept(&wanted) { self.slots.insert(wanted, Slot { pic, used: self.clock, request: 0 }); }
            } else if let Some(ctx) = &self.ahead.ctx {
                ctx.request_repaint();
            }
        }
        let (side, key) = self.first_ready(path, [small, if small == SHARP { THUMB } else { SHARP }, PREVIEW])?;
        let clock = self.clock;
        let slot = self.slots.get_mut(&key)?;
        // How many large ones are kept isn't the bar's business.
        if side != PREVIEW { slot.used = clock }
        if let Pic::Ready(t) = &slot.pic { Some(t) } else { None }
    }

    fn first_ready(&self, path: &Path, sizes: [u32; 3]) -> Option<(u32, Key)> {
        let mut keys = sizes.into_iter().map(|s| (s, (path.to_path_buf(), Want::Picture(s))));
        keys.find(|(_, k)| self.slots.get(k).is_some_and(|s| matches!(s.pic, Pic::Ready(_))))
    }

    /// The photos in the bar that have no picture, the nearest first. It takes back what it asked for before
    /// and isn't named now.
    pub fn fill_bar(&mut self, wanted: &[PathBuf]) {
        let clock = self.clock;
        let wanted = if self.small.is_some() { wanted } else { &[] };
        let mut queue = self.queue.0.lock().unwrap();
        let mut waiting: HashMap<PathBuf, Job> = HashMap::new();
        for job in std::mem::take(&mut queue.bar) {
            // A worker may hand back one for the system after its picture was taken back or asked for anew.
            if !self.slots.get(&job.key).is_some_and(|s| s.request == job.request) { continue }
            if wanted.contains(&job.from) && job.key.1 == Want::Picture(self.small.unwrap_or_default()) {
                waiting.insert(job.from.clone(), job);
            } else {
                self.slots.remove(&job.key);
            }
        }
        let Some(side) = self.small else { return };
        let mut added = false;
        for path in wanted {
            if let Some(job) = waiting.remove(path) {
                if let Some(slot) = self.slots.get_mut(&job.key) { slot.used = clock }
                queue.bar.push_back(job);
                continue
            }
            // Of a kept photo only the small picture serves the bar, which uploads no large one for it.
            let mut there = self.ahead.small(path, side).is_some();
            for other in [THUMB, SHARP, PREVIEW] {
                let Some(slot) = self.slots.get_mut(&(path.clone(), Want::Picture(other))) else { continue };
                // The large one of a RAW photo that is only to be kept brings no small one with it.
                if other == PREVIEW && matches!(slot.pic, Pic::Loading) && self.ahead.only.contains(&slot.request) && Kind::of(path) == Kind::Raw { continue }
                there = true;
                if other == side { slot.used = clock }
            }
            if there { continue }
            self.requests += 1;
            let key = (path.clone(), Want::Picture(side));
            self.slots.insert(key.clone(), Slot { pic: Pic::Loading, used: clock, request: self.requests });
            queue.bar.push_back(Job { bar: Some(BarJob::Any), ..Job::new(key, path.clone(), self.requests) });
            added = true;
        }
        if added { self.queue.1.notify_all() }
    }

    /// Asks for the photos to be kept: those the bar `shown` ahead, and those `further` away as far as
    /// there is room, the nearest first.
    /// It takes back what waits and isn't named now; what a worker has stays with it.
    pub fn make_ahead<'a>(&mut self, shown: &[PathBuf], further: impl Iterator<Item = &'a Path>) {
        // The nearest first: the photo in sight, its neighbours, what the bar shows, then the rest.
        let near: Vec<PathBuf> = self.ahead.in_sight.iter().chain(&self.ahead.near).cloned().collect();
        let first = near.iter().chain(shown).map(PathBuf::as_path).map(|p| (p, false));
        let all = first.chain(further.map(|p| (p as &Path, true)));
        self.ahead.shown = shown.to_vec();
        self.ahead.rank.clear();
        // A photo that can't be decoded will never be kept, so it takes nobody's place.
        let size = |thumbs: &Thumbs, path: &Path| {
            let failed = thumbs.slots.get(&(path.to_path_buf(), Want::Picture(PREVIEW))).is_some_and(|s| matches!(s.pic, Pic::Failed));
            if failed { Some(0) } else { thumbs.ahead.size(path) }
        };
        let (mut order, mut taken): (Vec<&Path>, u64) = (vec![], 0);
        // Where the far ones begin, and whether some of them have no room.
        let (mut first_far, mut left_out) = (0, false);
        for (path, far) in all {
            // Beyond what there is room for, the rest of a folder of thousands needn't be looked at.
            if far && taken > self.ahead.room { left_out = true; break }
            if self.ahead.rank.contains_key(path) { continue }
            self.ahead.rank.insert(path.to_path_buf(), order.len());
            order.push(path);
            if !far { first_far = order.len() }
            taken = taken.saturating_add(size(self, path).unwrap_or(ahead::LARGEST_PHOTO));
        }
        // Of the far ones only as many as there is room for, each at its largest until it is made.
        let fits = ahead::fits(order.iter().map(|p| size(self, p)), self.ahead.room);
        self.ahead.trim();
        {
            let can_drop = self.ahead.can_drop();
            let mut watch = self.ahead.watch.lock().unwrap();
            // More free memory gives no more room than the setting does.
            let more = (left_out || order.len() > fits.max(first_far)) && self.ahead.room < ahead::most_kept(self.memory);
            (watch.can_drop, watch.wants_more) = (can_drop, more);
        }

        let (clock, small) = (self.clock, self.small);
        let mut queue = self.queue.0.lock().unwrap();
        let marked = take_marked(&mut queue.system, &mut self.slots, &mut self.ahead);
        // What waits, and whether it has gone to the system's line.
        let mut waiting: HashMap<PathBuf, (Job, bool)> = queue.ahead.drain(..).map(|job| (job.from.clone(), (job, false))).collect();
        waiting.extend(marked.into_iter().map(|job| (job.from.clone(), (job, true))));

        // A far one that needs more than the share doesn't start here, so it doesn't count among those
        // that wait, or a few giants would stop all others.
        let half = queue.limit.unwrap_or(MOST_DECODING).min(MOST_DECODING) / 2;
        let (mut far_waiting, most_waiting) = (0, 2 * queue.most_ahead);
        let named = order.iter().enumerate().skip(near.len().min(order.len())).filter_map(|(rank, &path)| {
            if rank < first_far { Some((path, BarJob::Any)) } else { (rank < fits && !self.ahead.low).then_some((path, BarJob::Far)) }
        });
        for (path, mark) in named {
            let far = mark == BarJob::Far;
            if let Some((job, system)) = waiting.get(path) {
                let counts = far && !matches!(job.needs, Needs::Known(n) if n > half);
                if counts && far_waiting >= most_waiting { continue }
                far_waiting += usize::from(counts);
                let (job, system) = (Job { bar: Some(mark), ..job.clone() }, *system);
                for side in [Some(PREVIEW), job.also] {
                    let Some(slot) = side.and_then(|s| self.slots.get_mut(&(path.to_path_buf(), Want::Picture(s)))) else { continue };
                    slot.used = clock;
                }
                waiting.remove(path);
                // The system's line is taken from its end, so the nearest goes there last.
                if system { queue.system.push_front(job) } else { queue.ahead.push_back(job) }
                continue
            }
            let key = (path.to_path_buf(), Want::Picture(PREVIEW));
            if self.ahead.large(path).is_some() || self.slots.contains_key(&key) { continue }
            if far {
                if far_waiting >= most_waiting { continue }
                far_waiting += 1;
            } else if small.is_some_and(|side| self.ahead.small(path, side).is_some()) || self.first_ready(path, [SHARP, THUMB, THUMB]).is_some() {
                // The bar has its picture already. The large one comes when the photo comes near.
                continue
            }
            // A small picture that someone else waits for stays theirs.
            let also = small.filter(|&side| self.slots.get(&(path.to_path_buf(), Want::Picture(side)))
                .is_none_or(|slot| queue.bar.iter().any(|j| j.request == slot.request)));
            self.requests += 1;
            let also = claim_small(&mut self.slots, &mut queue, also, path, self.requests, clock);
            self.slots.insert(key.clone(), Slot { pic: Pic::Loading, used: clock, request: self.requests });
            self.ahead.only.insert(self.requests);
            queue.ahead.push_back(Job { also, bar: Some(mark), ..Job::new(key, path.to_path_buf(), self.requests) });
        }
        drop_jobs(&mut self.slots, &mut self.ahead, waiting.into_values().map(|w| w.0));
        if !queue.ahead.is_empty() { self.queue.1.notify_all() }
    }

    /// Takes back what waits in the far line.
    fn take_back_far(&mut self) {
        let far = |job: &Job| job.bar == Some(BarJob::Far);
        let mut queue = self.queue.0.lock().unwrap();
        let (gone, stays): (VecDeque<Job>, VecDeque<Job>) = std::mem::take(&mut queue.ahead).into_iter().partition(far);
        queue.ahead = stays;
        let (marked, near): (Vec<Job>, Vec<Job>) = take_marked(&mut queue.system, &mut self.slots, &mut self.ahead).into_iter().partition(far);
        // What the bar shows stays, at the end of the system's line that is taken last.
        for job in near.into_iter().rev() { queue.system.push_front(job) }
        drop_jobs(&mut self.slots, &mut self.ahead, gone.into_iter().chain(marked));
    }

    /// Takes back all that waits to be kept.
    pub fn take_back(&mut self) {
        self.ahead.shown.clear();
        self.ahead.watch.lock().unwrap().wants_more = false;
        let mut queue = self.queue.0.lock().unwrap();
        let marked = take_marked(&mut queue.system, &mut self.slots, &mut self.ahead);
        let waiting = std::mem::take(&mut queue.ahead);
        drop_jobs(&mut self.slots, &mut self.ahead, waiting.into_iter().chain(marked));
    }

    /// How many pictures are still loading, whether or not they were asked for in the last frame.
    #[cfg(test)]
    pub fn loading(&self) -> usize { self.slots.iter().filter(|(k, s)| k.1 != Want::Icon && matches!(s.pic, Pic::Loading)).count() }
    /// The photos that wait in the bar's line.
    #[cfg(test)]
    pub fn bar_waiting(&self) -> Vec<PathBuf> { self.queue.0.lock().unwrap().bar.iter().map(|j| j.from.clone()).collect() }
    /// The stamp noted for this file, if one is.
    #[cfg(test)]
    pub fn noted(&self, path: &Path) -> Option<Option<Stamp>> { self.seen.get(path).copied() }
    /// Whether any picture of this file has been asked for.
    #[cfg(test)]
    pub fn asked_of(&self, path: &Path) -> bool { self.slots.keys().any(|k| k.1 != Want::Icon && k.0 == path) }
    /// How many pictures and icons were ever asked for.
    #[cfg(test)]
    pub fn requests(&self) -> u64 { self.requests }
    /// Lets so many workers make what waits in the bar's line.
    #[cfg(test)]
    pub fn let_the_bar(&self, workers: usize) {
        self.queue.0.lock().unwrap().most_for_bar = workers;
        self.queue.1.notify_all();
    }
    /// As if the thread that reads the free memory had found so much.
    #[cfg(test)]
    pub fn say_free(&mut self, bytes: u64) { hear(&self.ahead.watch, &self.queue, self.ahead.ctx.as_ref(), Some(bytes)) }
    /// What decoding may hold together, if a setting says so.
    #[cfg(test)]
    pub fn decoding_share(&self) -> Option<u64> { self.queue.0.lock().unwrap().limit }
    #[cfg(test)]
    pub fn kept_bytes(&self) -> u64 { self.ahead.bytes() }
    /// How many photos are kept with their large picture.
    #[cfg(test)]
    pub fn kept_photos(&self) -> usize { self.ahead.photos() }
    #[cfg(test)]
    pub fn is_kept(&self, path: &Path) -> bool { self.ahead.large(path).is_some() }
    #[cfg(test)]
    pub fn rank_of(&self, path: &Path) -> Option<usize> { self.ahead.rank.get(path).copied() }
    /// How many photos wait to be decoded and kept.
    #[cfg(test)]
    pub fn waiting_to_be_kept(&self) -> usize {
        let q = self.queue.0.lock().unwrap();
        q.ahead.len() + q.system.iter().filter(|j| j.bar.is_some()).count()
    }
    /// Keeps the workers from starting any far photo, or lets them again.
    #[cfg(test)]
    pub fn hold_far(&self, held: bool) {
        let mut q = self.queue.0.lock().unwrap();
        if held { q.ahead_begun += 1000 } else { q.ahead_begun -= 1000 }
        self.queue.1.notify_all();
    }
    /// As if this large picture had been made and kept.
    #[cfg(test)]
    pub fn keep_one(&mut self, path: PathBuf, img: ColorImage) { self.ahead.put_large(path, Arc::new(img)) }
    /// Lets the kept photos take so much, whatever the free memory says.
    #[cfg(test)]
    pub fn keep_at_most(&mut self, bytes: u64) {
        self.ahead.free.allow(bytes);
        self.ahead.room = bytes;
    }

    /// Reads the free memory once a second from now on.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn watch_memory(&self) {
        let (watch, queue, ctx) = (self.ahead.watch.clone(), self.queue.clone(), self.ahead.ctx.clone());
        background::keep(move || {
            hear(&watch, &queue, ctx.as_ref(), bridgecraft_core::memory::free());
            background::pause(Duration::from_secs(1));
            background::Next::Again
        });
    }

    /// Does what the free memory asks for: how much is kept, and what is dropped. With the window `hidden`
    /// in the tray, only the photo in sight and its neighbours stay.
    pub fn heed_memory(&mut self, hidden: bool) {
        self.ahead.hidden = hidden;
        self.heed();
    }

    fn heed(&mut self) {
        let readings = std::mem::take(&mut self.ahead.watch.lock().unwrap().readings);
        if let Some(&newest) = readings.last() {
            self.ahead.free.after(&readings, self.ahead.bytes());
            self.queue.0.lock().unwrap().far_memory = newest.map(|free| free.saturating_sub(ahead::SPARE));
            self.queue.1.notify_all();
            self.ahead.low = newest.is_some_and(|free| free < ahead::SPARE);
            if self.ahead.low { self.take_back_far() }
        }
        if self.ahead.hidden {
            // Also what is on its way, or a window that nobody sees would fill up again.
            self.take_back();
            self.ahead.arrived += 1;
        }
        self.ahead.room = if self.ahead.hidden { 0 } else { self.ahead.free.at_most(ahead::most_kept(self.memory)) };
        let decoding = Some(ahead::decoding(self.memory));
        if std::mem::replace(&mut self.queue.0.lock().unwrap().limit, decoding) != decoding { self.queue.1.notify_all() }
        self.ahead.trim();
        let can_drop = self.ahead.can_drop();
        self.ahead.watch.lock().unwrap().can_drop = can_drop;
    }
    #[cfg(test)]
    pub fn icons_asked(&self) -> usize { self.slots.keys().filter(|k| k.1 == Want::Icon).count() }

    /// What was decoded, in the order it was begun.
    #[cfg(test)]
    pub fn decoded(&self) -> Vec<(PathBuf, u32)> { self.queue.0.lock().unwrap().decoded.clone() }

    /// Lets go of the sheet's pictures of all photos but these, ready or waiting.
    pub fn keep_sheet(&mut self, keep: &[PathBuf]) {
        let gone = |key: &Key| key.1 == Want::Picture(SIDE) && !keep.contains(&key.0);
        let mut queue = self.queue.0.lock().unwrap();
        let Jobs { new, system, bar, ahead, .. } = &mut *queue;
        for line in [new, system, bar, ahead] { line.retain(|job| !gone(&job.key)) }
        drop(queue);
        self.slots.retain(|key, _| !gone(key));
    }

    /// The photos whose sheet picture is ready or asked for, and those of them that still wait in line.
    #[cfg(test)]
    pub fn of_sheet(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let of = |key: &Key| (key.1 == Want::Picture(SIDE)).then(|| key.0.clone());
        (self.slots.keys().filter_map(of).collect(), self.queue.0.lock().unwrap().new.iter().filter_map(|j| of(&j.key)).collect())
    }

    /// Whether this photo's sheet picture has arrived, or can't be made.
    pub fn sheet_made(&self, path: &Path) -> bool {
        self.slots.get(&(path.to_path_buf(), Want::Picture(SIDE))).is_some_and(|s| !matches!(s.pic, Pic::Loading))
    }

    /// The small or large picture of this photo that is a texture already. Asks for nothing, makes none
    /// and doesn't count as use.
    pub fn ready(&self, path: &Path) -> Option<&TextureHandle> {
        let (_, key) = self.first_ready(path, [SHARP, THUMB, PREVIEW])?;
        if let Pic::Ready(t) = &self.slots.get(&key)?.pic { Some(t) } else { None }
    }

    /// A picture that was made before. Asks for nothing.
    pub fn had(&mut self, path: &Path) -> Option<&TextureHandle> {
        let clock = self.clock;
        if self.first_ready(path, [PREVIEW, SHARP, THUMB]).is_none() {
            // The small one first, which is cheaper to upload.
            for side in [self.small.unwrap_or(SHARP), PREVIEW] {
                let key = (path.to_path_buf(), Want::Picture(side));
                if self.slots.contains_key(&key) { continue }
                if let Some(pic) = self.pic_of_kept(&key) { self.slots.insert(key, Slot { pic, used: clock, request: 0 }); break }
            }
        }
        let (_, key) = self.first_ready(path, [PREVIEW, SHARP, THUMB])?;
        let slot = self.slots.get_mut(&key)?;
        slot.used = clock;
        if let Pic::Ready(t) = &slot.pic { Some(t) } else { None }
    }

    /// Of the pictures (not icons) asked for in the last frame: how many are done, and how many are
    /// still loading. One that failed is done, or a damaged photo would be waited for without end.
    #[cfg(test)]
    pub fn asked_for(&self) -> (usize, usize) {
        let asked = self.slots.iter().filter(|(k, s)| k.1 != Want::Icon && s.used == self.clock);
        let loading = asked.clone().filter(|(_, s)| matches!(s.pic, Pic::Loading)).count();
        (asked.count() - loading, loading)
    }

    /// Whether this photo's large picture is ready, and whether something of it is on screen: the large
    /// or the `small` picture, or the icon drawn once both have failed.
    /// Neither this nor `asked_for` asks for a picture or marks one as used.
    #[cfg(test)]
    pub fn state_of(&self, path: &Path, small: u32) -> (bool, bool) {
        let pic = |side| self.slots.get(&(path.to_path_buf(), Want::Picture(side))).map(|s| &s.pic);
        let (large, small) = (pic(PREVIEW), pic(small));
        let ready = |p: Option<&Pic>| matches!(p, Some(Pic::Ready(_)));
        let failed = |p: Option<&Pic>| matches!(p, Some(Pic::Failed));
        (ready(large), ready(large) || ready(small) || failed(large) && failed(small))
    }

    /// The icon the system uses for a file.
    pub fn icon(&mut self, path: &Path, kind: Kind) -> Option<egui::TextureId> {
        let name = icon_name(path, kind);
        if let Pic::Ready(t) = self.request((name, Want::Icon), path) { Some(t.id()) } else { None }
    }
    /// None for a file that is online only, since asking for it could download the file,
    /// and for a drive, which might not answer.
    pub fn icon_of(&mut self, e: &Entry) -> Option<egui::TextureId> { if e.online_only || e.drive.is_some() { None } else { self.icon(&e.path, e.kind) } }

    /// An icon that is in memory. Asks the system for nothing.
    pub fn icon_there(&mut self, e: &Entry) -> Option<egui::TextureId> {
        if e.online_only || e.drive.is_some() { return None }
        let clock = self.clock;
        let slot = self.slots.get_mut(&(icon_name(&e.path, e.kind), Want::Icon))?;
        let Pic::Ready(t) = &slot.pic else { return None };
        slot.used = clock;
        Some(t.id())
    }

    /// Whether no picture of this file can be had: one failed, and none is on its way.
    pub fn failed(&self, path: &Path) -> bool {
        let pics = [THUMB, SHARP, PREVIEW].map(|s| self.slots.get(&(path.to_path_buf(), Want::Picture(s))).map(|s| &s.pic));
        pics.iter().any(|p| matches!(p, Some(Pic::Failed))) && !pics.iter().any(|p| matches!(p, Some(Pic::Loading)))
    }

    fn request(&mut self, key: Key, from: &Path) -> &Pic {
        let clock = self.clock;
        if let Some(slot) = self.slots.get(&key) {
            // Someone looks at it after all.
            if self.ahead.only.remove(&slot.request) {
                self.queue.0.lock().unwrap().wanted(slot.request);
                self.queue.1.notify_all();
            }
        } else if let Some(pic) = self.pic_of_kept(&key) {
            self.slots.insert(key.clone(), Slot { pic, used: clock, request: 0 });
        } else {
            self.requests += 1;
            let mut queue = self.queue.0.lock().unwrap();
            let mut job = Job::new(key.clone(), from.to_path_buf(), self.requests);
            if key.1 == Want::Picture(PREVIEW) { job.also = claim_small(&mut self.slots, &mut queue, self.small, from, self.requests, clock) }
            queue.new.push_back(job);
            self.queue.1.notify_all();
        }
        let requests = self.requests;
        let slot = self.slots.entry(key).or_insert_with(|| Slot { pic: Pic::Loading, used: clock, request: requests });
        slot.used = clock;
        &slot.pic
    }

    /// What the kept photos may take together.
    pub fn room(&self) -> u64 { self.ahead.room }
    /// Whether so little is free that nothing further away is asked for.
    pub fn low(&self) -> bool { self.ahead.low }
    /// Raised whenever a picture arrives or is forgotten.
    pub fn arrived(&self) -> u64 { self.ahead.arrived }

    /// Whether the large picture of this photo is kept, is a texture, or is on its way.
    pub fn has_large(&self, path: &Path) -> bool {
        self.ahead.large(path).is_some() || self.slots.contains_key(&(path.to_path_buf(), Want::Picture(PREVIEW)))
    }

    /// A texture of a picture that is kept, if this one is.
    fn pic_of_kept(&self, key: &Key) -> Option<Pic> {
        let Want::Picture(side) = key.1 else { return None };
        let img = if side == PREVIEW { self.ahead.large(&key.0) } else { self.ahead.small(&key.0, side) }?;
        Some(Pic::Ready(self.ahead.ctx.as_ref()?.load_texture("picture", img.clone(), TextureOptions::LINEAR)))
    }

    /// The file has changed. What is on screen stays until its new picture is
    /// ready; the rest is made again when it is next shown.
    pub fn refresh(&mut self, path: &Path) {
        let clock = self.clock;
        let mut queue = self.queue.0.lock().unwrap();
        // The bar asks again for what it still waited for.
        for job in std::mem::take(&mut queue.bar) {
            if job.key.0 != path { queue.bar.push_back(job) }
            else if matches!(self.slots.get(&job.key), Some(s) if s.request == job.request && matches!(s.pic, Pic::Loading)) { self.slots.remove(&job.key); }
        }
        // What nobody waits for is asked for again where it belongs.
        self.slots.retain(|k, s| k.0 != path || s.used + 1 >= clock && !self.ahead.only.contains(&s.request));
        self.ahead.forget(path);
        // The old picture may be on screen until the new one is ready.
        self.seen.insert(path.to_path_buf(), None);
        let Jobs { new, system, ahead, .. } = &mut *queue;
        for jobs in [new, system, ahead] { jobs.retain(|job| job.key.0 != path) }
        let kind = Kind::of(path);
        let large = (path.to_path_buf(), Want::Picture(PREVIEW));
        // A large and a small picture that both stay are made again from one decoding.
        let both = self.small.filter(|_| can_show(kind) && kind != Kind::Raw && self.slots.contains_key(&large))
            .map(|side| (path.to_path_buf(), Want::Picture(side))).filter(|k| self.slots.contains_key(k));
        // The large one first, since it may take the small one with it.
        let mut keys: Vec<Key> = self.slots.keys().filter(|k| k.0 == path && Some(*k) != both.as_ref()).cloned().collect();
        keys.sort_by_key(|k| *k != large);
        for key in keys {
            // Its large one may have taken it on just now.
            if queue.new.iter().any(|j| j.key.0 == path && j.also.map(Want::Picture) == Some(key.1)) { continue }
            self.requests += 1;
            let mut job = Job::new(key.clone(), path.to_path_buf(), self.requests);
            if key == large {
                job.also = match &both {
                    Some(small) => {
                        if let Some(slot) = self.slots.get_mut(small) { slot.request = self.requests }
                        self.small
                    }
                    None => claim_small(&mut self.slots, &mut queue, self.small, path, self.requests, clock),
                };
            }
            if let Some(slot) = self.slots.get_mut(&key) { slot.request = self.requests }
            queue.new.push_back(job);
        }
        self.queue.1.notify_all();
    }

    /// These files are no longer there. Nothing of their pictures stays, or another of the same name would
    /// be shown as one of them. All in one pass, however many they are.
    pub fn gone_all(&mut self, gone: &HashSet<&Path>) {
        if !gone.is_empty() { self.drop_of(|p| gone.contains(p)) }
    }

    /// Nothing stays of the pictures of these files, nor of what waits for them.
    fn drop_of(&mut self, gone: impl Fn(&Path) -> bool) {
        let picture = |key: &Key| key.1 != Want::Icon && gone(&key.0);
        let mut queue = self.queue.0.lock().unwrap();
        let Jobs { new, system, bar, ahead, .. } = &mut *queue;
        for line in [new, system, bar, ahead] { line.retain(|job| !picture(&job.key)) }
        drop(queue);
        self.slots.retain(|key, _| !picture(key));
        self.seen.retain(|path, _| !gone(path));
        self.ahead.forget_where(gone);
    }

    /// These files are listed. Pictures of them are read from now on.
    pub fn note_files(&mut self, files: &[Entry]) {
        // One that was asked for before it was listed may be older than what was listed.
        let pictured: HashSet<&Path> = self.slots.keys().filter(|k| k.1 != Want::Icon).map(|k| k.0.as_path()).collect();
        for f in files {
            if self.seen.contains_key(&f.path) { continue }
            let early = pictured.contains(f.path.as_path()) || self.ahead.holds(&f.path);
            self.seen.insert(f.path.clone(), (!early).then(|| f.stamp()));
        }
    }

    /// Icons still on their way are asked for again: the file they were to be read from may be gone.
    pub fn forget_waiting_icons(&mut self) {
        self.queue.0.lock().unwrap().new.retain(|job| job.key.1 != Want::Icon);
        self.slots.retain(|k, s| k.1 != Want::Icon || !matches!(s.pic, Pic::Loading));
    }

    /// BridgeCraft changed this file, and not its picture.
    pub fn tagged(&mut self, path: &Path, before: Stamp, after: Stamp) {
        if let Some(was) = self.seen.get_mut(path).filter(|was| **was == Some(before)) { *was = Some(after) }
    }

    /// The place was listed again. Pictures stay only for files that are as they were before those were read.
    pub fn retain_known(&mut self, files: &[Entry]) {
        let listed: HashMap<&Path, Stamp> = files.iter().map(|f| (f.path.as_path(), f.stamp())).collect();
        let mut seen = std::mem::take(&mut self.seen);
        // Without `is_some` a file that is not known and no longer listed would count as unchanged.
        seen.retain(|path, was| was.is_some() && listed.get(path.as_path()) == was.as_ref());
        self.drop_of(|path| !seen.contains_key(path));
        self.seen = seen;
        // Failed ones get another chance.
        self.slots.retain(|k, s| k.1 == Want::Icon || !matches!(s.pic, Pic::Failed));
        self.note_files(files);
    }

    /// These photos have new names. Call it after the rename, and before the place is listed again.
    pub fn follow(&mut self, steps: &[Step]) {
        let to: HashMap<&Path, &Path> = steps.iter().filter(|s| s.from != s.to).map(|s| (s.from.as_path(), s.to.as_path())).collect();
        if to.is_empty() { return }
        // What is there under a new name that no photo leaves belonged to a file that is gone.
        let new: HashSet<&Path> = to.values().copied().collect();
        self.drop_of(|p| new.contains(p) && !to.contains_key(p));
        // Jobs of the old names go, and are asked for in the next frame. An icon's would leave its slot
        // waiting for ever: `load_again` sees to those.
        let mut queue = self.queue.0.lock().unwrap();
        let Jobs { new, system, bar, ahead, .. } = &mut *queue;
        for line in [new, system, bar, ahead] { line.retain(|job| job.key.1 == Want::Icon || !to.contains_key(job.key.0.as_path())) }
        drop(queue);
        // Each map is taken apart and built again, so that a swap can't put one photo's picture over another's.
        // Of a renamed photo only what is ready goes along, and only if the stamp of its file is known: one that
        // was noticed to have changed still shows its old picture. The rest is asked for again. Without its
        // request no answer from before finds it, also once it is back under its old name.
        self.slots = std::mem::take(&mut self.slots).into_iter().filter_map(|(key, slot)| match to.get(key.0.as_path()) {
            Some(new) if key.1 != Want::Icon => (matches!(slot.pic, Pic::Ready(_)) && matches!(self.seen.get(&key.0), Some(Some(_))))
                .then(|| ((new.to_path_buf(), key.1), Slot { request: 0, ..slot })),
            _ => Some((key, slot)),
        }).collect();
        self.seen = std::mem::take(&mut self.seen).into_iter().map(|(p, was)| (to.get(p.as_path()).map_or(p, |new| new.to_path_buf()), was)).collect();
        self.ahead.follow(&to);
    }

    /// Call once a frame.
    pub fn update(&mut self, ctx: &egui::Context) {
        self.clock += 1;
        self.ahead.ctx = Some(ctx.clone());
        self.ahead.small_uploads = 0;
        while let Ok((key, request, img)) = self.results.try_recv() {
            self.ahead.arrived += 1;
            let only = self.ahead.only.contains(&request);
            // A small picture is kept with its large one, not when it was made for the grid alone.
            let beside_large = matches!(key.1, Want::Picture(side) if Some(side) == self.small) && (only || self.ahead.large(&key.0).is_some()
                || self.slots.get(&(key.0.clone(), Want::Picture(PREVIEW))).is_some_and(|s| s.request == request));
            let Some(slot) = self.slots.get(&key).filter(|s| s.request == request) else { continue };
            // A picture that can't be made again is better old than missing. Not the sheet's: the PDF leaves
            // such a photo out.
            if img.is_none() && key.1 != Want::Picture(SIDE) && matches!(slot.pic, Pic::Ready(_) | Pic::Pieces(..)) { continue }
            // Icons are often drawn far smaller than they are; mipmaps keep them smooth.
            let how = if key.1 == Want::Icon { TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear)) } else { TextureOptions::LINEAR };
            let pic = match img {
                None => Pic::Failed,
                Some(all) if key.1 == Want::Picture(OWN_SIZE) => {
                    // Enlarged, each pixel shows as it is.
                    let how = TextureOptions { magnification: TextureFilter::Nearest, ..TextureOptions::LINEAR };
                    let mut size = egui::Vec2::ZERO;
                    let pieces = all.into_iter().map(|([x, y], i)| {
                        let r = Rect::from_min_size(egui::pos2(x as f32, y as f32), egui::vec2(i.resolution()[0] as f32, i.resolution()[1] as f32));
                        size = size.max(r.max.to_vec2());
                        (r, ctx.load_texture("part of a picture", i, how))
                    }).collect();
                    Pic::Pieces(size, Arc::new(pieces))
                }
                Some(mut all) => match all.pop() {
                    None => Pic::Failed,
                    Some((_, i)) => {
                        let i = Arc::new(i);
                        let kept = match key.1 {
                            Want::Picture(PREVIEW) => { self.ahead.put_large(key.0.clone(), i.clone()); true }
                            Want::Picture(side) if beside_large => { self.ahead.put_small(key.0.clone(), side, i.clone()); true }
                            _ => false,
                        };
                        // One that nobody waits for becomes no texture.
                        if kept && only { self.slots.remove(&key); continue }
                        Pic::Ready(ctx.load_texture("picture", i, how))
                    }
                },
            };
            if let Some(slot) = self.slots.get_mut(&key) { slot.pic = pic }
        }
        self.heed();
        for (want, keep) in [(Want::Picture(THUMB), KEEP_THUMBS), (Want::Picture(SHARP), KEEP_SHARP), (Want::Icon, KEEP_ICONS), (Want::Picture(PREVIEW), KEEP_PREVIEWS), (Want::Picture(OWN_SIZE), 1)] { self.evict(want, keep) }
    }

    /// Lets go of the ones not seen for longest, but never of what is on screen.
    fn evict(&mut self, want: Want, keep: usize) {
        let mut ready: Vec<(u64, Key)> = self.slots.iter()
            .filter(|(k, s)| k.1 == want && matches!(s.pic, Pic::Ready(_) | Pic::Pieces(..)))
            .map(|(k, s)| (s.used, k.clone())).collect();
        ready.sort_by_key(|(used, _)| *used);
        let extra = ready.len().saturating_sub(keep);
        for (used, k) in ready.into_iter().take(extra) {
            if used + 1 < self.clock { self.slots.remove(&k); }
        }
    }

    pub fn drop_whole(&mut self) { self.slots.retain(|k, _| k.1 != Want::Picture(OWN_SIZE)) }
    /// Drops the pictures. Icons that are ready stay, since folders share them.
    pub fn clear(&mut self) {
        // What is being decoded stays counted.
        let mut queue = self.queue.0.lock().unwrap();
        queue.new.clear();
        queue.system.clear();
        queue.bar.clear();
        queue.ahead.clear();
        drop(queue);
        self.ahead.forget_all();
        self.seen.clear();
        self.slots.retain(|k, s| k.1 == Want::Icon && !matches!(s.pic, Pic::Loading));
    }
    /// To make everything again, also what took too long before.
    pub fn clear_all(&mut self) { self.clear(); self.slots.clear(); pictures::try_all_again() }
}

/// Takes in one reading of the free memory. What decoding holds comes back within half a second, so it
/// counts as free: without that, one round of decoding would push out photos that are made again right after.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))] // a page can't tell how much is free
fn hear(watch: &Mutex<Watch>, queue: &Queue, ctx: Option<&egui::Context>, free: Option<u64>) {
    let free = free.map(|f| f.saturating_add(queue.0.lock().unwrap().in_use));
    if watch.lock().unwrap().heard(free) { if let Some(ctx) = ctx { ctx.request_repaint() } }
}

/// Takes the jobs of photos to be kept out of the system's line. A worker may have handed one back after
/// its picture was taken back or asked for anew: that one is forgotten. One that has come near meanwhile
/// is wanted now: it loses its mark and is taken next.
fn take_marked(system: &mut VecDeque<Job>, slots: &mut HashMap<Key, Slot>, ahead: &mut Ahead) -> Vec<Job> {
    let (marked, others): (VecDeque<Job>, VecDeque<Job>) = std::mem::take(system).into_iter().partition(|j| j.bar.is_some());
    *system = others;
    let (marked, stale): (Vec<Job>, Vec<Job>) = marked.into_iter().partition(|j| slots.get(&j.key).is_some_and(|s| s.request == j.request));
    drop_jobs(slots, ahead, stale.into_iter());
    let (kept, wanted): (Vec<Job>, Vec<Job>) = marked.into_iter().partition(|j| ahead.only.contains(&j.request));
    system.extend(wanted.into_iter().map(|job| Job { bar: None, ..job }));
    kept
}

/// Forgets jobs that were taken out of their line, and the places kept for their pictures.
fn drop_jobs(slots: &mut HashMap<Key, Slot>, ahead: &mut Ahead, jobs: impl Iterator<Item = Job>) {
    let gone: HashSet<u64> = jobs.map(|j| j.request).collect();
    if gone.is_empty() { return }
    slots.retain(|_, slot| !gone.contains(&slot.request));
    ahead.only.retain(|request| !gone.contains(request));
}

/// How many of so many threads may work for the photo bar, and how many it has to leave resting.
#[cfg(not(target_arch = "wasm32"))]
fn share_for_bar(threads: usize) -> (usize, usize) { ((threads / 7).max(1), usize::from(threads > 1)) }

/// How many of so many threads may work for photos further away.
#[cfg(not(target_arch = "wasm32"))]
fn share_ahead(threads: usize) -> usize { (threads / 2).max(1) }

/// The workers for so many threads. One of them asks the system.
#[cfg(not(target_arch = "wasm32"))]
fn crew(all: usize) -> impl Iterator<Item = Worker> { std::iter::repeat_n(Worker::Quick, all.saturating_sub(1)).chain([Worker::AsksSystem]) }

#[cfg(not(target_arch = "wasm32"))]
fn start_workers(queue: &Queue, results: &mpsc::Sender<Made>, ctx: &egui::Context, kept: Option<Arc<Kept>>, most: u64) {
    let threads = background::many();
    {
        let mut jobs = queue.0.lock().unwrap();
        (jobs.most_for_bar, jobs.leave) = share_for_bar(threads);
        jobs.most_ahead = share_ahead(threads);
    }
    for worker in crew(threads) {
        let (queue, results, ctx, kept) = (queue.clone(), results.clone(), ctx.clone(), kept.clone());
        std::thread::spawn(move || work(worker, &queue, &results, &ctx, kept.as_deref(), most));
    }
}
/// A page has a program beside it that decodes. This passes it the jobs, a few at a time.
#[cfg(target_arch = "wasm32")]
fn start_workers(queue: &Queue, results: &mpsc::Sender<Made>, ctx: &egui::Context, _: Option<Arc<Kept>>, _: u64) {
    use bridgecraft_core::background::{self, Next};
    let (queue, results, ctx) = (queue.clone(), results.clone(), ctx.clone());
    background::keep(move || {
        if !crate::web::decoder::is_free() { return Next::Rest }
        let Some(Job { key, from, request, .. }) = queue.0.lock().unwrap().new.pop_back() else { return Next::Rest };
        let (results, ctx, want) = (results.clone(), ctx.clone(), key.1);
        let answer = move |img: Option<ColorImage>| { let _ = results.send((key, request, img.map(|i| cut(i, want)))); ctx.request_repaint() };
        match want { Want::Icon => answer(None), Want::Picture(side) => crate::web::decoder::decode(&from, side, answer) }
        Next::Again
    });
}

/// What each decoder thread does until the app closes.
fn work(worker: Worker, queue: &(Mutex<Jobs>, Condvar), results: &mpsc::Sender<Made>, ctx: &egui::Context, kept: Option<&Kept>, most: u64) {
    /// What is made faster than this isn't worth keeping.
    const SLOW: Duration = Duration::from_millis(40);
    let session = Session::start();
    loop {
        let (job, task) = next(worker, queue, most);
        let saved = kept;
        let kept = kept.zip(match job.key.1 { Want::Picture(side) if KEPT_SIZES.contains(&side) => Some(side), _ => None });
        // Its place among the far ones, or among the bar's, until this turn is over.
        let _far = (job.bar == Some(BarJob::Far)).then(|| FarPlace(queue));
        let of_the_bar = matches!(job.bar, Some(BarJob::Any | BarJob::System));
        if task == Task::Size {
            // Reading a size counts as one of the bar's too: a slow disk could keep every worker at it.
            let _place = Held { queue, bytes: 0, bar: of_the_bar };
            // Only pictures have a size to read. A strange file can make this panic as well.
            let Want::Picture(side) = job.key.1 else { continue };
            let (before, needs) = std::panic::catch_unwind(|| match kept.and_then(|(k, side)| k.get(&job.from, side)) {
                Some(img) => (Some(img), 0),
                None => (None, needs(&job.from, side)),
            }).unwrap_or((None, 0));
            let mut q = queue.0.lock().unwrap();
            if let Some(img) = before {
                // Saved from before, so there is nothing to wait for.
                let Jobs { new, bar, ahead, .. } = &mut *q;
                let Some((line, at)) = [new, bar, ahead].into_iter().find_map(|line| line.iter().position(|j| j.request == job.request).map(|at| (line, at))) else { continue };
                line.remove(at);
                drop(q);
                // Without it, the bar may be next.
                queue.1.notify_all();
                if results.send((job.key, job.request, Some(cut(colors(&img), Want::Picture(side))))).is_err() { return }
                ctx.request_repaint();
            } else {
                q.looked(job.request, needs);
                queue.1.notify_all();
                drop(q);
                // A small picture saved from before needn't wait for the large one, which never waits for this.
                let Some((k, small)) = saved.zip(job.also) else { continue };
                let Some(img) = std::panic::catch_unwind(|| k.get(&job.from, small)).unwrap_or(None) else { continue };
                if results.send(((job.from.clone(), Want::Picture(small)), job.request, Some(cut(colors(&img), Want::Picture(small))))).is_err() { return }
                ctx.request_repaint();
                let mut q = queue.0.lock().unwrap();
                let Jobs { new, ahead, .. } = &mut *q;
                if let Some(waits) = new.iter_mut().chain(ahead).find(|j| j.request == job.request) { waits.also = None }
            }
            continue;
        }
        let held = Held { queue, bytes: match (&task, job.needs) { (Task::Make, Needs::Known(n)) => n, _ => 0 }, bar: of_the_bar };
        let since = saved.map_or(0, Kept::changes);
        // What the photo was before it was opened, so that nothing old is saved for a changed one.
        let before = saved.and_then(|_| entry::stamp(&job.from));
        // And how a RAW photo was to be turned. That reads the file, and a strange one can panic.
        let turns = saved.map_or(0, |_| std::panic::catch_unwind(|| turn::beside(&job.from)).unwrap_or(0));
        let start = Instant::now();
        // A strange file can make a decoder panic. That costs only its own picture.
        let done = std::panic::catch_unwind(|| match job.key.1 {
            Want::Icon => Ours::Done(session.icon(&job.from, ICON)),
            Want::Picture(side) if task == Task::AskSystem => Ours::Done(pictures::decode_by_system(&session, &job.from, side)),
            // The contact sheet's own: what the PDF gets.
            Want::Picture(SIDE) => sheet::shown(&job.from),
            Want::Picture(side) => pictures::decode_ourselves(&job.from, side),
        }).unwrap_or(Ours::Done(None));
        let slow = start.elapsed() > SLOW;
        let Ours::Done(img) = done else {
            drop(held);
            let mut q = queue.0.lock().unwrap();
            // One of the bar's stays in the bar's line: the system's comes before the photo in sight. A large
            // one that nothing waits for goes to the end of the system's line that is taken last.
            if job.bar.is_none() { q.system.push_back(job) }
            else if job.key.1 == Want::Picture(PREVIEW) { q.system.push_front(job) }
            else { q.bar.push_front(Job { bar: Some(BarJob::System), ..job }) }
            drop(q);
            queue.1.notify_all();
            continue;
        };
        // A shrunk picture is small now. One at its own size stays large until it is cut.
        let held = if job.key.1 == Want::Picture(OWN_SIZE) { Some(held) } else { drop(held); None };
        // A photo at its own size would need twice the memory with a second copy, so it is let go
        // before it is cut, unless something is still to be made or saved from it.
        let keep = kept.filter(|_| slow);
        let mut rest = None;
        let large = img.map(|i| {
            let c = colors(&i);
            if keep.is_some() || job.also.is_some() { rest = Some(i) } else { drop(i) }
            cut(c, job.key.1)
        });
        drop(held);
        if results.send((job.key, job.request, large)).is_err() { return }
        ctx.request_repaint();
        if let Some(side) = job.also {
            // From this decoding, never a saved one. If the large one failed, so does this.
            let small = rest.as_ref().map(|i| smaller(i, side));
            let made = small.as_ref().map(|i| cut(colors(i), Want::Picture(side)));
            if results.send(((job.from.clone(), Want::Picture(side)), job.request, made)).is_err() { return }
            ctx.request_repaint();
            // Always saved, however quick it was: the grid shows it too.
            if let (Some(k), Some(img)) = (saved, &small) { save_if_same(k, &job.from, side, img, before, turns, since) }
        }
        if let (Some((k, side)), Some(img)) = (keep, &rest) { save_if_same(k, &job.from, side, img, before, turns, since) }
    }
}

/// The small picture of a photo, from its large one.
fn smaller(large: &image::RgbaImage, side: u32) -> image::RgbaImage { image::DynamicImage::ImageRgba8(large.clone()).thumbnail(side, side).into_rgba8() }

/// Saves a picture for the next time, unless one is saved already or the photo is no longer the one
/// it was made from: `before` is its stamp then, and `turns` how it was to be turned.
fn save_if_same(k: &Kept, from: &Path, side: u32, img: &image::RgbaImage, before: Option<Stamp>, turns: u8, since: u64) {
    // A strange file can make the reading panic, which must not end the worker.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some(stamp) = before.filter(|_| entry::stamp(from) == before) else { return };
        // Not just a file that is there: a damaged one has to be replaced.
        if turn::beside(from) == turns && k.get(from, side).is_none() { k.put_with(from, stamp, turns, side, img, since) }
    }));
}

fn colors(i: &image::RgbaImage) -> ColorImage { ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i.as_raw()) }

/// Waits for a job that can be done now, and says what to do with it.
#[cfg_attr(target_arch = "wasm32", allow(clippy::disallowed_methods))] // nobody calls it there
fn next(worker: Worker, queue: &(Mutex<Jobs>, Condvar), most: u64) -> (Job, Task) {
    let mut q = queue.0.lock().unwrap();
    let mut rung = false;
    loop {
        if let Some(picked) = q.pick(worker, most) { return picked }
        q.resting += 1;
        // The bar may have waited to see this one at rest, while only another can take the job. Only once
        // after a task, or two would wake each other for ever.
        if !rung && !(q.bar.is_empty() && q.ahead.is_empty()) { queue.1.notify_all() }
        rung = true;
        q = queue.1.wait(q).unwrap();
        q.resting -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    include!("../../core/tests/common/jpg_inside.rs");

    #[test]
    fn the_sheet_gets_its_own_picture() {
        const OWN: [u8; 3] = [30, 160, 60];
        const INSIDE: [u8; 3] = [200, 40, 40];
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        std::fs::write(&p, with_inside(&plain(1200, 800, OWN), &[(0x01_0002, &plain(900, 600, INSIDE))]).0).unwrap();
        let ctx = egui::Context::default();
        let mut t = Thumbs::new(&ctx, None);
        let mut pixels = HashMap::new();
        let mut colour = |t: &mut Thumbs, side| {
            let mut id = None;
            wait_for("the picture", || {
                t.update(&ctx);
                if let Pic::Ready(texture) = t.get(&p, side) { id = Some(texture.id()) }
                id.is_some()
            });
            let mut changes = ctx.tex_manager().write().take_delta();
            for (id, deltas) in &changes.set {
                for delta in deltas {
                    let egui::ImageData::Color(img) = &delta.image;
                    if let Some(middle) = img.pixels().get(img.pixels().len() / 2 + img.width() / 2) { pixels.insert(*id, *middle); }
                }
            }
            changes.clear();
            let c = pixels[&id.unwrap()];
            [c.r(), c.g(), c.b()]
        };
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 6);
        let (sheet, grid) = (colour(&mut t, SIDE), colour(&mut t, SHARP));
        assert!(near(sheet, INSIDE), "the sheet's: {sheet:?}");
        assert!(near(grid, OWN), "the grid's: {grid:?}");

        // One that can't be made again isn't shown old: the PDF leaves such a photo out.
        assert!(matches!(t.get(&p, SIDE), Pic::Ready(_)), "it is in sight");
        std::fs::write(&p, "only some words").unwrap();
        t.refresh(&p);
        wait_for("the damage", || {
            t.update(&ctx);
            let all_done = t.queue.0.lock().unwrap().new.is_empty();
            all_done && matches!(t.get(&p, SIDE), Pic::Failed)
        });
    }

    #[test]
    fn pages_gone_by_are_not_made() {
        let mut t = without_workers();
        let ctx = egui::Context::default();
        let page = |from: u32| (from..from + 9).map(|n| PathBuf::from(format!("{n}.jpg"))).collect::<Vec<_>>();
        t.get(Path::new("0.jpg"), SHARP);
        for p in page(0) { t.get(&p, SIDE); }
        let ready = Pic::Ready(ctx.load_texture("t", ColorImage::new([1, 1], vec![egui::Color32::BLACK]), TextureOptions::LINEAR));
        t.slots.insert(("ready.jpg".into(), Want::Picture(SIDE)), Slot { pic: ready, used: 0, request: 0 });
        t.get(Path::new("9.jpg"), SIDE);
        let waiting = |t: &Thumbs| t.queue.0.lock().unwrap().new.iter().map(|j| j.key.clone()).collect::<Vec<_>>();
        let grid = (PathBuf::from("0.jpg"), Want::Picture(SHARP));

        t.keep_sheet(&page(9));
        assert_eq!(waiting(&t), [grid.clone(), ("9.jpg".into(), Want::Picture(SIDE))]);
        assert_eq!(t.slots.len(), 2, "nothing of the first page is remembered, ready or not");
        t.keep_sheet(&[]);
        assert_eq!(waiting(&t), std::slice::from_ref(&grid));
        assert_eq!(t.slots.keys().collect::<Vec<_>>(), [&grid]);
    }

    #[test]
    fn looking_asks_for_nothing() {
        let mut t = without_workers();
        let ctx = egui::Context::default();
        let ready = Pic::Ready(ctx.load_texture("t", ColorImage::new([1, 1], vec![egui::Color32::BLACK]), TextureOptions::LINEAR));
        for (name, side, pic) in [("a", SHARP, &ready), ("b", PREVIEW, &ready), ("c", THUMB, &ready), ("d", SIDE, &ready), ("e", SHARP, &Pic::Loading)] {
            t.slots.insert((name.into(), Want::Picture(side)), Slot { pic: pic.clone(), used: 0, request: 0 });
        }
        t.clock = 5;
        assert_eq!(["a", "b", "c", "d", "e", "f"].map(|n| t.ready(Path::new(n)).is_some()), [true, true, true, false, false, false]);
        assert_eq!((t.requests, t.slots.len(), t.queue.0.lock().unwrap().new.len()), (0, 5, 0));
        assert!(t.slots.values().all(|s| s.used == 0), "marked as used, so the grid's pictures would lose their places");
    }

    #[test]
    fn a_photo_that_cannot_be_decoded_counts_as_shown() {
        let ctx = egui::Context::default();
        let mut t = Thumbs::new(&ctx, None);
        let ready = Pic::Ready(ctx.load_texture("t", ColorImage::new([1, 1], vec![egui::Color32::BLACK]), TextureOptions::LINEAR));
        let path = Path::new("a.jpg");
        let mut state = |large: Option<&Pic>, small: Option<&Pic>, other: Option<&Pic>| {
            t.slots.clear();
            for (side, pic) in [(PREVIEW, large), (SHARP, small), (THUMB, other)] {
                if let Some(pic) = pic { t.slots.insert((path.into(), Want::Picture(side)), Slot { pic: pic.clone(), used: 0, request: 0 }); }
            }
            t.state_of(path, SHARP)
        };
        let (failed, loading) = (Pic::Failed, Pic::Loading);
        assert_eq!(state(Some(&failed), Some(&failed), None), (false, true), "an icon is drawn");
        assert_eq!(state(Some(&loading), None, Some(&ready)), (false, false), "a size the app isn't using");
        assert_eq!(state(Some(&loading), Some(&ready), None), (false, true));
        assert_eq!(state(Some(&failed), Some(&loading), None), (false, false));
        assert_eq!(state(Some(&ready), None, None), (true, true));
        assert_eq!(state(None, None, None), (false, false));
    }
    #[test]
    fn one_worker_never_waits_for_the_system() {
        let job = |n: &str| Job { key: (n.into(), Want::Picture(THUMB)), from: n.into(), request: 0, needs: Needs::Known(0), also: None, bar: None };
        let queue = (Mutex::new(Jobs { new: ["a", "b", "c"].map(job).into(), system: ["x", "y"].map(job).into(), in_use: 0, ..Default::default() }), Condvar::new());
        let take = |w| { let (job, task) = next(w, &queue, MOST_DECODING); (job.from.to_str().unwrap().to_owned(), task == Task::AskSystem) };
        assert_eq!([take(Worker::Quick), take(Worker::Quick)], [("c".into(), false), ("b".into(), false)], "though others wait for the system");
        assert_eq!([(); 3].map(|_| take(Worker::AsksSystem)), [("y".into(), true), ("x".into(), true), ("a".into(), false)], "helps when it has nothing else");
    }

    const MB: u64 = 1_000_000;
    /// One of the owner's photos, 7008x4672, as it is counted.
    const LARGE: u64 = 130_965_504;

    /// A job whose size is known. Its number is its request.
    fn job(n: u64, needs: u64) -> Job { Job { key: (n.to_string().into(), Want::Picture(PREVIEW)), from: n.to_string().into(), request: n, needs: Needs::Known(needs), also: None, bar: None } }
    fn in_line(jobs: impl IntoIterator<Item = Job>, in_use: u64) -> Jobs { Jobs { new: jobs.into_iter().collect(), in_use, ..Default::default() } }
    /// The request numbers of what is picked next.
    fn picked(q: &mut Jobs, worker: Worker, most: u64) -> Option<u64> { q.pick(worker, most).map(|(j, _)| j.request) }

    fn without_workers() -> Thumbs {
        Thumbs { queue: Default::default(), kept: None, results: mpsc::channel().1, slots: HashMap::new(), clock: 0, requests: 0, small: None, memory: ahead::USUAL, ahead: Default::default(), seen: HashMap::new() }
    }

    /// As many files that claim to be 8000x5000 pixels, too small to be believed, so that they fail at once.
    fn claiming(dir: &Path, files: usize) -> Vec<PathBuf> {
        let first = dir.join("0.jpg");
        image::RgbImage::from_pixel(64, 64, image::Rgb([255; 3])).save(&first).unwrap();
        let mut b = std::fs::read(&first).unwrap();
        let at = b.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
        b[at + 5..at + 9].copy_from_slice(&[0x13, 0x88, 0x1F, 0x40]);
        assert!(b.len() < 20_000);
        (0..files).map(|i| { let p = dir.join(format!("{i}.jpg")); std::fs::write(&p, &b).unwrap(); p }).collect()
    }

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ok() {
            assert!(start.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn failed(t: &mut Thumbs, ctx: &egui::Context, path: &Path) -> bool {
        t.update(ctx);
        matches!(t.get(path, PREVIEW), Pic::Failed)
    }

    #[test]
    fn only_one_of_all_workers_asks_the_system() {
        for all in [14, 2] {
            let asks = crew(all).filter(|w| *w == Worker::AsksSystem).count();
            assert_eq!((crew(all).count() - asks, asks), (all - 1, 1), "of {all}");
        }
    }

    #[test]
    fn all_workers_can_make_large_photos_within_the_limit() {
        assert_eq!(needs_for(Some(7008 * 4672), Kind::Image, PREVIEW), LARGE);
        assert_eq!(needs_for(Some(7008 * 4672), Kind::Image, OWN_SIZE), 2 * LARGE);
        assert_eq!(needs_for(Some(2000 * 2000), Kind::Image, PREVIEW), 0, "small ones aren't counted");
        assert_eq!(needs_for(Some(160 * 120), Kind::Raw, PREVIEW), 160 * MB, "its header may name the small picture");
        assert_eq!(needs_for(None, Kind::Image, PREVIEW), 160 * MB);
        assert_eq!(needs_for(Some(100 * MB), Kind::of(Path::new("a.pdf")), PREVIEW), 0);

        let mut q = in_line((0..14).map(|n| job(n, LARGE)), 0);
        assert_eq!((0..14).filter_map(|_| picked(&mut q, Worker::Quick, MOST_DECODING)).count(), 14);

        let most = 8 * LARGE;
        let mut q = in_line((0..9).map(|n| job(n, LARGE)), 0);
        assert_eq!((0..8).filter_map(|_| picked(&mut q, Worker::Quick, most)).count(), 8);
        assert_eq!(picked(&mut q, Worker::Quick, most), None, "no room for a ninth");
        q.in_use -= LARGE;
        assert_eq!(picked(&mut q, Worker::Quick, most), Some(0));
    }

    #[test]
    fn small_ones_and_the_system_do_not_wait_for_memory() {
        let most = 1 << 30;
        let mut q = in_line([job(1, 0), job(2, LARGE)], most);
        q.system.push_back(job(3, LARGE));
        assert_eq!(picked(&mut q, Worker::Quick, most), Some(1));
        assert_eq!(picked(&mut q, Worker::AsksSystem, most), Some(3));
    }

    #[test]
    fn the_newest_that_waits_is_next() {
        let most = 1 << 30;
        let mut q = in_line([job(1, LARGE), job(2, 2 * LARGE)], most - 200 * MB);
        assert_eq!(picked(&mut q, Worker::Quick, most), None, "the older one fits, but would delay the newer one");
        q.in_use = most - 400 * MB;
        assert_eq!([picked(&mut q, Worker::Quick, most), picked(&mut q, Worker::Quick, most)], [Some(2), Some(1)]);
    }

    #[test]
    fn one_above_the_limit_is_made_alone() {
        let most = 1 << 30;
        let mut q = in_line([job(1, most + 1)], 1);
        assert_eq!(picked(&mut q, Worker::Quick, most), None);
        q.in_use = 0;
        assert_eq!(picked(&mut q, Worker::Quick, most), Some(1));
        q.new.extend([job(2, LARGE), job(3, 0)]);
        assert_eq!([picked(&mut q, Worker::Quick, most), picked(&mut q, Worker::Quick, most)], [Some(3), None], "while it runs");
        let mut q = in_line([job(2, LARGE), job(3, most + 1)], LARGE);
        assert_eq!(picked(&mut q, Worker::Quick, most), None, "an older one doesn't overtake it");
    }

    #[test]
    fn a_claimed_giant_size_does_not_overflow_the_sum() {
        let most = 1 << 30;
        let mut q = in_line([job(1, needs_for(Some(u64::MAX), Kind::Image, OWN_SIZE))], LARGE);
        assert_eq!(picked(&mut q, Worker::Quick, most), None, "it is made alone");
        q.in_use = 0;
        assert_eq!(picked(&mut q, Worker::Quick, most), Some(1));
    }

    /// What waits, the next to be made first.
    fn line(t: &Thumbs) -> Vec<(String, u32)> {
        let side = |k: &Key| match k.1 { Want::Picture(side) => side, Want::Icon => 0 };
        t.queue.0.lock().unwrap().new.iter().rev().map(|j| (j.key.0.to_str().unwrap().to_owned(), side(&j.key))).collect()
    }

    #[test]
    fn the_photo_in_sight_is_made_first_and_then_the_nearest() {
        let mut t = without_workers();
        let name = |i: usize| format!("{i}");
        let near = |at: usize| [1, -1, 2, -2, 3, -3, 4, 5, 6, 7, 8].map(|by| PathBuf::from(name(at.wrapping_add_signed(by))));
        let large = |i: usize| (name(i), PREVIEW);
        let draw = |t: &mut Thumbs, at: usize| for side in [PREVIEW, SHARP] { t.get(Path::new(&name(at)), side); };
        for n in ["t1", "t2"] { t.get(Path::new(n), THUMB); }
        draw(&mut t, 10);
        t.prepare(Some(Path::new(&name(10))), &near(10));
        let mut all = vec![large(10), (name(10), SHARP)];
        all.extend([11, 9, 12, 8, 13, 7, 14, 15, 16, 17, 18].map(large));
        all.extend([("t2".to_owned(), THUMB), ("t1".to_owned(), THUMB)]);
        assert_eq!(line(&t), all);

        // The workers have taken the photo in sight and the three after it.
        t.queue.0.lock().unwrap().new.retain(|j| !["10", "11", "12", "13"].contains(&j.key.0.to_str().unwrap()));
        draw(&mut t, 11);
        t.prepare(Some(Path::new(&name(11))), &near(11));
        // The new small one, then what still waits, nearest to the new place first.
        let now = line(&t);
        assert_eq!(now[..4], [(name(11), SHARP), large(9), large(14), large(8)]);
        let mut keys = now.clone();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), now.len(), "no key twice: {now:?}");

        // Back again: the one before is first of those that wait.
        draw(&mut t, 10);
        t.prepare(Some(Path::new(&name(10))), &near(10));
        assert_eq!(line(&t)[..3], [large(9), large(8), large(7)]);

        t.prepare(Some(Path::new("new")), &near(10));
        assert!(line(&t).iter().all(|(n, _)| n != "new") && !t.slots.keys().any(|k| k.0 == Path::new("new")), "the photo in sight is never asked for here");
    }

    #[test]
    fn what_waits_for_the_system_is_put_in_the_same_order() {
        let mut t = without_workers();
        let near = ["11", "9", "12", "8"].map(PathBuf::from);
        t.get(Path::new("10"), PREVIEW);
        t.prepare(Some(Path::new("10")), &near);
        // Our own decoders hand them over as they take them, so the farthest comes to that line's end.
        {
            let mut q = t.queue.0.lock().unwrap();
            let Jobs { new, system, .. } = &mut *q;
            system.extend(new.drain(..).rev());
        }
        t.prepare(Some(Path::new("10")), &near);
        let mut q = t.queue.0.lock().unwrap();
        assert!(q.new.is_empty(), "none changes lines");
        let order: Vec<_> = std::iter::from_fn(|| q.pick(Worker::AsksSystem, MOST_DECODING)).map(|(j, _)| j.key.0).collect();
        assert_eq!(order, ["10", "11", "9", "12", "8"].map(PathBuf::from), "in sight, then the nearest");
    }

    #[test]
    fn a_panic_gives_the_memory_back() {
        let queue = (Mutex::new(in_line([], LARGE)), Condvar::new());
        let panics = || assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = Held { queue: &queue, bytes: LARGE, bar: false };
            panic!("a decoder");
        })).is_err());
        let in_use = || queue.0.lock().unwrap_or_else(PoisonError::into_inner).in_use;
        panics();
        assert_eq!(in_use(), 0);
        queue.0.lock().unwrap().in_use = LARGE;
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| { let _q = queue.0.lock().unwrap(); panic!("poisons the lock") })).is_err());
        panics();
        assert_eq!(in_use(), 0, "with the lock poisoned");
    }

    #[test]
    fn clearing_does_not_forget_what_is_being_made() {
        let mut t = without_workers();
        t.queue.0.lock().unwrap().new.extend([job(1, LARGE)]);
        assert_eq!(picked(&mut t.queue.0.lock().unwrap(), Worker::Quick, MOST_DECODING), Some(1));
        let queue = t.queue.clone();
        let held = Held { queue: &queue, bytes: LARGE, bar: false };
        t.clear();
        assert_eq!(queue.0.lock().unwrap().in_use, LARGE);
        drop(held);
        assert_eq!(queue.0.lock().unwrap().in_use, 0);
    }

    #[test]
    fn files_that_fail_give_the_memory_back() {
        let dir = tempfile::tempdir().unwrap();
        let files = claiming(dir.path(), 30);
        let ctx = egui::Context::default();
        let mut t = Thumbs::new(&ctx, None);
        // Each one is asked for in every turn, also while an earlier one is still loading.
        wait_for("all of them fail", || files.iter().filter(|p| failed(&mut t, &ctx, p)).count() == files.len());
        assert_eq!(t.queue.0.lock().unwrap().in_use, 0);
    }

    #[test]
    fn what_waits_starts_when_memory_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = claiming(dir.path(), 1).remove(0);
        let ctx = egui::Context::default();
        let mut t = Thumbs::new(&ctx, None);
        let queue = t.queue.clone();
        queue.0.lock().unwrap().in_use = MOST_DECODING;
        let held = Held { queue: &queue, bytes: MOST_DECODING, bar: false };
        t.get(&file, PREVIEW);
        wait_for("its size is read", || queue.0.lock().unwrap().new.iter().any(|j| matches!(j.needs, Needs::Known(_))));
        t.update(&ctx);
        assert!(matches!(t.get(&file, PREVIEW), Pic::Loading));
        drop(held);
        wait_for("it is made", || failed(&mut t, &ctx, &file));
    }

    #[test]
    fn a_saved_thumbnail_does_not_wait_for_memory() {
        let dir = tempfile::tempdir().unwrap();
        let [saved, other] = ["a.jpg", "b.jpg"].map(|n| dir.path().join(n));
        for p in [&saved, &other] { image::RgbImage::from_pixel(2500, 2000, image::Rgb([9; 3])).save(p).unwrap() }
        let kept = Kept::new(dir.path().join("kept"), bridgecraft_core::kept::MOST);
        kept.put(&saved, THUMB, &image::RgbaImage::from_pixel(360, 288, image::Rgba([9, 9, 9, 255])));
        let ctx = egui::Context::default();
        let mut t = Thumbs::new(&ctx, Some(kept));
        t.queue.0.lock().unwrap().in_use = MOST_DECODING;
        t.get(&other, THUMB);
        t.get(&saved, THUMB);
        wait_for("the saved one", || { t.update(&ctx); matches!(t.get(&saved, THUMB), Pic::Ready(_)) });
        assert!(matches!(t.get(&other, THUMB), Pic::Loading));
    }

    /// Slow colour changes and hard edges 310 px apart, so that they fall between pixels. With `lines`, one quarter has soft fine ones 3 px apart.
    fn like_a_photo(w: u32, h: u32, lines: bool) -> image::RgbImage {
        image::RgbImage::from_fn(w, h, |x, y| {
            if lines && x < w / 2 && y < h / 2 { return image::Rgb([if x % 3 == 0 { 100 } else { 155 }; 3]) }
            let edge = if (x / 310 + y / 310) % 2 == 0 { 40 } else { 200 };
            image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, edge])
        })
    }

    #[test]
    fn a_small_picture_from_the_large_one_looks_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let decoded = |p: &Path, side| match pictures::decode_ourselves(p, side) { Ours::Done(Some(i)) => i, _ => panic!("{p:?} at {side}") };
        for (w, h, lines) in [(3000, 400, true), (400, 3000, true), (1000, 140, false), (300, 40, false)] {
            let p = dir.path().join(format!("{w}x{h}.png"));
            like_a_photo(w, h, lines).save(&p).unwrap();
            let large = decoded(&p, PREVIEW);
            for side in [SHARP, THUMB] {
                let (of_photo, of_large) = (decoded(&p, side), smaller(&large, side));
                let off = |a: u32, b: u32| a.abs_diff(b);
                assert!(off(of_photo.width(), of_large.width()) <= 1 && off(of_photo.height(), of_large.height()) <= 1,
                    "{w}x{h} at {side}: {:?} from the photo, {:?} from the large one", of_photo.dimensions(), of_large.dimensions());
                let (wide, high) = (of_photo.width().min(of_large.width()), of_photo.height().min(of_large.height()));
                let (mut sum, mut far) = (0u64, 0u64);
                for (x, y) in (0..high).flat_map(|y| (0..wide).map(move |x| (x, y))) {
                    let (a, b) = (of_photo.get_pixel(x, y).0, of_large.get_pixel(x, y).0);
                    let each = [0, 1, 2].map(|c| a[c].abs_diff(b[c]));
                    sum += each.iter().map(|&d| u64::from(d)).sum::<u64>();
                    far += u64::from(each.iter().any(|&d| d > 24));
                }
                let pixels = u64::from(wide) * u64::from(high);
                let (mean, share) = (sum as f64 / (pixels * 3) as f64, far as f64 / pixels as f64);
                println!("figures {w}x{h} at {side}: mean {mean:.2}, off by more than 24: {:.3}%", share * 100.0);
                assert!(mean <= 3.0 && share <= 0.01, "{w}x{h} at {side}: mean {mean:.2}, share {share:.4}");
            }
        }
    }

    fn also(t: &Thumbs) -> Vec<Option<u32>> { t.queue.0.lock().unwrap().new.iter().rev().map(|j| j.also).collect() }
    fn request_of(t: &Thumbs, path: &str, side: u32) -> Option<u64> { t.slots.get(&(path.into(), Want::Picture(side))).map(|s| s.request) }
    fn a_ready(ctx: &egui::Context) -> Pic { Pic::Ready(ctx.load_texture("t", ColorImage::new([1, 1], vec![egui::Color32::BLACK]), TextureOptions::LINEAR)) }
    fn forget(t: &mut Thumbs) { t.slots.clear(); t.queue.0.lock().unwrap().new.clear() }

    #[test]
    fn a_large_picture_brings_its_small_one() {
        let ctx = egui::Context::default();
        let mut t = without_workers();
        t.small = Some(SHARP);
        t.get(Path::new("a.jpg"), PREVIEW);
        t.get(Path::new("a.jpg"), SHARP);
        assert_eq!(line(&t), [("a.jpg".into(), PREVIEW)], "one job for both");
        assert_eq!(also(&t), [Some(SHARP)]);
        assert_eq!(request_of(&t, "a.jpg", SHARP), request_of(&t, "a.jpg", PREVIEW));
        assert!(request_of(&t, "a.jpg", SHARP).is_some());

        forget(&mut t);
        t.slots.insert(("b.jpg".into(), Want::Picture(SHARP)), Slot { pic: a_ready(&ctx), used: 0, request: 0 });
        t.get(Path::new("b.jpg"), PREVIEW);
        assert_eq!(also(&t), [None], "the small one is there");

        forget(&mut t);
        t.get(Path::new("c.jpg"), SHARP);
        t.get(Path::new("c.jpg"), PREVIEW);
        assert_eq!((line(&t), also(&t)), (vec![("c.jpg".into(), PREVIEW)], vec![Some(SHARP)]), "the waiting job of the small one goes");
        assert_eq!(request_of(&t, "c.jpg", SHARP), request_of(&t, "c.jpg", PREVIEW));

        forget(&mut t);
        t.get(Path::new("d.jpg"), SHARP);
        t.queue.0.lock().unwrap().new.clear();
        let taken = request_of(&t, "d.jpg", SHARP);
        t.get(Path::new("d.jpg"), PREVIEW);
        assert_eq!((request_of(&t, "d.jpg", SHARP), also(&t)), (taken, vec![None]), "a worker has it");

        forget(&mut t);
        t.get(Path::new("e.pdf"), PREVIEW);
        assert_eq!((also(&t), request_of(&t, "e.pdf", SHARP)), (vec![None], None), "its small picture isn't a shrunk large one");

        forget(&mut t);
        let near: Vec<PathBuf> = (0..11).map(|i| format!("{i}.jpg").into()).collect();
        t.prepare(None, &near);
        assert_eq!(also(&t), [Some(SHARP); 11]);

        for (small, name) in [(None, "f.jpg"), (Some(SHARP), "g.arw")] {
            forget(&mut t);
            t.small = small;
            t.get(Path::new(name), PREVIEW);
            t.get(Path::new(name), SHARP);
            assert_eq!((line(&t).len(), also(&t)), (2, vec![None, None]), "{name}");
        }
    }

    fn width(t: &mut Thumbs, ctx: &egui::Context, path: &Path, side: u32) -> Option<usize> {
        t.update(ctx);
        match t.get(path, side) { Pic::Ready(p) => Some(p.resolution()[0]), _ => None }
    }

    #[test]
    fn one_decoding_gives_both_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let (file, bad) = (dir.path().join("a.png"), dir.path().join("bad.jpg"));
        image::RgbImage::from_pixel(2500, 2000, image::Rgb([9, 90, 200])).save(&file).unwrap();
        std::fs::write(&bad, b"not a picture").unwrap();
        let kept = || Some(Kept::new(dir.path().join("kept"), bridgecraft_core::kept::MOST));
        let ctx = egui::Context::default();
        let mut t = Thumbs::new(&ctx, kept());
        t.small = Some(SHARP);
        t.get(&file, PREVIEW);
        t.get(&file, SHARP);
        wait_for("both", || width(&mut t, &ctx, &file, PREVIEW) == Some(1800) && width(&mut t, &ctx, &file, SHARP) == Some(720));
        assert_eq!(t.decoded(), [(file.clone(), PREVIEW)]);
        wait_for("saved, however quick it was", || t.kept.as_ref().unwrap().get(&file, SHARP).is_some());

        let mut again = Thumbs::new(&ctx, kept());
        wait_for("the saved one", || width(&mut again, &ctx, &file, SHARP) == Some(720));
        assert_eq!(again.decoded(), []);

        t.get(&bad, PREVIEW);
        t.get(&bad, SHARP);
        wait_for("both fail", || {
            t.update(&ctx);
            [PREVIEW, SHARP].into_iter().all(|side| matches!(t.get(&bad, side), Pic::Failed))
        });
        assert_eq!(t.decoded().len(), 2);
    }

    #[test]
    fn a_saved_small_picture_does_not_wait_for_the_large_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.png");
        image::RgbImage::from_pixel(2500, 2000, image::Rgb([9; 3])).save(&file).unwrap();
        let kept = Kept::new(dir.path().join("kept"), bridgecraft_core::kept::MOST);
        kept.put(&file, SHARP, &image::RgbaImage::from_pixel(720, 576, image::Rgba([9, 9, 9, 255])));
        let ctx = egui::Context::default();
        let mut t = Thumbs::new(&ctx, Some(kept));
        t.small = Some(SHARP);
        t.queue.0.lock().unwrap().in_use = MOST_DECODING;
        t.get(&file, PREVIEW);
        // Only looked for: asking would give it a job of its own.
        wait_for("the saved one", || {
            t.update(&ctx);
            matches!(t.slots.get(&(file.clone(), Want::Picture(SHARP))), Some(Slot { pic: Pic::Ready(_), .. }))
        });
        assert!(matches!(t.get(&file, PREVIEW), Pic::Loading));
    }

    #[test]
    fn after_a_change_one_decoding_gives_both() {
        let ctx = egui::Context::default();
        let mut t = without_workers();
        t.small = Some(SHARP);
        for side in [PREVIEW, SHARP] { t.slots.insert(("a.jpg".into(), Want::Picture(side)), Slot { pic: a_ready(&ctx), used: 0, request: 0 }); }
        t.refresh(Path::new("a.jpg"));
        assert_eq!((line(&t), also(&t)), (vec![("a.jpg".into(), PREVIEW)], vec![Some(SHARP)]));
        assert_eq!(request_of(&t, "a.jpg", SHARP), request_of(&t, "a.jpg", PREVIEW));
        assert!([PREVIEW, SHARP].into_iter().all(|side| matches!(t.get(Path::new("a.jpg"), side), Pic::Ready(_))), "the old ones stay on screen");
    }

    #[test]
    fn what_was_decoded_before_a_change_is_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.jpg");
        image::RgbImage::from_pixel(64, 64, image::Rgb([9; 3])).save(&file).unwrap();
        let kept = Kept::new(dir.path().join("kept"), bridgecraft_core::kept::MOST);
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([9, 9, 9, 255]));
        let before = entry::stamp(&file);
        std::fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(b"more").unwrap();
        save_if_same(&kept, &file, SHARP, &img, before, 0, kept.changes());
        assert!(kept.get(&file, SHARP).is_none(), "the file is another one now");
        save_if_same(&kept, &file, SHARP, &img, entry::stamp(&file), 0, kept.changes());
        assert!(kept.get(&file, SHARP).is_some());
    }

    #[test]
    fn a_saved_thumbnail_is_not_written_again() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.jpg");
        image::RgbImage::from_pixel(64, 64, image::Rgb([9; 3])).save(&file).unwrap();
        let kept = Kept::new(dir.path().join("kept"), bridgecraft_core::kept::MOST);
        let save = |shade| save_if_same(&kept, &file, SHARP, &image::RgbaImage::from_pixel(64, 64, image::Rgba([shade, shade, shade, 255])), entry::stamp(&file), 0, kept.changes());
        let shade = || kept.get(&file, SHARP).map(|i| i.get_pixel(5, 5).0[0] > 100);
        save(9);
        save(200);
        assert_eq!(shade(), Some(false), "the first one is still there");
        for saved in std::fs::read_dir(dir.path().join("kept")).unwrap() { std::fs::write(saved.unwrap().path(), "damaged").unwrap() }
        assert_eq!(shade(), None);
        save(200);
        assert_eq!(shade(), Some(true), "a damaged one is replaced");
    }

    #[test]
    fn a_raw_photo_rotated_meanwhile_is_not_saved() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.nef");
        // A TIFF header that only says which way up the camera was.
        std::fs::write(&file, b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x01\0\0\0\0\0\0").unwrap();
        let kept = Kept::new(dir.path().join("kept"), bridgecraft_core::kept::MOST);
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([9, 9, 9, 255]));
        let (before, turns) = (entry::stamp(&file), turn::beside(&file));
        turn::turn(&file, true).unwrap();
        save_if_same(&kept, &file, SHARP, &img, before, turns, kept.changes());
        assert!(kept.get(&file, SHARP).is_none(), "it was made before the rotation");
        save_if_same(&kept, &file, SHARP, &img, before, turn::beside(&file), kept.changes());
        assert!(kept.get(&file, SHARP).is_some());
    }

    fn bar_job(n: u64, needs: u64) -> Job { Job { bar: Some(BarJob::Any), ..job(n, needs) } }
    /// What the bar waits for, the next to be made first.
    fn bar_line(t: &Thumbs) -> Vec<String> { t.queue.0.lock().unwrap().bar.iter().map(|j| j.key.0.to_str().unwrap().to_owned()).collect() }
    fn paths(names: &[&str]) -> Vec<PathBuf> { names.iter().map(PathBuf::from).collect() }

    #[test]
    fn the_bar_comes_last_and_few_at_a_time() {
        let most = MOST_DECODING;
        let waiting = |bar: &[Job]| Jobs { bar: bar.iter().cloned().collect(), most_for_bar: 2, leave: 1, resting: 1, ..Default::default() };
        let small = [bar_job(1, 0), bar_job(2, 0), bar_job(3, 0)];

        let mut q = waiting(&small);
        q.new.push_back(job(9, LARGE));
        q.in_use = most;
        assert_eq!(picked(&mut q, Worker::Quick, most), None, "one waits for memory");
        q.new[0].needs = Needs::BeingRead;
        assert_eq!(picked(&mut q, Worker::Quick, most), None, "one whose size is being read");

        let queue = (Mutex::new(waiting(&small)), Condvar::new());
        let next = |q: &(Mutex<Jobs>, Condvar)| picked(&mut q.0.lock().unwrap(), Worker::Quick, most);
        assert_eq!([next(&queue), next(&queue), next(&queue)], [Some(1), Some(2), None], "two at a time, though there is memory");
        queue.0.lock().unwrap().new.push_back(job(9, 1 << 30));
        assert_eq!(next(&queue), Some(9), "a large one still finds room beside them");
        drop(Held { queue: &queue, bytes: 0, bar: true });
        queue.0.lock().unwrap().new.push_back(job(8, 0));
        assert_eq!([next(&queue), next(&queue)], [Some(8), Some(3)], "one put in line meanwhile comes first");

        let mut q = waiting(&[Job { needs: Needs::Unknown, ..bar_job(1, 0) }, Job { needs: Needs::Unknown, ..bar_job(2, 0) }, bar_job(3, 0)]);
        assert_eq!(q.pick(Worker::Quick, most).map(|(j, t)| (j.request, t)), Some((1, Task::Size)));
        assert_eq!(q.pick(Worker::Quick, most).map(|(j, t)| (j.request, t)), Some((2, Task::Size)));
        assert_eq!(picked(&mut q, Worker::Quick, most), None, "reading a size is work for the bar too");

        let mut q = waiting(&small);
        q.resting = 0;
        assert_eq!(picked(&mut q, Worker::Quick, most), None, "one has to stay free");
        q.leave = 0;
        assert_eq!(picked(&mut q, Worker::Quick, most), Some(1));

        let mut q = waiting(&[bar_job(1, LARGE), bar_job(2, 50 * MB)]);
        q.in_use = most / 2 - 100 * MB;
        assert_eq!([picked(&mut q, Worker::Quick, most), picked(&mut q, Worker::Quick, most)], [Some(2), None], "no more than half of the memory");

        let mut q = waiting(&[Job { bar: Some(BarJob::System), ..job(1, 0) }]);
        q.system.push_back(job(7, 0));
        q.new.push_back(job(8, 0));
        assert_eq!([picked(&mut q, Worker::Quick, most), picked(&mut q, Worker::Quick, most)], [Some(8), None], "not for the others");
        q.new.push_back(job(9, 0));
        assert_eq!([(); 3].map(|_| picked(&mut q, Worker::AsksSystem, most)), [Some(7), Some(9), Some(1)]);
        let mut q = waiting(&small);
        assert_eq!(picked(&mut q, Worker::AsksSystem, most), None, "the others can make these");

        assert_eq!([14, 7, 2, 1].map(share_for_bar), [(2, 1), (1, 1), (1, 1), (1, 0)]);
    }

    #[test]
    fn what_left_the_bar_is_dropped() {
        let mut t = without_workers();
        t.small = Some(SHARP);
        let has = |t: &Thumbs, name: &str| request_of(t, name, SHARP).is_some();
        t.fill_bar(&paths(&["a.jpg", "b.jpg", "c.jpg"]));
        t.fill_bar(&paths(&["c.jpg", "d.jpg"]));
        assert_eq!(bar_line(&t), ["c.jpg", "d.jpg"]);
        assert!(!has(&t, "a.jpg") && !has(&t, "b.jpg") && has(&t, "c.jpg"));

        t.get(Path::new("e.jpg"), PREVIEW);
        t.slots.insert(("f.jpg".into(), Want::Picture(PREVIEW)), Slot { pic: Pic::Failed, used: 0, request: 0 });
        t.fill_bar(&paths(&["e.jpg", "f.jpg"]));
        assert!(bar_line(&t).is_empty(), "one is on its way, one failed");

        t.fill_bar(&paths(&["a.jpg"]));
        t.fill_bar(&[]);
        assert!(bar_line(&t).is_empty() && !has(&t, "a.jpg"));

        t.fill_bar(&paths(&["a.jpg"]));
        t.queue.0.lock().unwrap().bar[0].bar = Some(BarJob::System);
        t.fill_bar(&[]);
        assert!(bar_line(&t).is_empty() && !has(&t, "a.jpg"), "also one for the system");

        t.fill_bar(&paths(&["a.jpg"]));
        let asked = request_of(&t, "a.jpg", SHARP).unwrap();
        t.queue.0.lock().unwrap().bar[0].needs = Needs::BeingRead;
        t.fill_bar(&[]);
        t.queue.0.lock().unwrap().looked(asked, 0);
        assert!(bar_line(&t).is_empty() && !has(&t, "a.jpg"));

        let take = |t: &Thumbs| t.queue.0.lock().unwrap().bar.pop_front().unwrap();
        let hand_back = |t: &Thumbs, job| t.queue.0.lock().unwrap().bar.push_front(job);
        t.fill_bar(&paths(&["a.jpg"]));
        let taken = take(&t);
        t.fill_bar(&[]);
        assert!(has(&t, "a.jpg"), "a worker has it");

        // It was changed meanwhile, so the job that comes back is an old one.
        t.fill_bar(&paths(&["a.jpg"]));
        t.refresh(Path::new("a.jpg"));
        hand_back(&t, taken);
        t.fill_bar(&paths(&["a.jpg"]));
        assert!(bar_line(&t).is_empty());
        assert_eq!(line(&t).iter().filter(|(n, s)| n == "a.jpg" && *s == SHARP).count(), 1);
        assert_eq!(t.queue.0.lock().unwrap().new.iter().find(|j| j.key.0 == Path::new("a.jpg")).map(|j| j.request), request_of(&t, "a.jpg", SHARP));

        let one_current = |t: &Thumbs| {
            let q = t.queue.0.lock().unwrap();
            assert_eq!(q.bar.iter().map(|j| Some(j.request)).collect::<Vec<_>>(), [request_of(t, "g.jpg", SHARP)]);
        };
        t.fill_bar(&paths(&["g.jpg"]));
        t.refresh(Path::new("g.jpg"));
        assert!(!has(&t, "g.jpg") && bar_line(&t).is_empty());
        t.fill_bar(&paths(&["g.jpg"]));
        one_current(&t);
        let taken = take(&t);
        t.clear();
        hand_back(&t, taken);
        t.fill_bar(&paths(&["g.jpg"]));
        one_current(&t);
    }

    #[test]
    fn a_bar_photo_that_comes_near_is_decoded_once() {
        let mut t = without_workers();
        t.small = Some(SHARP);
        t.fill_bar(&paths(&["a.jpg"]));
        t.prepare(None, &paths(&["a.jpg"]));
        assert_eq!((bar_line(&t), line(&t), also(&t)), (vec![], vec![("a.jpg".into(), PREVIEW)], vec![Some(SHARP)]));
        assert_eq!(request_of(&t, "a.jpg", SHARP), request_of(&t, "a.jpg", PREVIEW));

        forget(&mut t);
        t.fill_bar(&paths(&["b.arw"]));
        t.prepare(None, &paths(&["b.arw"]));
        assert_eq!((bar_line(&t), line(&t)), (vec![], vec![("b.arw".into(), PREVIEW)]), "a RAW photo's two are not one decoding");
        assert_eq!(request_of(&t, "b.arw", SHARP), None);
        t.get(Path::new("b.arw"), SHARP);
        assert_eq!(line(&t), [("b.arw".into(), SHARP), ("b.arw".into(), PREVIEW)], "not last in the bar's line");
    }

    #[test]
    fn the_whole_bar_is_made() {
        let dir = tempfile::tempdir().unwrap();
        let files: Vec<PathBuf> = (0..30).map(|i| dir.path().join(format!("{i}.png"))).collect();
        let kept = Kept::new(dir.path().join("kept"), bridgecraft_core::kept::MOST);
        for (i, p) in files.iter().enumerate() {
            image::RgbImage::from_pixel(360, 4, image::Rgb([9; 3])).save(p).unwrap();
            if i % 3 == 0 { kept.put(p, SHARP, &image::RgbaImage::from_pixel(720, 8, image::Rgba([9, 9, 9, 255]))) }
        }
        let ctx = egui::Context::default();
        let mut t = Thumbs::new(&ctx, Some(kept));
        t.small = Some(SHARP);
        t.queue.0.lock().unwrap().most_for_bar = 1;
        wait_for("all of them", || {
            t.update(&ctx);
            t.fill_bar(&files);
            files.iter().all(|p| t.there(p).is_some())
        });
        let mut made: Vec<PathBuf> = t.decoded().into_iter().map(|d| d.0).collect();
        made.sort();
        let mut unsaved: Vec<PathBuf> = files.iter().enumerate().filter(|(i, _)| i % 3 != 0).map(|f| f.1.clone()).collect();
        unsaved.sort();
        assert_eq!(made, unsaved);
    }

    /// Without workers, and with a way to send what they would.
    fn with_results() -> (Thumbs, mpsc::Sender<Made>) {
        let (tx, results) = mpsc::channel();
        (Thumbs { results, small: Some(SHARP), ..without_workers() }, tx)
    }
    fn square(side: usize) -> ColorImage { ColorImage::new([side, side], vec![egui::Color32::BLACK; side * side]) }
    fn kept_picture() -> Arc<ColorImage> { Arc::new(square(10)) }
    /// What one of `kept_picture` takes.
    const ONE: u64 = 400;
    fn loading_slot(t: &mut Thumbs, path: &str, side: u32, request: u64) { t.slots.insert((path.into(), Want::Picture(side)), Slot { pic: Pic::Loading, used: t.clock, request }); }
    fn send(tx: &mpsc::Sender<Made>, path: &str, side: u32, request: u64, made: bool) { tx.send(((path.into(), Want::Picture(side)), request, made.then(|| vec![([0, 0], square(10))]))).unwrap() }
    fn ready(t: &Thumbs, path: &str, side: u32) -> bool { matches!(t.slots.get(&(path.into(), Want::Picture(side))).map(|s| &s.pic), Some(Pic::Ready(_))) }

    #[test]
    fn a_kept_photo_is_shown_without_decoding() {
        let (mut t, _tx) = with_results();
        t.update(&egui::Context::default());
        let path = Path::new("a");
        t.ahead.put_large(path.into(), kept_picture());
        t.ahead.put_small(path.into(), SHARP, kept_picture());
        assert!(matches!(t.get(path, PREVIEW), Pic::Ready(_)), "in the same frame");
        assert!(matches!(t.get(path, SHARP), Pic::Ready(_)), "the small one too");
        assert!(line(&t).is_empty(), "{:?}", line(&t));
        assert!(matches!(t.get(path, THUMB), Pic::Loading), "only the size that is asked for is kept");
    }

    #[test]
    fn what_nobody_looks_at_is_no_texture() {
        let (mut t, tx) = with_results();
        let ctx = egui::Context::default();
        t.keep_at_most(100 * ONE);
        for (name, request) in [("far", 1), ("bad", 2), ("wanted", 3)] {
            for side in [PREVIEW, SHARP] { loading_slot(&mut t, name, side, request) }
            t.ahead.only.insert(request);
        }
        t.requests = 3;
        assert!(matches!(t.get(Path::new("wanted"), PREVIEW), Pic::Loading));
        for (name, request, made) in [("far", 1, true), ("bad", 2, false), ("wanted", 3, true)] {
            for side in [PREVIEW, SHARP] { send(&tx, name, side, request, made) }
        }
        t.update(&ctx);
        assert!(!ready(&t, "far", PREVIEW) && !ready(&t, "far", SHARP) && !t.asked_of(Path::new("far")), "kept only");
        assert!(t.ahead.large(Path::new("far")).is_some() && t.ahead.small(Path::new("far"), SHARP).is_some());
        assert!(matches!(t.get(Path::new("bad"), PREVIEW), Pic::Failed), "so that it isn't asked for again");
        assert!(line(&t).is_empty(), "{:?}", line(&t));
        assert!(ready(&t, "wanted", PREVIEW), "asked for before it arrived");
        assert!(t.ahead.large(Path::new("wanted")).is_some());
    }

    #[test]
    fn after_a_jump_one_a_frame() {
        let (mut t, _tx) = with_results();
        let ctx = egui::Context::default();
        let near: Vec<PathBuf> = (0..11).map(|i| format!("{i}").into()).collect();
        t.update(&ctx);
        for p in &near { t.ahead.put_large(p.clone(), kept_picture()) }
        let there = |t: &Thumbs| near.iter().map(|p| ready(t, p.to_str().unwrap(), PREVIEW)).collect::<Vec<_>>();
        let first = |n: usize| (0..11).map(|i| i < n).collect::<Vec<_>>();
        t.prepare(Some(Path::new("x")), &near);
        assert!(line(&t).is_empty(), "nothing to decode: {:?}", line(&t));
        assert_eq!(there(&t), first(0), "the frame that shows the new photo uploads only that one");
        for n in 1..=11 {
            t.update(&ctx);
            t.prepare(Some(Path::new("x")), &near);
            assert_eq!(there(&t), first(n), "frame {n}, the nearest first");
        }
        assert!(line(&t).is_empty());
    }

    #[test]
    fn a_kept_photo_without_a_small_one_gets_it() {
        let (mut t, _tx) = with_results();
        t.update(&egui::Context::default());
        t.keep_at_most(100 * ONE);
        t.ahead.put_large("a".into(), kept_picture());
        t.ahead.put_large("b".into(), kept_picture());
        t.ahead.put_small("b".into(), SHARP, kept_picture());
        t.fill_bar(&paths(&["a", "b"]));
        assert_eq!(bar_line(&t), ["a"], "only the one that has no small picture");
        assert!(t.there(Path::new("a")).is_none() && t.there(Path::new("b")).is_some());

        // After a jump a wide bar shows many at once, which come out a few a frame.
        let many: Vec<PathBuf> = (0..6).map(|i| format!("m{i}").into()).collect();
        for p in &many { t.ahead.put_small(p.clone(), SHARP, kept_picture()) }
        let shown = |t: &mut Thumbs| many.iter().filter(|p| t.there(p).is_some()).count();
        t.update(&egui::Context::default());
        assert_eq!(shown(&mut t), 4);
        t.update(&egui::Context::default());
        assert_eq!(shown(&mut t), 6);
    }

    #[test]
    fn the_furthest_go_first() {
        let (mut t, _tx) = with_results();
        let ctx = egui::Context::default();
        let names = ["0", "1", "2", "3", "4", "5"];
        for (rank, n) in names.iter().enumerate() { t.ahead.rank.insert(n.into(), rank); }
        (t.ahead.in_sight, t.ahead.near) = (Some("0".into()), paths(&["1"]));
        for n in names.iter().chain(&["far from all"]) { t.ahead.put_large(n.into(), kept_picture()) }
        let left = |t: &Thumbs| names.iter().chain(&["far from all"]).copied().filter(|n| t.ahead.large(Path::new(n)).is_some()).collect::<Vec<_>>();
        t.keep_at_most(100 * ONE);
        t.update(&ctx);
        assert_eq!(left(&t).len(), 7);
        t.keep_at_most(6 * ONE);
        t.update(&ctx);
        assert_eq!(left(&t), names, "first what has no place");
        t.keep_at_most(3 * ONE);
        t.update(&ctx);
        assert_eq!(left(&t), ["0", "1", "2"]);
        t.keep_at_most(0);
        t.update(&ctx);
        assert_eq!(left(&t), ["0", "1"], "in sight and near stay");
    }

    #[test]
    fn a_changed_photo_is_forgotten() {
        let (mut t, tx) = with_results();
        let ctx = egui::Context::default();
        t.requests = 1;
        t.keep_at_most(100 * ONE);
        loading_slot(&mut t, "a", PREVIEW, 1);
        for n in ["a", "b"] { t.ahead.put_large(n.into(), kept_picture()) }
        let before = t.ahead.arrived;
        t.refresh(Path::new("a"));
        assert!(t.ahead.large(Path::new("a")).is_none() && t.ahead.large(Path::new("b")).is_some());
        assert!(t.ahead.arrived > before, "so that it is asked for again");
        send(&tx, "a", PREVIEW, 1, true);
        t.update(&ctx);
        assert!(t.ahead.large(Path::new("a")).is_none(), "an old answer doesn't come back in");
        let before = t.ahead.arrived;
        t.clear();
        assert!(t.ahead.large(Path::new("b")).is_none() && t.ahead.arrived > before);
    }

    /// An entry as a list of a folder gives it. Copies with another name and size stand for other
    /// files: the size stands for the stamp.
    fn an_entry() -> Entry {
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("a.jpg");
        std::fs::write(&file, "a photo").unwrap();
        entry::load(&file).unwrap()
    }
    fn files_of(e: &Entry, files: &[(&str, u64)]) -> Vec<Entry> { files.iter().map(|&(name, size)| Entry { path: name.into(), size, ..e.clone() }).collect() }
    fn a_texture(t: &mut Thumbs, ctx: &egui::Context, path: &str, side: u32) { t.slots.insert((path.into(), Want::Picture(side)), Slot { pic: a_ready(ctx), used: t.clock, request: 0 }); }
    fn has_picture(t: &Thumbs, path: &str) -> bool { t.ahead.large(Path::new(path)).is_some() || t.slots.keys().any(|k| k.0 == Path::new(path)) }

    #[test]
    fn a_picture_stays_while_its_file_is_as_it_was() {
        let (mut t, _tx) = with_results();
        let ctx = egui::Context::default();
        t.keep_at_most(100 * ONE);
        let e = an_entry();
        let at = |name: &str, size| files_of(&e, &[(name, size)]).remove(0);
        let names = ["same", "changed", "missing", "refreshed", "starred", "both", "unlisted", "refreshed_missing", "early"];
        t.note_files(&files_of(&e, &["same", "changed", "missing", "refreshed", "starred", "both", "refreshed_missing"].map(|n| (n, 10))));
        for name in names {
            if name.starts_with("refreshed") { a_texture(&mut t, &ctx, name, PREVIEW); continue }
            t.ahead.put_large(name.into(), kept_picture());
            t.ahead.put_small(name.into(), SHARP, kept_picture());
        }
        for name in ["same", "changed"] { a_texture(&mut t, &ctx, name, PREVIEW) }
        for name in ["refreshed", "refreshed_missing"] { t.refresh(Path::new(name)) }
        t.tagged(Path::new("starred"), at("starred", 10).stamp(), at("starred", 20).stamp());
        t.tagged(Path::new("both"), at("both", 15).stamp(), at("both", 20).stamp());
        t.note_files(&files_of(&e, &[("early", 10)]));
        let now = files_of(&e, &[("same", 10), ("changed", 20), ("refreshed", 10), ("starred", 20), ("both", 20), ("unlisted", 10), ("early", 10)]);
        // Listed once more before it is looked at, as while folders are still read.
        t.note_files(&now);
        t.retain_known(&now);
        let left: Vec<&str> = names.into_iter().filter(|n| has_picture(&t, n)).collect();
        assert_eq!(left, ["same", "starred"]);
        assert_eq!(t.ahead.bytes(), 4 * ONE);
    }

    #[test]
    fn what_waits_for_other_files_goes_on() {
        let (mut t, _tx) = with_results();
        let ctx = egui::Context::default();
        let e = an_entry();
        t.note_files(&files_of(&e, &[("a.jpg", 10), ("b.jpg", 10)]));
        let mut request = 0;
        for line in 0..4 {
            for name in ["a.jpg", "b.jpg", "a.jpg"] {
                request += 1;
                let key = (PathBuf::from(name), Want::Picture(request as u32));
                t.slots.insert(key.clone(), Slot { pic: Pic::Loading, used: 0, request });
                let job = Job::new(key, name.into(), request);
                let mut q = t.queue.0.lock().unwrap();
                let Jobs { new, system, bar, ahead, .. } = &mut *q;
                [new, system, bar, ahead][line].push_back(job);
            }
        }
        t.slots.insert(("a.jpg".into(), Want::Picture(PREVIEW)), Slot { pic: Pic::Failed, used: 0, request: 0 });
        let lines = |t: &Thumbs| {
            let q = t.queue.0.lock().unwrap();
            [&q.new, &q.system, &q.bar, &q.ahead].map(|line| line.iter().map(|j| (j.key.0.to_str().unwrap().to_owned(), j.request)).collect::<Vec<_>>())
        };
        t.retain_known(&files_of(&e, &[("a.jpg", 10)]));
        let of_a = |first: u64| vec![("a.jpg".to_owned(), first), ("a.jpg".to_owned(), first + 2)];
        assert_eq!(lines(&t), [of_a(1), of_a(4), of_a(7), of_a(10)]);
        assert!(!has_picture(&t, "b.jpg"));
        assert!(t.slots.values().all(|s| !matches!(s.pic, Pic::Failed)), "a failed one gets another chance");

        // An icon that waits goes with its job. One that is there stays.
        t.slots.insert(("*.txt".into(), Want::Icon), Slot { pic: Pic::Loading, used: 0, request: 20 });
        t.queue.0.lock().unwrap().new.push_back(Job::new(("*.txt".into(), Want::Icon), "c.txt".into(), 20));
        t.slots.insert(("*.pdf".into(), Want::Icon), Slot { pic: a_ready(&ctx), used: 0, request: 0 });
        t.forget_waiting_icons();
        assert_eq!(lines(&t)[0], of_a(1), "the pictures' jobs stay, the icon's is gone");
        assert!(!has_picture(&t, "*.txt") && has_picture(&t, "*.pdf"));
    }

    fn steps(names: &[(&str, &str)]) -> Vec<Step> { names.iter().map(|&(from, to)| Step { from: from.into(), to: to.into() }).collect() }
    /// A kept picture and a texture of this width, which tells whose it is.
    fn both_of(t: &mut Thumbs, ctx: &egui::Context, path: &str, width: usize) {
        t.ahead.put_large(path.into(), Arc::new(square(width)));
        let texture = Pic::Ready(ctx.load_texture("t", square(width), TextureOptions::LINEAR));
        t.slots.insert((path.into(), Want::Picture(PREVIEW)), Slot { pic: texture, used: t.clock, request: 0 });
    }
    /// The widths of the kept picture and of the texture of this name.
    fn widths(t: &Thumbs, path: &str) -> (Option<usize>, Option<usize>) {
        let texture = t.slots.get(&(path.into(), Want::Picture(PREVIEW))).and_then(|s| match &s.pic { Pic::Ready(t) => Some(t.resolution()[0]), _ => None });
        (t.ahead.large(Path::new(path)).map(|i| i.width()), texture)
    }
    fn all_widths(t: &Thumbs) -> [(Option<usize>, Option<usize>); 6] { ["a", "b", "c", "d", "e", "f"].map(|n| widths(t, n)) }
    fn of(width: usize) -> (Option<usize>, Option<usize>) { (Some(width), Some(width)) }

    #[test]
    fn pictures_go_along_with_a_swap_and_a_row() {
        let e = an_entry();
        let ctx = egui::Context::default();
        let none = (None, None);
        let forth = steps(&[("a", "b"), ("b", "a"), ("c", "d"), ("d", "e")]);
        let back = steps(&[("b", "a"), ("a", "b"), ("d", "c"), ("e", "d")]);
        // With stamps that tell the photos apart, and with stamps that don't.
        for sizes in [[1, 2, 3, 4, 5], [7; 5]] {
            let (mut t, _tx) = with_results();
            t.keep_at_most(1 << 30);
            let [a, b, c, d, f] = sizes;
            t.note_files(&files_of(&e, &[("a", a), ("b", b), ("c", c), ("d", d), ("f", f)]));
            for (rank, (name, width)) in [("a", 10), ("b", 20), ("c", 30), ("d", 40), ("e", 60), ("f", 50)].into_iter().enumerate() {
                both_of(&mut t, &ctx, name, width);
                t.ahead.rank.insert(name.into(), rank);
            }
            let (all, leftover) = (t.ahead.bytes(), t.ahead.size(Path::new("e")).unwrap());

            t.follow(&forth);
            assert_eq!(all_widths(&t), [of(20), of(10), none, of(30), of(40), of(50)]);
            assert_eq!(t.ahead.bytes(), all - leftover);
            let now = files_of(&e, &[("a", b), ("b", a), ("d", c), ("e", d), ("f", f)]);
            t.retain_known(&now);
            assert_eq!(all_widths(&t), [of(20), of(10), none, of(30), of(40), of(50)], "each stamp went along");

            t.follow(&back);
            assert_eq!(all_widths(&t), [of(10), of(20), of(30), of(40), none, of(50)]);
            t.retain_known(&files_of(&e, &[("a", a), ("b", b), ("c", c), ("d", d), ("f", f)]));
            assert_eq!(all_widths(&t), [of(10), of(20), of(30), of(40), none, of(50)]);
        }

        // The ranks went along too, so that little memory drops the furthest.
        let (mut t, _tx) = with_results();
        t.keep_at_most(1 << 30);
        for (rank, (name, width)) in [("a", 10), ("b", 20), ("c", 30), ("d", 40), ("f", 50)].into_iter().enumerate() {
            both_of(&mut t, &ctx, name, width);
            t.ahead.rank.insert(name.into(), rank);
        }
        t.follow(&forth);
        t.keep_at_most(t.ahead.bytes() - 4 * (50 * 50 + 40 * 40));
        t.update(&ctx);
        let kept = ["a", "b", "d", "e", "f"].map(|n| t.ahead.large(Path::new(n)).is_some());
        assert_eq!(kept, [true, true, true, false, false], "f and the one that was d were the furthest");
    }

    #[test]
    fn an_answer_for_an_old_name_is_ignored() {
        let (mut t, tx) = with_results();
        let ctx = egui::Context::default();
        t.keep_at_most(1 << 30);
        t.note_files(&files_of(&an_entry(), &[("a", 10), ("b", 10)]));
        loading_slot(&mut t, "a", PREVIEW, 1);
        send(&tx, "a", PREVIEW, 1, true);
        both_of(&mut t, &ctx, "b", 2);
        t.requests = 2;
        {
            let mut q = t.queue.0.lock().unwrap();
            let Jobs { new, system, bar, ahead, .. } = &mut *q;
            for (request, line) in [new, system, bar, ahead].into_iter().enumerate() {
                for name in ["a", "b", "c"] { line.push_back(Job::new((name.into(), Want::Picture(SHARP)), name.into(), 10 + request as u64)) }
            }
        }
        t.follow(&steps(&[("a", "b"), ("b", "a")]));
        t.update(&ctx);
        assert_eq!(widths(&t, "a"), of(2), "b's picture, not the answer for a");
        assert_eq!(request_of(&t, "b", PREVIEW), None);
        assert!(t.ahead.large(Path::new("b")).is_none());
        assert!(matches!(t.get(Path::new("b"), PREVIEW), Pic::Loading));
        assert_eq!(request_of(&t, "b", PREVIEW), Some(3), "asked for anew");
        let q = t.queue.0.lock().unwrap();
        let waiting = [&q.new, &q.system, &q.bar, &q.ahead].map(|line| line.iter().filter(|j| j.request >= 10).map(|j| (j.key.0.to_str().unwrap().to_owned(), j.request)).collect::<Vec<_>>());
        assert_eq!(waiting, [10, 11, 12, 13].map(|r| vec![("c".to_owned(), r)]));

        // Back under its old name, a picture that went along has no request any more, so that no answer
        // from before finds it.
        let (mut t, tx) = with_results();
        t.note_files(&files_of(&an_entry(), &[("a", 10), ("b", 10)]));
        let texture = Pic::Ready(ctx.load_texture("t", square(2), TextureOptions::LINEAR));
        t.slots.insert(("a".into(), Want::Picture(SHARP)), Slot { pic: texture, used: t.clock, request: 1 });
        t.requests = 1;
        for _ in 0..2 { t.follow(&steps(&[("a", "b"), ("b", "a")])) }
        send(&tx, "a", SHARP, 1, true);
        t.update(&ctx);
        assert!(matches!(t.get(Path::new("a"), SHARP), Pic::Ready(p) if p.resolution()[0] == 2), "the answer for request 1 is from before");
    }

    #[test]
    fn a_changed_photo_does_not_fit_after_its_rename_either() {
        let e = an_entry();
        let ctx = egui::Context::default();
        let renamed = |listed, refreshed: bool| {
            let (mut t, _tx) = with_results();
            t.keep_at_most(1 << 30);
            t.note_files(&files_of(&e, &[("a", 10)]));
            both_of(&mut t, &ctx, "a", 2);
            if refreshed { t.refresh(Path::new("a")) }
            t.follow(&steps(&[("a", "b")]));
            if refreshed { assert!(!has_picture(&t, "b"), "the old one doesn't go along, or it would be shown until the list comes") }
            t.retain_known(&files_of(&e, &[("b", listed)]));
            has_picture(&t, "b")
        };
        assert!(!renamed(20, false), "changed outside");
        assert!(renamed(10, false), "as it was");
        assert!(!renamed(10, true), "noticed, and its new picture not there yet");
    }

    #[test]
    fn many_files_that_are_gone_take_one_pass() {
        let (mut t, _tx) = with_results();
        let ctx = egui::Context::default();
        t.keep_at_most(1 << 30);
        t.note_files(&files_of(&an_entry(), &[("a", 10), ("b", 10), ("c", 10)]));
        for name in ["a", "b", "c"] { both_of(&mut t, &ctx, name, 10) }
        let before = t.ahead.arrived;
        t.gone_all(&HashSet::new());
        assert_eq!(t.ahead.arrived, before, "nothing to do");
        t.gone_all(&["a", "c"].map(Path::new).into_iter().collect());
        assert_eq!(t.ahead.arrived, before + 1, "one pass over all of them");
        assert_eq!(["a", "b", "c"].map(|n| has_picture(&t, n)), [false, true, false]);
        assert_eq!(["a", "b", "c"].map(|n| t.noted(Path::new(n)).is_some()), [false, true, false]);
    }

    fn far_job(n: u64, needs: u64) -> Job { Job { bar: Some(BarJob::Far), ..job(n, needs) } }
    fn far_line(t: &Thumbs) -> Vec<String> { t.queue.0.lock().unwrap().ahead.iter().map(|j| j.key.0.to_str().unwrap().to_owned()).collect() }
    fn requests_of(t: &Thumbs, names: &[PathBuf]) -> Vec<u64> { names.iter().map(|p| t.slots.get(&(p.clone(), Want::Picture(PREVIEW))).map_or(0, |s| s.request)).collect() }
    /// Without workers, with their share for far photos and much room.
    fn with_room() -> (Thumbs, mpsc::Sender<Made>) {
        let (mut t, tx) = with_results();
        t.queue.0.lock().unwrap().most_ahead = 7;
        t.keep_at_most(1 << 40);
        (t, tx)
    }
    fn many(prefix: &str, n: usize) -> Vec<PathBuf> { (0..n).map(|i| format!("{prefix}{i}.jpg").into()).collect() }
    fn ask(t: &mut Thumbs, paths: &[PathBuf]) { t.make_ahead(&[], paths.iter().map(PathBuf::as_path)) }

    #[test]
    fn far_ones_come_last_and_leave_half_free() {
        let most = MOST_DECODING;
        assert_eq!(share_ahead(14), 7);
        let far = |needs| Jobs { ahead: (0..10).map(|n| far_job(n, needs)).collect(), most_ahead: 7, ..Default::default() };
        let all = |q: &mut Jobs| (0..20).filter_map(|_| picked(q, Worker::Quick, most)).count();
        assert_eq!(all(&mut far(0)), 7, "half of 14 workers");
        let mut q = far(0);
        q.new.push_back(job(100, LARGE));
        q.in_use = most;
        assert_eq!(picked(&mut q, Worker::Quick, most), None, "none while one waits in the line that is wanted");
        let mut q = far(LARGE);
        q.in_use = most / 2;
        assert_eq!(picked(&mut q, Worker::Quick, most), None, "none above half of the memory");

        let mut q = far(0);
        q.most_for_bar = 2;
        q.bar.push_back(bar_job(50, 0));
        q.ahead.push_back(Job { bar: Some(BarJob::Any), ..job(60, 0) });
        let first: Vec<_> = (0..3).filter_map(|_| picked(&mut q, Worker::Quick, most)).collect();
        assert_eq!(first, [60, 50, 0], "what the bar shows before the far ones");
        assert_eq!(picked(&mut far(0), Worker::AsksSystem, most), Some(0), "the only worker makes them");
        let mut q = far(0);
        q.leave = 1;
        q.resting = 1;
        assert_eq!(picked(&mut q, Worker::AsksSystem, most), None, "else it leaves them to the others");

        for (memory, at_once) in [(1 << 29, 4), ((1 << 30) / 20, 1)] {
            let mut q = Jobs { far_memory: Some(memory), ..far(LARGE) };
            assert_eq!(all(&mut q), at_once, "{memory} bytes for them");
        }
    }

    #[test]
    fn a_far_photo_that_comes_near_moves_up() {
        let (mut t, _tx) = with_room();
        let far = many("f", 2);
        t.prepare(Some(Path::new("in")), &[]);
        ask(&mut t, &far);
        assert_eq!(far_line(&t), ["f0.jpg", "f1.jpg"]);
        let before = requests_of(&t, &far);
        // A worker has taken the second.
        let taken = t.queue.0.lock().unwrap().ahead.pop_back().unwrap();
        t.prepare(Some(Path::new("in")), &far);
        assert_eq!(line(&t), [("f0.jpg".to_owned(), PREVIEW)], "made next");
        assert_eq!(far_line(&t), Vec::<String>::new());
        assert_eq!(requests_of(&t, &far), before, "one that a worker has stays with it, and the same request");
        assert_eq!(taken.request, before[1]);
        let q = t.queue.0.lock().unwrap();
        assert!(q.new[0].bar.is_none() && q.new[0].also == Some(SHARP) && !t.ahead.only.contains(&before[0]), "wanted now");
    }

    #[test]
    fn what_is_no_longer_near_is_taken_back() {
        let (mut t, _tx) = with_room();
        let old = many("a", 20);
        ask(&mut t, &old);
        assert_eq!(far_line(&t).len(), 14, "twice the share");
        {
            // One of them only the system can decode.
            let mut q = t.queue.0.lock().unwrap();
            let job = q.ahead.pop_front().unwrap();
            q.system.push_front(job);
        }
        let new = many("b", 20);
        ask(&mut t, &new);
        let q = t.queue.0.lock().unwrap();
        assert!(q.system.is_empty() && q.ahead.iter().all(|j| j.from.to_str().unwrap().starts_with('b')), "no job of an old one");
        drop(q);
        assert!(old.iter().all(|p| !t.asked_of(p)), "nor a place");
    }

    #[test]
    fn asking_again_changes_nothing() {
        let (mut t, _tx) = with_room();
        let far = many("f", 30);
        ask(&mut t, &far);
        let (line, requests) = (far_line(&t), requests_of(&t, &far));
        assert_eq!(line.len(), 14);
        for _ in 0..10 { ask(&mut t, &far) }
        assert_eq!((far_line(&t), requests_of(&t, &far)), (line, requests));
    }

    #[test]
    fn a_smaller_share_for_decoding_counts_at_once() {
        let mut q = in_line([job(1, LARGE)], 4 * LARGE);
        q.limit = Some(4 * LARGE);
        assert_eq!(picked(&mut q, Worker::Quick, MOST_DECODING), None, "nothing new starts above the share");
        q.in_use = 0;
        q.limit = Some(1);
        assert_eq!(picked(&mut q, Worker::Quick, MOST_DECODING), Some(1), "one alone still does");
    }

    #[test]
    fn a_panic_gives_a_far_place_back() {
        let queue = (Mutex::new(Jobs { ahead_begun: 1, ..Default::default() }), Condvar::new());
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _place = FarPlace(&queue);
            panic!("a decoder");
        })).is_err());
        assert_eq!(queue.0.lock().unwrap().ahead_begun, 0);
    }

    #[test]
    fn a_damaged_photo_is_asked_for_once() {
        let (mut t, tx) = with_room();
        let ctx = egui::Context::default();
        let far = many("f", 3);
        ask(&mut t, &far);
        let damaged = far[0].clone();
        t.queue.0.lock().unwrap().ahead.retain(|j| j.from != damaged);
        let request = requests_of(&t, &far)[0];
        assert_eq!(request, 1);
        send(&tx, "f0.jpg", PREVIEW, request, false);
        t.update(&ctx);
        for _ in 0..10 { ask(&mut t, &far) }
        assert_eq!(requests_of(&t, &far)[0], 1, "not asked for again");
        assert_eq!(far_line(&t), ["f1.jpg", "f2.jpg"], "the others go on");
    }

    #[test]
    fn a_full_setting_wakes_nobody() {
        let (mut t, _tx) = with_room();
        t.memory = 2;
        t.heed();
        ask(&mut t, &many("f", 100)); // about 50 fit
        assert!(!t.ahead.watch.lock().unwrap().heard(Some(5 << 30)), "more memory would change nothing");
        t.keep_at_most(100 * MB);
        ask(&mut t, &many("f", 100));
        assert!(t.ahead.watch.lock().unwrap().heard(Some(5 << 30)), "here it would");
    }

    #[test]
    fn a_damaged_photo_takes_nobodys_place() {
        let (mut t, _tx) = with_room();
        t.keep_at_most(2 * ahead::LARGEST_PHOTO);
        t.slots.insert(("f0.jpg".into(), Want::Picture(PREVIEW)), Slot { pic: Pic::Failed, used: t.clock, request: 0 });
        ask(&mut t, &many("f", 3));
        assert_eq!(far_line(&t), ["f1.jpg", "f2.jpg"]);
        assert!(!t.ahead.watch.lock().unwrap().heard(Some(5 << 30)), "and nothing is left out");
    }

    #[test]
    fn a_job_handed_back_late_harms_nothing() {
        let (mut t, _tx) = with_room();
        let far = many("f", 1);
        ask(&mut t, &far);
        let old = t.queue.0.lock().unwrap().ahead.pop_front().unwrap(); // a worker has it
        t.refresh(&far[0]);
        ask(&mut t, &far);
        t.queue.0.lock().unwrap().system.push_front(old);
        ask(&mut t, &far);
        let now = requests_of(&t, &far)[0];
        {
            let q = t.queue.0.lock().unwrap();
            assert!(q.ahead.iter().chain(&q.system).any(|j| j.request == now), "the new request still has its job");
        }

        let (mut t, _tx) = with_room();
        ask(&mut t, &far);
        let taken = t.queue.0.lock().unwrap().ahead.pop_front().unwrap();
        t.prepare(Some(Path::new("in")), &far); // it came near
        t.queue.0.lock().unwrap().system.push_front(taken);
        ask(&mut t, &[]);
        assert!(t.asked_of(&far[0]), "its place stays");
        assert!(t.queue.0.lock().unwrap().system.iter().any(|j| j.bar.is_none()), "as one that is wanted");
    }

    #[test]
    fn what_is_taken_back_spares_a_job_that_is_wanted_by_now() {
        for all in [false, true] {
            let (mut t, _tx) = with_room();
            let far = many("f", 1);
            ask(&mut t, &far);
            let taken = t.queue.0.lock().unwrap().ahead.pop_front().unwrap();
            t.prepare(Some(Path::new("in")), &far); // it came near
            t.queue.0.lock().unwrap().system.push_front(taken);
            if all { t.take_back() } else { t.take_back_far() }
            assert!(t.asked_of(&far[0]), "its place stays, taking back all: {all}");
            assert!(t.queue.0.lock().unwrap().system.iter().any(|j| j.bar.is_none()), "as one that is wanted");
        }
    }

    #[test]
    fn nothing_far_is_asked_for_in_the_last_of_the_memory() {
        let (mut t, _tx) = with_room();
        t.ahead.put_large("old".into(), Arc::new(square(2200))); // more than one photo at its largest
        t.say_free(1 << 30);
        t.heed();
        ask(&mut t, &many("f", 2));
        assert!(far_line(&t).is_empty(), "{:?}", far_line(&t));
    }

    #[test]
    fn a_raw_photo_that_is_made_ahead_still_gets_its_small_picture() {
        let (mut t, _tx) = with_room();
        let raw = paths(&["r.arw"]);
        ask(&mut t, &raw);
        t.fill_bar(&raw);
        assert_eq!(bar_line(&t), ["r.arw"]);
    }
}
