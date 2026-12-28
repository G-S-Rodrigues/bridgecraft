//! Pictures are decoded on background threads; the window only uploads them.
#[cfg(not(target_arch = "wasm32"))]
use bridgecraft_core::background;
use bridgecraft_core::entry::{ext_of, Entry, Kind};
use bridgecraft_core::icons::Session;
use bridgecraft_core::clock::Instant;
use bridgecraft_core::kept::Kept;
use bridgecraft_core::pictures::{self, can_show, Ours};
use eframe::egui::{self, ColorImage, Rect, TextureFilter, TextureHandle, TextureOptions};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

pub const THUMB: u32 = 360;
/// For large thumbnails and high-density screens.
pub const SHARP: u32 = 720;
/// Those that are saved for the next time.
pub const KEPT_SIZES: [u32; 2] = [THUMB, SHARP];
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
struct Job { key: Key, from: PathBuf, request: u64, needs: Needs }
impl Job {
    fn new(key: Key, from: PathBuf, request: u64) -> Job {
        // An icon has no size to read.
        let needs = if key.1 == Want::Icon { Needs::Known(0) } else { Needs::Unknown };
        Job { key, from, request, needs }
    }
}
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
}
/// What a worker does with a job.
#[derive(Debug, PartialEq)]
enum Task { /** It stays in line meanwhile. */ Size, Make, AskSystem }

impl Jobs {
    /// Newest first. A photo that has to wait for memory holds up older ones that need some, or it could
    /// wait for ever. It never holds up those that need none, nor the system's.
    fn pick(&mut self, worker: Worker, most: u64) -> Option<(Job, Task)> {
        if worker == Worker::AsksSystem { if let Some(job) = self.system.pop_back() { return Some((job, Task::AskSystem)) } }
        let mut one_waits = false;
        for i in (0..self.new.len()).rev() {
            match self.new[i].needs {
                Needs::Unknown => { self.new[i].needs = Needs::BeingRead; return Some((self.new[i].clone(), Task::Size)) }
                Needs::Known(n) if n == 0 || !one_waits && (self.in_use == 0 || self.in_use + n <= most) => {
                    self.in_use += n;
                    return self.new.remove(i).map(|job| (job, Task::Make));
                }
                Needs::Known(_) => one_waits = true,
                Needs::BeingRead => {}
            }
        }
        None
    }

    /// Writes down what a job's header said, unless the job is gone by now.
    fn looked(&mut self, request: u64, needs: u64) {
        if let Some(job) = self.new.iter_mut().find(|j| j.request == request) { job.needs = Needs::Known(needs) }
    }
}

/// The memory that a job holds while it is decoded. Dropping it gives it back, also after a panic.
struct Held<'a> { queue: &'a (Mutex<Jobs>, Condvar), bytes: u64 }
impl Drop for Held<'_> {
    fn drop(&mut self) {
        if self.bytes == 0 { return }
        self.queue.0.lock().unwrap_or_else(PoisonError::into_inner).in_use -= self.bytes;
        self.queue.1.notify_all();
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
fn needs(path: &Path, side: u32) -> u64 { pictures::pixels(path).map_or(0, |n| needs_for(n, Kind::of(path), side)) }
type Queue = Arc<(Mutex<Jobs>, Condvar)>;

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
}

/// Programs, shortcuts and folders each have their own icon. So may files with
/// no ending. Everything else shares one with its type.
fn has_own_icon(path: &Path, kind: Kind) -> bool {
    kind == Kind::Folder || matches!(ext_of(path).as_str(), "" | "app" | "cur" | "exe" | "ico" | "lnk" | "msi" | "scr" | "url")
}

impl Thumbs {
    /// Thumbnails that took a while are `kept` for the next time, if there is a place for them.
    pub fn new(ctx: &egui::Context, kept: Option<Kept>) -> Self {
        let kept = kept.map(Arc::new);
        let queue: Queue = Default::default();
        let (tx, results) = mpsc::channel();
        start_workers(&queue, &tx, ctx, kept.clone(), MOST_DECODING);
        Thumbs { queue, kept, results, slots: HashMap::new(), clock: 0, requests: 0 }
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
        for (from, side, ask) in near.chain(shown) {
            let key = (from.to_path_buf(), Want::Picture(side));
            match self.slots.get_mut(&key) {
                Some(slot) => {
                    slot.used = clock;
                    if matches!(slot.pic, Pic::Loading) { waiting.push((key, from, None)) }
                }
                None if ask => {
                    self.requests += 1;
                    self.slots.insert(key.clone(), Slot { pic: Pic::Loading, used: clock, request: self.requests });
                    waiting.push((key, from, Some(self.requests)));
                }
                None => {}
            }
        }
        if waiting.is_empty() { return }
        let mut queue = self.queue.0.lock().unwrap();
        let Jobs { new: line, system, .. } = &mut *queue;
        for (key, from, new) in waiting {
            match new {
                Some(request) => line.push_back(Job::new(key, from.to_path_buf(), request)),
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

    /// A picture that was made before. Asks for nothing.
    pub fn had(&mut self, path: &Path) -> Option<&TextureHandle> {
        let clock = self.clock;
        let sizes = [PREVIEW, SHARP, THUMB].map(|s| (path.to_path_buf(), Want::Picture(s)));
        let key = sizes.into_iter().find(|k| self.slots.get(k).is_some_and(|s| matches!(s.pic, Pic::Ready(_))))?;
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
        let name = if has_own_icon(path, kind) { path.to_path_buf() } else { format!("*.{}", ext_of(path)).into() };
        if let Pic::Ready(t) = self.request((name, Want::Icon), path) { Some(t.id()) } else { None }
    }
    /// None for a file that is online only, since asking for it could download the file,
    /// and for a drive, which might not answer.
    pub fn icon_of(&mut self, e: &Entry) -> Option<egui::TextureId> { if e.online_only || e.drive.is_some() { None } else { self.icon(&e.path, e.kind) } }

    fn request(&mut self, key: Key, from: &Path) -> &Pic {
        let clock = self.clock;
        let (queue, requests) = (&self.queue, &mut self.requests);
        let slot = self.slots.entry(key.clone()).or_insert_with(|| {
            *requests += 1;
            queue.0.lock().unwrap().new.push_back(Job::new(key, from.to_path_buf(), *requests));
            queue.1.notify_all();
            Slot { pic: Pic::Loading, used: clock, request: *requests }
        });
        slot.used = clock;
        &slot.pic
    }

    /// The file has changed. What is on screen stays until its new picture is
    /// ready; the rest is made again when it is next shown.
    pub fn refresh(&mut self, path: &Path) {
        let clock = self.clock;
        self.slots.retain(|k, s| k.0 != path || s.used + 1 >= clock);
        let mut queue = self.queue.0.lock().unwrap();
        let Jobs { new, system, .. } = &mut *queue;
        for jobs in [&mut *new, system] { jobs.retain(|job| job.key.0 != path) }
        for (key, slot) in self.slots.iter_mut().filter(|(k, _)| k.0 == path) {
            self.requests += 1;
            slot.request = self.requests;
            new.push_back(Job::new(key.clone(), path.to_path_buf(), slot.request));
        }
        self.queue.1.notify_all();
    }

    /// Call once a frame.
    pub fn update(&mut self, ctx: &egui::Context) {
        self.clock += 1;
        while let Ok((key, request, img)) = self.results.try_recv() {
            let Some(slot) = self.slots.get_mut(&key).filter(|s| s.request == request) else { continue };
            // A picture that can't be made again is better old than missing.
            if img.is_none() && matches!(slot.pic, Pic::Ready(_) | Pic::Pieces(..)) { continue }
            // Icons are often drawn far smaller than they are; mipmaps keep them smooth.
            let how = if key.1 == Want::Icon { TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear)) } else { TextureOptions::LINEAR };
            slot.pic = match img {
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
                Some(mut all) => all.pop().map_or(Pic::Failed, |(_, i)| Pic::Ready(ctx.load_texture("picture", i, how))),
            };
        }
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
        drop(queue);
        self.slots.retain(|k, s| k.1 == Want::Icon && !matches!(s.pic, Pic::Loading));
    }
    /// To make everything again, also what took too long before.
    pub fn clear_all(&mut self) { self.clear(); self.slots.clear(); pictures::try_all_again() }
}

/// The workers for so many threads. One of them asks the system.
#[cfg(not(target_arch = "wasm32"))]
fn crew(all: usize) -> impl Iterator<Item = Worker> { std::iter::repeat_n(Worker::Quick, all.saturating_sub(1)).chain([Worker::AsksSystem]) }

#[cfg(not(target_arch = "wasm32"))]
fn start_workers(queue: &Queue, results: &mpsc::Sender<Made>, ctx: &egui::Context, kept: Option<Arc<Kept>>, most: u64) {
    for worker in crew(background::many()) {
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
        let kept = kept.zip(match job.key.1 { Want::Picture(side) if KEPT_SIZES.contains(&side) => Some(side), _ => None });
        if task == Task::Size {
            // Only pictures have a size to read. A strange file can make this panic as well.
            let Want::Picture(side) = job.key.1 else { continue };
            let (before, needs) = std::panic::catch_unwind(|| match kept.and_then(|(k, side)| k.get(&job.from, side)) {
                Some(img) => (Some(img), 0),
                None => (None, needs(&job.from, side)),
            }).unwrap_or((None, 0));
            let mut q = queue.0.lock().unwrap();
            if let Some(img) = before {
                // Saved from before, so there is nothing to wait for.
                let Some(at) = q.new.iter().position(|j| j.request == job.request) else { continue };
                q.new.remove(at);
                drop(q);
                if results.send((job.key, job.request, Some(cut(colors(img), Want::Picture(side))))).is_err() { return }
                ctx.request_repaint();
            } else {
                q.looked(job.request, needs);
                queue.1.notify_all();
            }
            continue;
        }
        let held = Held { queue, bytes: match (&task, job.needs) { (Task::Make, Needs::Known(n)) => n, _ => 0 } };
        let start = Instant::now();
        // A strange file can make a decoder panic. That costs only its own picture.
        let done = std::panic::catch_unwind(|| match job.key.1 {
            Want::Icon => Ours::Done(session.icon(&job.from, ICON)),
            Want::Picture(side) if task == Task::AskSystem => Ours::Done(pictures::decode_by_system(&session, &job.from, side)),
            Want::Picture(side) => pictures::decode_ourselves(&job.from, side),
        }).unwrap_or(Ours::Done(None));
        let slow = start.elapsed() > SLOW;
        let Ours::Done(img) = done else {
            drop(held);
            queue.0.lock().unwrap().system.push_back(job);
            queue.1.notify_all();
            continue;
        };
        // A shrunk picture is small now. One at its own size stays large until it is cut.
        let held = if job.key.1 == Want::Picture(OWN_SIZE) { Some(held) } else { drop(held); None };
        // A photo at its own size would need twice the memory with a second copy.
        let keep = kept.filter(|_| slow).and_then(|k| Some((k, img.clone()?)));
        let from = job.from;
        let img = img.map(|i| cut(colors(i), job.key.1));
        drop(held);
        if results.send((job.key, job.request, img)).is_err() { return }
        ctx.request_repaint();
        if let Some(((k, side), img)) = keep { k.put(&from, side, &img) }
    }
}

/// The small picture of a photo, from its large one.
fn smaller(large: &image::RgbaImage, side: u32) -> image::RgbaImage { image::DynamicImage::ImageRgba8(large.clone()).thumbnail(side, side).into_rgba8() }

fn colors(i: image::RgbaImage) -> ColorImage { ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i.as_raw()) }

/// Waits for a job that can be done now, and says what to do with it.
#[cfg_attr(target_arch = "wasm32", allow(clippy::disallowed_methods))] // nobody calls it there
fn next(worker: Worker, queue: &(Mutex<Jobs>, Condvar), most: u64) -> (Job, Task) {
    let mut q = queue.0.lock().unwrap();
    loop {
        if let Some(picked) = q.pick(worker, most) { return picked }
        q = queue.1.wait(q).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let job = |n: &str| Job { key: (n.into(), Want::Picture(THUMB)), from: n.into(), request: 0, needs: Needs::Known(0) };
        let queue = (Mutex::new(Jobs { new: ["a", "b", "c"].map(job).into(), system: ["x", "y"].map(job).into(), in_use: 0 }), Condvar::new());
        let take = |w| { let (job, task) = next(w, &queue, MOST_DECODING); (job.from.to_str().unwrap().to_owned(), task == Task::AskSystem) };
        assert_eq!([take(Worker::Quick), take(Worker::Quick)], [("c".into(), false), ("b".into(), false)], "though others wait for the system");
        assert_eq!([(); 3].map(|_| take(Worker::AsksSystem)), [("y".into(), true), ("x".into(), true), ("a".into(), false)], "helps when it has nothing else");
    }

    const MB: u64 = 1_000_000;
    /// One of the owner's photos, 7008x4672, as it is counted.
    const LARGE: u64 = 130_965_504;

    /// A job whose size is known. Its number is its request.
    fn job(n: u64, needs: u64) -> Job { Job { key: (n.to_string().into(), Want::Picture(PREVIEW)), from: n.to_string().into(), request: n, needs: Needs::Known(needs) } }
    fn in_line(jobs: impl IntoIterator<Item = Job>, in_use: u64) -> Jobs { Jobs { new: jobs.into_iter().collect(), in_use, ..Default::default() } }
    /// The request numbers of what is picked next.
    fn picked(q: &mut Jobs, worker: Worker, most: u64) -> Option<u64> { q.pick(worker, most).map(|(j, _)| j.request) }

    fn without_workers() -> Thumbs {
        Thumbs { queue: Default::default(), kept: None, results: mpsc::channel().1, slots: HashMap::new(), clock: 0, requests: 0 }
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
            let _held = Held { queue: &queue, bytes: LARGE };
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
        let held = Held { queue: &queue, bytes: LARGE };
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
        let held = Held { queue: &queue, bytes: MOST_DECODING };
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

    /// Slow colour changes and hard edges 300 px apart. With `lines`, one quarter has soft fine ones 3 px apart.
    fn like_a_photo(w: u32, h: u32, lines: bool) -> image::RgbImage {
        image::RgbImage::from_fn(w, h, |x, y| {
            if lines && x < w / 2 && y < h / 2 { return image::Rgb([if x % 3 == 0 { 100 } else { 155 }; 3]) }
            let edge = if (x / 300 + y / 300) % 2 == 0 { 40 } else { 200 };
            image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, edge])
        })
    }

    #[test]
    fn a_small_picture_from_the_large_one_looks_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let decoded = |p: &Path, side| match pictures::decode_ourselves(p, side) { Ours::Done(Some(i)) => i, _ => panic!("{p:?} at {side}") };
        for (w, h, lines) in [(3000, 2000, true), (2000, 3000, true), (1000, 700, false), (300, 200, false)] {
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
}
