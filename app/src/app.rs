//! What the window knows, and how it takes in what happens in the background.
use crate::lang;
use crate::tr;
use crate::tray::Tray;
use crate::act::Act;
use crate::fetch::{Fetching, Plan};
use crate::history::History;
use crate::listing::{Listing, Refilter};
use crate::map::MapView;
use crate::remote::Remote;
use crate::renaming::{RenameBox, TakingBack};
use crate::saver::SavedLibrary;
#[cfg(not(target_arch = "wasm32"))]
use crate::streets::internet;
use crate::streets::{Streets, Web};
use crate::tagger::{Did, Tagger, Stamps};
use crate::opening::{OpenPlace, Patience, Sidebar};
use crate::theme::{self, color};
use crate::thumbs::{SHARP, Thumbs};
use crate::together::Together;
use crate::updates::{Source, Updates};
use crate::watch::{News, Watcher};
#[cfg(debug_assertions)]
use bridgecraft_core::clock::Instant;
use bridgecraft_core::disk;
use bridgecraft_core::entry::{Entry, Kind, SortBy};
use bridgecraft_core::kept::{self, Kept};
use bridgecraft_core::meta::Edit;
use bridgecraft_core::library::{Library, Place};
use bridgecraft_core::drives::{self, Drives};
use bridgecraft_core::{fsutil, handoff};
use eframe::egui;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub use bridgecraft_core::library::View;

/// The small window that is open, if any.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dialog { None, Rename, PutBack, NewFolder, Bin, Rejects, BinFolder, MoveFiles, Taken, Sharing, Colors, AddApp, Run, Download, Streets, Together, LeaveRoom, Keys, About, Duplicates, Sheet, SheetGaps }

/// What the app is told when it starts. Tests use folders of their own.
pub struct Setup { pub start: Option<PathBuf>, pub home: PathBuf, pub config: PathBuf, /** Where thumbnails are kept, if they are. */ pub thumbnails: Option<PathBuf>, pub web: Web, pub drives: Arc<dyn drives::Source>, pub updates: Source }

#[cfg(not(target_arch = "wasm32"))]
impl Setup {
    /// `updated` if an update has just started this copy.
    pub fn on_this_computer(start: Option<PathBuf>, updated: bool) -> Setup {
        use bridgecraft_core::places;
        let home = places::home();
        #[allow(unused_mut)]
        let mut drives: Arc<dyn drives::Source> = Arc::new(drives::System::new());
        #[cfg(debug_assertions)]
        if crate::shot::wants_drives() { drives = Arc::new(crate::shot::MadeDrives) }
        Setup { start, config: places::config(&home), thumbnails: Some(places::thumbnails(&home)), home, web: internet(), drives, updates: Source::real(updated) }
    }
}

/// The tabs of the lower block on the left, by number.
pub const FILTER: usize = 0;
pub const COLLECTIONS: usize = 1;

/// How the files are shown, and which panels are open.
pub struct Look {
    pub view: View,
    /// The smallest width of a thumbnail, set by the slider.
    pub cell: f32,
    pub columns: usize,
    pub captions: bool,
    pub grid_lines: bool,
    /// The size thumbnails are decoded at.
    pub thumb: u32,
    /// Scroll to the current file in the next frame.
    pub reveal: bool,
    /// The files drawn in this frame that aren't read yet, to be read before the others.
    pub on_screen: Vec<PathBuf>,
    /// Files are being dragged, and to which place if there is one under the pointer.
    pub drag: Option<Option<usize>>,
    /// The folder in the sidebar that they are held over.
    pub drag_to: Option<PathBuf>,
    /// The row of small photos in the large view.
    pub photo_bar: bool,
    /// How many GB the photos may be kept and decoded in.
    pub memory: u64,
    /// Remembered, unlike the rest here.
    pub hidden_files: bool,
    pub left_open: bool,
    pub right_open: bool,
    /// The open tab of each block that has tabs.
    pub left_top: usize,
    pub left_bottom: usize,
    pub right_bottom: usize,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            view: View::Thumbnails, cell: 170.0, columns: 1, captions: true, grid_lines: false, thumb: SHARP, reveal: false, on_screen: vec![], drag: None, drag_to: None,
            photo_bar: true, memory: crate::ahead::USUAL, hidden_files: false, left_open: true, right_open: true, left_top: 0, left_bottom: FILTER, right_bottom: 0,
        }
    }
}

/// The open dialog, and what has been typed but not used yet.
pub struct Forms {
    pub dialog: Dialog,
    /// Move the keyboard to the search box in the next frame.
    pub find: bool,
    /// Waiting for a yes, because some of them could run a program.
    pub to_open: Vec<PathBuf>,
    /// They could run a program. If not, they are online only.
    pub risky: bool,
    /// The app to open them with, or none for each file's usual one.
    pub to_app: Option<handoff::App>,
    /// The folder of the tree that would go to the trash.
    pub going: PathBuf,
    /// The rejected files that the question is about.
    pub rejects: Vec<PathBuf>,
    /// What would be downloaded, by itself or by opening files.
    pub download: Plan,
    pub rename: RenameBox,
    pub new_folder: String,
    /// Where the selected files should go.
    pub move_to: String,
    pub new_keyword: String,
    pub new_collection: String,
}

impl Default for Forms {
    fn default() -> Forms {
        Forms { dialog: Dialog::None, find: false, to_open: vec![], risky: false, to_app: None, going: PathBuf::new(), rejects: vec![], download: Plan::default(), rename: RenameBox::default(), new_folder: String::new(), move_to: String::new(), new_keyword: String::new(), new_collection: String::new() }
    }
}

pub struct Bridge {
    pub ctx: egui::Context,
    pub history: History,
    pub files: Listing,
    pub look: Look,
    pub map: MapView,
    pub timeline: crate::timeline::TimelineView,
    pub forms: Forms,
    pub review: bool,
    pub closeup: crate::closeup::Closeup,
    pub film: crate::filmstrip::Film,
    /// What the window was last told: whether to fill the whole screen.
    pub fills: bool,
    /// What the photos to keep were last worked out from.
    pub further: Option<crate::filmstrip::Asked>,
    pub message: String,
    pub taking_back: TakingBack,
    /// Change it with `change_library`, which saves it too.
    pub library: SavedLibrary,
    pub config: PathBuf,
    pub home: PathBuf,
    pub sidebar: Sidebar,
    pub patience: Patience,
    pub open: OpenPlace,
    pub apps: Vec<handoff::App>,
    pub thumbs: Thumbs,
    /// Moves things to the trash. Tests have one of their own.
    pub to_bin: fn(&[PathBuf]) -> Result<(), String>,
    pub tagger: Tagger,
    pub watcher: Watcher,
    pub(crate) refilter: Refilter,
    pub remote: Remote,
    pub streets: Streets,
    pub fetching: Option<Fetching>,
    pub updates: Updates,
    pub together: Together,
    pub duplicates: crate::duplicates::Duplicates,
    pub moving: crate::moving::Moving,
    /// Ctrl+C, X and V on their way to a text field.
    #[cfg(not(target_arch = "wasm32"))]
    pub handing: crate::clip::HandOn,
    pub clip: crate::clip::Clip,
    pub sharing: crate::share::Sharing,
    pub sheet: crate::sheet::Sheets,
    pub adding: crate::adding::Adding,
    pub colors: crate::shared_colors::Colors,
    /// What draws the window, if it says so.
    pub graphics: Option<String>,
    pub tray: Tray,
    #[cfg(debug_assertions)]
    pub shot: Option<(PathBuf, Instant)>,
}

impl Bridge {
    pub fn new(ctx: &egui::Context, mut setup: Setup) -> Self {
        lang::start(&setup.config);
        theme::apply(ctx);
        let drives = look_for_drives(ctx, setup.drives.clone());
        let (library, message) = SavedLibrary::load(ctx, setup.config.join("library.json"));
        let start = Start::choose(ctx, setup.start.take(), library.recent.first(), &setup.home);
        let mut b = Bridge::assemble(ctx, setup, start.folder, drives, library, message);
        if !start.keep_last { b.remember() }
        b.take_number();
        b.load();
        b.compare_colors();
        if let Some(file) = start.file { b.pick_file(&file) }
        b
    }

    /// Puts the parts of the window together, at the folder `at`. Nothing is listed yet.
    fn assemble(ctx: &egui::Context, setup: Setup, at: PathBuf, drives: Drives, library: SavedLibrary, message: String) -> Self {
        let Setup { home, config, thumbnails, web, updates, .. } = setup;
        let mut tagger = Tagger::new(ctx);
        let thumbs = Thumbs::new(ctx, thumbnails.map(|d| Kept::new(d, kept::MOST)));
        tagger.kept = thumbs.kept.clone();
        let colors = crate::shared_colors::Colors::new(&home);
        Bridge {
            ctx: ctx.clone(),
            history: History::new(Place::Folder(at)), files: Listing::default(), look: Look { hidden_files: disk::is_file(&hidden_files(&config)), ..Look::default() }, map: MapView::default(), timeline: Default::default(), forms: Forms::default(),
            review: false, closeup: Default::default(), film: Default::default(),
            // A program that was killed while it filled the screen starts so, and the first frame takes that
            // back. A Mac window can be made full by its green button, so there it is left alone.
            fills: !cfg!(target_os = "macos"), further: None, message, taking_back: Default::default(), library,
            sidebar: Sidebar::new(&home, drives), home, patience: Patience::default(), open: Default::default(), apps: handoff::installed(),
            thumbs, watcher: Watcher::new(tagger.reports.clone()), to_bin: if cfg!(test) { |_| Err("a test reached the real Recycle Bin".into()) } else { bridgecraft_core::discard::to_trash }, tagger, refilter: Default::default(),
            tray: Tray::new(ctx, &config), streets: Streets::new(ctx, config.clone(), web), remote: Remote::new(ctx, config.clone()), updates: Updates::new(ctx, config.clone(), updates), config, fetching: None, duplicates: Default::default(), moving: Default::default(), #[cfg(not(target_arch = "wasm32"))] handing: Default::default(), sharing: Default::default(), sheet: Default::default(), clip: Default::default(), adding: Default::default(), colors, graphics: None, together: Together::new(),
            #[cfg(debug_assertions)]
            shot: std::env::var_os("BRIDGECRAFT_SHOT").map(|p| (p.into(), Instant::now())),
        }
    }

    /// Selects this file and scrolls to it, if it is shown.
    pub fn pick_file(&mut self, p: &Path) {
        if let Some(i) = self.files.position(p) { self.files.pick(i); self.look.reveal = true }
    }

    /// Puts the open folder at the top of the recent ones.
    fn remember(&mut self) {
        const RECENT: usize = 12;
        let Place::Folder(p) = &self.history.place else { return };
        if self.library.recent.first() == Some(p) { return }
        let p = p.clone();
        self.change_library(move |l| {
            l.recent.retain(|r| *r != p);
            l.recent.insert(0, p.clone());
            l.recent.truncate(RECENT);
        });
    }

    /// Changes the library here at once, and the saved one as soon as that can be done.
    pub fn change_library(&mut self, change: impl Fn(&mut Library) + Send + 'static) {
        self.library.change(change);
        self.collect_library(self.patience.library);
    }

    /// Takes in the saved library, if it is there within `wait`.
    pub fn collect_library(&mut self, wait: Duration) {
        if let Err(e) = self.library.collect(wait) { self.message = tr!("Couldn't save favorites and collections yet: {why}", why = e) }
    }

    /// Whether what is in the place is all read. Whatever needs every file's tags and facts asks this.
    pub fn is_all_read(&self) -> bool { self.open.opening.is_none() && self.files.progress.read == self.files.progress.total }

    /// Whether the order shown goes by dates taken and they aren't all in it yet. Whatever
    /// goes by the order shown asks this besides `is_all_read`.
    pub fn waits_for_dates(&self) -> bool {
        // The Timeline always goes by these dates, whatever order is chosen. It takes them in when
        // the files are filtered again, which a large folder has to wait for.
        if self.look.view == View::Timeline { return !self.is_all_read() || self.files.owes_dates() || self.refilter.waiting().is_some() }
        self.files.sort.0 == SortBy::Taken && (!self.is_all_read() || self.files.waits_for_dates())
    }

    /// Puts the files in the order they were taken, if that is chosen and every date is there.
    fn order_by_date(&mut self) -> bool { self.is_all_read() && self.files.settle_dates() }

    pub fn sort(&mut self, by: SortBy, down: bool) {
        self.files.sort_by(by, down);
        self.order_by_date();
    }

    /// Every change of tags goes through here: it shows at once and is saved behind.
    pub fn mark(&mut self, path: PathBuf, edit: Edit) {
        if !self.tagger.edit(path.clone(), edit.clone()) { return }
        let changed = self.files.mark(&path, edit);
        self.refilter.note(changed);
        self.ctx.request_repaint();
    }

    /// Takes in tags that finished reading or saving in the background.
    pub fn collect_tags(&mut self) {
        let mut changed = false;
        // RAW photos rotated here. Their picture may be made from before, whether or not their facts tell.
        let mut turned = HashSet::new();
        while let Ok(d) = self.tagger.done.try_recv() {
            if d.did != Did::Read { self.tagger.pending = self.tagger.pending.saturating_sub(1) }
            match d.result {
                Ok(_) if d.did == Did::Arranged => {}
                Err(e) if d.did == Did::Arranged => self.message = tr!("Your order is only here until you leave this folder. It couldn't be saved: {why}", why = e),
                Ok(t) => {
                    if let Some(Stamps { looked_up: (before, after), .. }) = d.stamps { self.watcher.tagged(d.path.clone(), before, after) }
                    // Only what the write itself put there: another program's save just before or after our
                    // mark must not pass as ours.
                    if let Some(Stamps { written: Some((before, after)), .. }) = d.stamps { self.thumbs.tagged(&d.path, before, after) }
                    // For a RAW photo the facts below say so, whoever wrote what is beside it. One whose facts
                    // don't, as there are none from before, is made again after them.
                    if d.did == Did::Turned {
                        if bridgecraft_core::entry::is_raw(&bridgecraft_core::entry::ext_of(&d.path)) { turned.insert(d.path.clone()); }
                        else { self.thumbs.refresh(&d.path) }
                    }
                    changed |= if d.did == Did::Tagged { self.files.written(d.path, d.ticket, Some(t)) } else { self.files.take_tags(d.path, d.ticket, t) };
                }
                Err(e) if d.did == Did::Turned => self.message = tr!("Couldn't rotate {name}: {why}", name = fsutil::name_of(&d.path), why = e),
                Err(e) if d.did == Did::Tagged => {
                    self.message = tr!("Couldn't tag {name}: {why}", name = fsutil::name_of(&d.path), why = e);
                    changed |= self.files.written(d.path, d.ticket, None);
                }
                Err(e) => changed |= self.files.take_problem(d.path, d.ticket, e),
            }
        }
        while let Ok((p, ticket, f)) = self.tagger.facts.try_recv() {
            if self.files.facts.get(&p).is_some_and(|was| was.turn != f.turn) {
                self.thumbs.refresh(&p);
                turned.remove(&p);
            }
            changed |= self.files.take_facts(p, ticket, f);
        }
        for p in turned { self.thumbs.refresh(&p) }
        let mut news = self.refilter.catch_up(&mut self.files, changed);
        // Every time, since a reading can end without any news.
        let takes_over = self.files.sort_now() != self.files.sort;
        // Wakes the window when rewritten dates have settled. Asked before the sort: should the
        // time run out in between, the sort sees that too.
        if let Some(wait) = self.files.calm_left() { self.ctx.request_repaint_after(wait) }
        let at = self.files.cursor;
        if self.order_by_date() {
            news = true;
            // The view follows once, when the date order takes over from another. The Filmstrip's row
            // also follows later sorts, or it would no longer show the photo that is shown large.
            let follows = takes_over && self.look.view != View::Timeline || self.look.view == View::Filmstrip && self.files.cursor != at;
            if follows && !self.files.selected.is_empty() { self.look.reveal = true }
        }
        if news { self.keep_reviewing() }
    }

    /// If the picture under review left the view, carries on with the next one.
    pub fn keep_reviewing(&mut self) {
        if !self.review || self.files.current().is_some() { return }
        if let Some(i) = self.files.nearest(|_| true) { self.files.pick(i) }
        self.act(Act::Review(true));
    }

    /// Takes in what other apps did to the open place. Only what changed is touched.
    pub fn collect_news(&mut self) {
        self.collect_drives();
        self.collect_library(Duration::ZERO);
        self.take_opened(Duration::ZERO);
        self.take_put_back(Duration::ZERO);
        self.take_duplicates(Duration::ZERO);
        self.take_moved(Duration::ZERO);
        self.ask_about_gaps();
        self.take_shared(Duration::ZERO);
        self.take_apps(Duration::ZERO);
        self.take_colors(Duration::ZERO);
        let mut listing = None;
        while let Ok(n) = self.watcher.news.try_recv() {
            match n {
                News::Listing(id, entries) => if self.watcher.is_current(id) { listing = Some(entries) },
                News::Picture(p) => self.thumbs.refresh(&p),
            }
        }
        let Some(entries) = listing else { return };
        let folders = |all: &[Entry]| all.iter().filter(|e| e.kind == Kind::Folder).map(|e| e.path.clone()).collect::<HashSet<_>>();
        if folders(&entries) != folders(&self.files.entries) { self.sidebar.wilt() }
        self.open.trouble = None;
        // Something that assistants may not see could have come in while a picture is taken.
        self.remote.moved_on();
        let there: HashSet<&Path> = entries.iter().map(|e| e.path.as_path()).collect();
        let gone: HashSet<&Path> = self.files.entries.iter().map(|e| e.path.as_path()).filter(|p| !there.contains(p)).collect();
        self.thumbs.gone_all(&gone);
        self.files.replace(entries);
        self.thumbs.note_files(&self.files.entries);
        self.keep_reviewing();
    }

    /// Shows or hides hidden files, here and in the tree, and remembers which.
    pub fn show_hidden(&mut self, on: bool) {
        self.look.hidden_files = on;
        self.sidebar.replant();
        self.load();
        if let Err(e) = fsutil::remember(&hidden_files(&self.config), on) { self.message = tr!("This won't be remembered: {why}", why = e) }
    }

    /// Shows the place that history now points at.
    pub fn enter(&mut self) {
        self.open.leave();
        self.files.leave();
        self.map.leave();
        self.timeline.leave();
        self.look.reveal = true;
        self.review = false;
        self.message.clear();
        // The question about the rejects was about the place that is left, and so was the contact sheet.
        if matches!(self.forms.dialog, Dialog::Rejects | Dialog::Sheet) { self.forms.dialog = Dialog::None }
        self.forms.rejects.clear();
        // There is nothing to put on a map or a timeline there.
        if self.at_computer() && matches!(self.look.view, View::Map | View::Timeline) { self.set_view(View::Thumbnails) }
        self.remember();
        self.load();
    }
}

#[cfg(test)]
impl Bridge {
    /// As if the filter had just run, and taken this long.
    pub fn filtered_just_now(&mut self, took: Duration) { self.refilter.just_ran(took) }
}

fn look_for_drives(ctx: &egui::Context, source: Arc<dyn drives::Source>) -> Drives {
    let repaint = ctx.clone();
    Drives::new(source, drives::LIMIT, move || repaint.request_repaint())
}

/// Where the app starts.
struct Start {
    folder: PathBuf,
    /// To be selected there.
    file: Option<PathBuf>,
    /// The last folder isn't there now. It stays the last one: its drive may be back next time.
    keep_last: bool,
}

impl Start {
    /// What was asked for, or else the last folder, or else Pictures or home.
    fn choose(ctx: &egui::Context, asked: Option<PathBuf>, last: Option<&PathBuf>, home: &Path) -> Start {
        let asked = asked.and_then(|p| if disk::is_dir(&p) { Some((p, None)) } else if disk::is_file(&p) { Some((p.parent()?.into(), Some(p))) } else { None });
        if let Some((folder, file)) = asked { return Start { folder, file, keep_last: false } }
        if let Some(p) = last.filter(|p| answers(ctx, p)) { return Start { folder: p.clone(), file: None, keep_last: false } }
        let pictures = home.join("Pictures");
        Start { folder: if disk::is_dir(&pictures) { pictures } else { home.into() }, file: None, keep_last: last.is_some() }
    }
}

/// Whether this folder can be opened now. A drive that is off or asleep could keep the
/// window from starting, so it isn't waited for.
fn answers(ctx: &egui::Context, folder: &Path) -> bool {
    const PATIENCE: Duration = Duration::from_secs(1);
    let p = folder.to_path_buf();
    bridgecraft_core::background::wait(&crate::opening::away(ctx, move || disk::read_dir(&p).is_ok()), PATIENCE).unwrap_or(false)
}

const CELL: &str = "thumbnail size";
const SORT: &str = "sort";
const DOWN: &str = ", descending";
const BAR: &str = "photo bar";
const LEFT: &str = "left panels";
const RIGHT: &str = "right panels";
const MEMORY: &str = "memory for photos";
const PATTERN: &str = "rename pattern";
const KEEP_NAME: &str = "keep original name";
impl Bridge {
    /// Also without a frame, and with little held for a window that nobody sees.
    pub fn heed_memory(&mut self) { self.thumbs.heed_memory(self.tray.hidden) }

    /// How things looked when the app was last closed.
    pub fn recall_look(&mut self, from: &dyn eframe::Storage) {
        let cell = from.get_string(CELL).and_then(|c| c.parse::<f32>().ok()).filter(|c| c.is_finite());
        if let Some(c) = cell { self.look.cell = c.clamp(*crate::bars::CELLS.start(), *crate::bars::CELLS.end()) }
        // Shown unless it was switched off.
        if from.get_string(BAR).as_deref() == Some("off") { self.look.photo_bar = false }
        if from.get_string(LEFT).as_deref() == Some("off") { self.look.left_open = false }
        if from.get_string(RIGHT).as_deref() == Some("off") { self.look.right_open = false }
        // One of those that can be chosen, or the usual one: never more than was asked for.
        let memory = from.get_string(MEMORY).and_then(|m| m.parse().ok()).filter(|m| crate::ahead::CHOICES.contains(m));
        if let Some(gb) = memory { self.look.memory = gb }
        if let Some(p) = from.get_string(PATTERN).filter(|p| !p.is_empty()) { self.forms.rename.pattern = p }
        // Not unless it was ticked.
        if from.get_string(KEEP_NAME).as_deref() == Some("on") { self.forms.rename.keep = true }
        let sort = from.get_string(SORT).unwrap_or_default();
        let (name, down) = sort.strip_suffix(DOWN).map_or((sort.as_str(), false), |s| (s, true));
        if let Some(by) = crate::bars::SORTS.iter().find(|s| s.1 == name) { self.sort(by.0, down) }
    }
}

/// There when the person asked to see hidden files. It holds nothing.
fn hidden_files(config: &Path) -> PathBuf { config.join("show-hidden-files") }

impl eframe::App for Bridge {
    /// Runs before each frame, and also while the window is hidden behind others.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        if crate::mac_menu::about_asked() { self.act(crate::act::Act::Ask(Dialog::About)) }
        self.heed_tray(ctx);
        self.mind_closing(ctx);
        self.heed_memory();
        self.answer_assistants(ctx);
        self.report_start();
    }
    /// Before egui takes in the input of a frame.
    #[cfg(not(target_arch = "wasm32"))]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) { self.hand_on(ctx, raw, cfg!(target_os = "windows")) }
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) { self.frame(ui) }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) { self.keep_number(); self.say_goodbye(); self.leave_moving(); bridgecraft_core::pictures::stop_converting() }
    fn save(&mut self, to: &mut dyn eframe::Storage) { 
        to.set_string(CELL, self.look.cell.round().to_string());
        to.set_string(BAR, if self.look.photo_bar { "on" } else { "off" }.into());
        to.set_string(LEFT, if self.look.left_open { "on" } else { "off" }.into());
        to.set_string(RIGHT, if self.look.right_open { "on" } else { "off" }.into());
        to.set_string(MEMORY, self.look.memory.to_string());
        to.set_string(PATTERN, self.forms.rename.pattern.clone());
        to.set_string(KEEP_NAME, if self.forms.rename.keep { "on" } else { "off" }.into());
        to.set_string(SORT, format!("{}{}", crate::bars::sort_name(self.files.sort.0), if self.files.sort.1 { DOWN } else { "" }));
    }
    /// Only the window and what `save` says. What egui itself keeps isn't worth a file.
    fn persist_egui_memory(&self) -> bool { false }
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] { color::BG.to_normalized_gamma_f32() }
}

impl Bridge {
    pub fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        #[cfg(debug_assertions)]
        self.self_shot(&ctx);
        // Every large picture brings the small one that the grid shows. A browser and a room have sizes of their own.
        self.thumbs.small = (!cfg!(target_arch = "wasm32") && !self.in_room()).then_some(self.look.thumb);
        self.thumbs.memory = self.look.memory;
        self.thumbs.update(&ctx);
        if !self.review { self.thumbs.fill_bar(&[]) }
        // Not `review`: the Filmstrip view is as close, and would take back in each frame what it asked for.
        if !self.is_close_up() || self.in_room() { self.stop_further() }
        self.collect_news();
        self.collect_tags();
        self.collect_downloads();
        self.collect_updates();
        self.collect_room();
        self.sidebar.drives.watch(self.at_computer() || self.look.left_open && self.look.left_top == 1);
        if let Some(wait) = self.refilter.waiting() { ctx.request_repaint_after(wait) }
        self.remote.note_use(&ctx);
        if self.look.view != View::Map || self.review || self.in_room() { self.streets.rest() }
        let mut acts = Vec::new();
        if self.in_room() { self.room_keys(&ctx, &mut acts) } else { self.keys(&ctx, &mut acts) }
        if !self.is_close_up() || self.in_room() { self.leave_closeup() }
        if self.in_room() { self.room_screen(ui, &mut acts) } else if self.forms.dialog == Dialog::Sheet { self.sheet_screen(ui, &mut acts) } else if self.review { self.review_screen(ui, &mut acts) } else { self.panels(ui, &mut acts) }
        // A room stays with the photos it was opened with.
        if !self.in_room() { self.drops(&ctx, &mut acts) }
        self.dialogs(&ctx, &mut acts);
        self.guard_pictures(&ctx);
        let on_screen = std::mem::take(&mut self.look.on_screen);
        if !self.is_all_read() { self.tagger.read_first(on_screen) }
        for a in acts { self.act(a) }
        // However the pages were left.
        if self.sheet.open && (self.forms.dialog != Dialog::Sheet || self.in_room()) { self.leave_sheet() }
        self.fill_screen(&ctx);
    }
}
