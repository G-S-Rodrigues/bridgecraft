//! Batch renaming and taking it back. The window shows what will happen before anything does.
use crate::act::Act;
use crate::app::{Bridge, Dialog};
use crate::cut_off::PuttingBack;
use bridgecraft_core::library::{Place, Preset};
use crate::lang::{fill, t, tn};
use crate::moving::{Answer, Doing};
use crate::tagger::guarded;
use crate::tr;
use crate::text::file_name;
use crate::theme::color;
use crate::widgets::{first_few, typed};
use bridgecraft_core::arranged::{self, Left};
use bridgecraft_core::entry::{self, stamp, Kind, Stamp};
use bridgecraft_core::facts;
use bridgecraft_core::kept::Kept;
use bridgecraft_core::rename::{self, CutOff, Naming, Piece, Step};
use bridgecraft_core::{disk, fsutil::name_of, meta};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use eframe::egui::{self, Ui};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

type Plan = Result<Vec<Step>, String>;
/// The field ends here, so that a number never has to be used a second time.
const MOST: usize = 999_999_999;

pub struct RenameBox { pub pattern: String, pub start: usize, /** Each photo's name is written into it first. */ pub keep: bool, /** The number as the library has it. A field that differs was typed in. */ known: usize, /** The number the last rename began with, and the one after it. */ began: Option<(usize, usize)>, /** The pattern as the rows of the window, read anew whenever it isn't what they say. */ pub rows: Vec<Piece>, /** The preset last chosen or saved. */ chosen: Option<String>, /** The line for a preset's name, while it is open. */ pub naming: Option<String>, preview: Option<Preview> }
impl Default for RenameBox { fn default() -> Self { RenameBox { pattern: "{name}_{n:3}".into(), start: 1, keep: false, known: 1, began: None, rows: vec![], chosen: None, naming: None, preview: None } } }

/// What a row can be besides text, by name and by what it puts in the pattern.
pub fn pieces() -> [(&'static str, &'static str); 3] { [(t("Sequence number"), "{n:3}"), (t("Current name"), "{name}"), (t("Original name"), "{original}")] }

/// How wide the buttons at the right are, and the menu of kinds in a row.
const BUTTONS: f32 = 150.0;
const KIND: f32 = 170.0;
/// The longest name of a preset.
const LONGEST_NAME: usize = 60;

/// The rows of a pattern. One that can't be read is one row of text.
fn rows_of(pattern: &str) -> Vec<Piece> {
    match rename::pieces(pattern) {
        Ok(rows) if !rows.is_empty() => rows,
        _ => vec![Piece::Text(pattern.into())],
    }
}

fn headed(ui: &mut Ui, words: &str) {
    ui.horizontal(|ui| {
        ui.strong(words);
        ui.add(egui::Separator::default().horizontal());
    });
}

/// The controls of one row: its kind, and what goes with that. One number serves all of them.
fn row(ui: &mut Ui, row: &mut Piece, start: &mut usize) {
    let text = matches!(row, Piece::Text(_));
    let chosen = pieces().into_iter().find_map(|(what, code)| {
        let kind = rename::pieces(code).ok()?.pop()?;
        (std::mem::discriminant(&kind) == std::mem::discriminant(row)).then_some(what)
    });
    egui::ComboBox::from_id_salt("kind").width(KIND).selected_text(chosen.unwrap_or_else(|| t("Text"))).show_ui(ui, |ui| {
        if ui.selectable_label(text, t("Text")).clicked() && !text { *row = Piece::Text(String::new()) }
        for (what, code) in pieces() {
            if ui.selectable_label(chosen == Some(what), what).clicked() && chosen != Some(what) {
                if let Some(kind) = rename::pieces(code).ok().and_then(|mut all| all.pop()) { *row = kind }
            }
        }
    });
    match row {
        // Plus and minus keep their room.
        Piece::Text(s) => { ui.add(egui::TextEdit::singleline(s).hint_text(t("Text to add")).desired_width((ui.available_width() - 72.0).max(60.0))); }
        Piece::Number(width) => {
            ui.add(egui::DragValue::new(start).speed(0.0).range(0..=MOST));
            // A number without a width is as wide as one digit.
            let digits = width.unwrap_or(1).max(1);
            egui::ComboBox::from_id_salt("digits").width(90.0).selected_text(tn("{n} digit", "{n} digits", digits)).show_ui(ui, |ui| {
                for d in 1..=6 { if ui.selectable_label(*width == Some(d), tn("{n} digit", "{n} digits", d)).clicked() { *width = Some(d) } }
            });
        }
        Piece::Name | Piece::Original => {}
    }
}

fn sign(ui: &mut Ui, enabled: bool, sign: &str, name: &'static str) -> bool {
    let button = ui.add_enabled(enabled, egui::Button::new(sign).min_size(egui::vec2(24.0, 0.0)));
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    button.clicked()
}

/// Whether the names of this pattern use the original names.
fn wants_originals(pattern: &str) -> bool { rename::pieces(pattern).is_ok_and(|all| all.contains(&Piece::Original)) }

/// Whether the names of this pattern use the number.
fn numbered(pattern: &str) -> bool { rename::pieces(pattern).is_ok_and(|all| all.iter().any(|p| matches!(p, Piece::Number(_)))) }

/// The photos a rename writes into: those that get another name. Not links: the name in the file
/// they lead to isn't theirs.
fn written_into(steps: &[Step]) -> Vec<PathBuf> {
    steps.iter().filter(|s| s.from != s.to && Kind::of(&s.from).is_photo() && !disk::is_symlink(&s.from)).map(|s| s.from.clone()).collect()
}

/// What the thread that writes the original names came back with.
#[derive(Default)]
pub(crate) struct Named {
    pub steps: Vec<Step>,
    /// How each photo that was rewritten was and is.
    pub written: Vec<(PathBuf, (Stamp, Stamp))>,
    pub problem: Option<Problem>,
    pub stopped: bool,
    /// Where the rename was asked for, and the number it began with.
    pub from: Option<(Place, usize)>,
    /// What to look at once more before the rename. Only an answer that a test makes by hand has none.
    pub noted: Option<Noted>,
}
/// The photos as they were after the writing, and what the rename was planned from.
pub(crate) struct Noted { all: Vec<Looked>, pressed: Pressed, start: usize }
/// The names of a press, and how each file they were read from was then, with its `.xmp`.
pub(crate) struct Pressed { how: Naming, files: Vec<(PathBuf, Stamp, Option<Stamp>)> }
/// A pattern alone reads nothing from the files.
impl From<&str> for Pressed { fn from(pattern: &str) -> Self { Pressed { how: pattern.into(), files: vec![] } } }

pub(crate) enum Problem { Said(String), /** The thread ended without saying. */ Lost }

/// A photo, and how its file was when it was last looked at.
pub(crate) type Looked = (PathBuf, Option<Stamp>);

/// Looks at every photo before anything is written. The error says how many can't be written to.
pub(crate) fn look_at(photos: &[PathBuf], stop: &AtomicBool) -> Result<Vec<Looked>, String> {
    let (mut all, mut refused, mut first) = (vec![], 0, None);
    for p in photos {
        if stop.load(SeqCst) { break }
        let as_it_is = stamp(p);
        // One that has a name needs no writing.
        let why = match guarded(|| meta::original_name(p)) { Ok(Some(_)) => None, Ok(None) => meta::refusal(p), Err(why) => Some(why) };
        if let Some(why) = why {
            refused += 1;
            first.get_or_insert_with(|| (name_of(p), why));
        }
        all.push((p.clone(), as_it_is));
    }
    match first {
        None => Ok(all),
        Some((name, why)) => Err(fill(&tn("{n} photo can't be written to. The first is {name}: {why}", "{n} photos can't be written to. The first is {name}: {why}", refused), &[("name", &name), ("why", &why)])),
    }
}

/// Writes the name into one photo after the other, until one fails or `stop` is set. Those that
/// were rewritten are added to `written`.
pub(crate) fn write_into(all: &mut [Looked], kept: Option<&Kept>, written: &mut Vec<(PathBuf, (Stamp, Stamp))>, count: &AtomicUsize, stop: &AtomicBool) -> Result<(), String> {
    for (p, as_it_was) in all {
        if stop.load(SeqCst) { break }
        // It writes only into the photo that was looked at, and says so itself, with its name.
        if let Some(done) = guarded(|| meta::keep_name(p, *as_it_was)).map_err(|why| if why == changed(p) { why } else { format!("{}: {why}", name_of(p)) })? {
            // Its saved thumbnails go by the stamp of the file, which the write changed.
            if let Some(k) = kept { k.carry((p, done.0), (p, done.1)) }
            written.push((p.clone(), done));
            // As it is on the disk now, which a downloaded photo's new date can differ from.
            *as_it_was = stamp(p);
        }
        count.fetch_add(1, SeqCst);
    }
    Ok(())
}

/// Whether every photo is still the one that was written to, and the rename still the one that
/// was planned.
pub(crate) fn still_as_noted(all: &[Looked], steps: &[Step], how: impl Into<Naming>, start: usize) -> Result<(), String> {
    if let Some((p, _)) = all.iter().find(|(p, as_it_was)| stamp(p) != *as_it_was) { return Err(changed(p)) }
    let files: Vec<PathBuf> = steps.iter().map(|s| s.from.clone()).collect();
    if rename::plan_named(&files, &how.into(), start, true)? == steps { return Ok(()) }
    Err(steps.first().map_or_else(String::new, |s| changed(&s.from)))
}

/// Whether each of these files is still as it was at the press, and its `.xmp` too, since the
/// names were read from those. Once the names are `written`, only the files that already held
/// theirs: our own writing changed others.
fn as_pressed(pressed: &Pressed, written: bool) -> Result<(), String> {
    let held = |p: &PathBuf| pressed.how.originals.as_ref().is_some_and(|all| all.contains_key(p));
    let other = pressed.files.iter().filter(|f| !written || held(&f.0)).find(|(p, stamp, xmp)| {
        entry::load(p).is_none_or(|now| (now.stamp(), now.sidecar) != (*stamp, *xmp))
    });
    match other { Some((p, ..)) => Err(changed(p)), None => Ok(()) }
}

/// What the thread does: looks at the photos, writes their names, and looks again.
pub(crate) fn name_all(photos: &[PathBuf], steps: Vec<Step>, from: (Place, usize), pressed: impl Into<Pressed>, kept: Option<&Kept>, count: &AtomicUsize, stop: &AtomicBool) -> Named {
    let (start, pressed) = (from.1, pressed.into());
    let mut named = Named { steps, from: Some(from), ..Default::default() };
    match look_at(photos, stop) {
        Err(why) => named.problem = Some(Problem::Said(why)),
        Ok(mut all) => {
            let why = as_pressed(&pressed, false)
                .and_then(|()| write_into(&mut all, kept, &mut named.written, count, stop))
                .err().or_else(|| if stop.load(SeqCst) { None } else { still_as_noted(&all, &named.steps, pressed.how.clone(), start).err() });
            named.problem = why.map(Problem::Said);
            named.noted = Some(Noted { all, pressed, start });
        }
    }
    named.stopped = stop.load(SeqCst);
    named
}

fn changed(p: &Path) -> String { tr!("{name} was changed or given another name meanwhile", name = name_of(p)) }

/// The plan on screen, and what it was made from. `facts` only counts for original names.
struct Preview { files: Vec<PathBuf>, pattern: String, start: usize, keep: bool, version: u64, facts: Option<u64>, plan: Plan, /** How many have no original name. */ missing: usize }

/// What can still be taken back: the last rename or move, or one that was cut off.
#[derive(Default)]
pub struct TakingBack {
    /// Set together with `places`, by `remember` and `came_back`, since both are about the last move.
    pub undo: Vec<Step>,
    /// The places that moved files had in their folder's own order.
    places: Vec<Left>,
    /// A rename that stopped halfway in the folder last opened.
    pub cut_off: Option<CutOff>,
    pub putting_back: Option<PuttingBack>,
}

impl TakingBack {
    pub fn remember(&mut self, undo: Vec<Step>, places: Vec<Left>) { (self.undo, self.places) = (undo, places) }
    /// These files are where they were. If the move back stopped halfway, the rest can still come.
    pub fn came_back(&mut self, moved: &[Step]) -> std::io::Result<()> {
        let came: HashSet<&PathBuf> = moved.iter().map(|s| &s.from).collect();
        self.undo.retain(|s| !came.contains(&s.from));
        // The order only decides how they are shown, so it can't make a move fail.
        self.places = arranged::remember(std::mem::take(&mut self.places))?;
        Ok(())
    }
    /// A move is one that changed folders.
    fn was_a_move(&self) -> bool { self.undo.iter().any(|s| s.from.parent() != s.to.parent()) }
}

impl Bridge {
    /// The pattern, with the original names of the selected files if it uses them.
    fn naming(&self) -> Naming {
        let pattern = self.forms.rename.pattern.clone();
        let stored = |p: PathBuf| {
            let name = facts::named(&self.files.facts.get(&p)?.credits, "Original name")?.to_owned();
            Some((p, name))
        };
        let originals = wants_originals(&pattern).then(|| self.files.selected_files().into_iter().filter_map(stored).collect());
        Naming { pattern, originals }
    }

    /// Always a new one, since the folder may just have changed.
    pub fn rename_plan(&self) -> Plan {
        let RenameBox { start, keep, .. } = self.forms.rename;
        rename::plan_named(&self.files.selected_files(), &self.naming(), start, keep)
    }

    /// Why original names can't be used yet: what is known of a file is from before it changed.
    fn originals_wait(&self) -> Option<&'static str> {
        if !wants_originals(&self.forms.rename.pattern) { return None }
        let changed = self.files.owes_dates() || self.files.selection().any(|e| self.files.outdated.contains(&e.path));
        changed.then(|| t("Files are being read again. Try again in a moment, or refresh if it stays so"))
    }

    /// The same, for what another program changed and nothing has seen yet.
    fn changed_on_disk(&self) -> Option<&'static str> {
        if !wants_originals(&self.forms.rename.pattern) { return None }
        let changed = self.files.selection().filter(|e| e.kind != Kind::Folder).any(|e| entry::load(&e.path).is_none_or(|now| (now.stamp(), now.sidecar) != (e.stamp(), e.sidecar)));
        changed.then(|| t("Files are being read again. Try again in a moment, or refresh if it stays so"))
    }

    /// The plan to show. Making one reads the folder, so it stays until something it depends on changes.
    fn shown_plan(&mut self) -> &Plan {
        let files = self.files.selected_files();
        // Facts can arrive in every frame, and a plan reads the folder. While the button is off
        // anyway, the plan waits for the last of them.
        let waiting = self.reading_words().is_some() || self.originals_wait().is_some();
        let RenameBox { pattern, start, keep, preview, .. } = &self.forms.rename;
        let facts = wants_originals(pattern).then_some(self.files.facts_version);
        let still_right = preview.as_ref().is_some_and(|p| (p.facts == facts || (waiting && p.facts.is_some() && facts.is_some())) && p.version == self.files.version && p.start == *start && p.keep == *keep && p.pattern == *pattern && p.files == files);
        if !still_right {
            #[cfg(test)]
            tests::PLANS.set(tests::PLANS.get() + 1);
            let missing = self.naming().originals.map_or(0, |found| files.iter().filter(|f| !found.contains_key(*f)).count());
            let made = Preview { plan: self.rename_plan(), files, pattern: pattern.clone(), start: *start, keep: *keep, version: self.files.version, facts, missing };
            self.forms.rename.preview = Some(made);
        }
        &self.forms.rename.preview.as_ref().expect("made above").plan
    }

    /// Renames the selected files, if nothing in the folder is in the way by now.
    pub fn rename_selected(&mut self) {
        self.forms.rename.preview = None;
        self.keep_number();
        if self.still_saving() || self.still_reading() { return }
        if let Some(why) = self.originals_wait().or_else(|| self.changed_on_disk()) { self.message = why.into(); return }
        let steps = match self.rename_plan() { Ok(s) => s, Err(e) => { self.message = e; return } };
        // An empty rename would take the place of the last one in Undo.
        if !steps.is_empty() && steps.iter().all(|s| s.from == s.to) { self.message = t("These files have this name already").into(); return }
        let (from, n) = ((self.history.place.clone(), self.forms.rename.start), steps.len());
        if !self.forms.rename.keep {
            let numbered = numbered(&self.forms.rename.pattern);
            if self.rename_with(steps, false, None) { self.count_on(from.1, n, numbered) }
            return
        }
        if let Err(why) = rename::in_the_way(&steps, &self.config) { self.message = tr!("Nothing was renamed: {why}", why); return }
        self.write_names(steps, from)
    }

    /// The library's number, unless someone typed another one here.
    pub fn take_number(&mut self) {
        let saved = self.library.next_number.unwrap_or(1).min(MOST);
        let r = &mut self.forms.rename;
        if r.start == r.known { r.start = saved }
        r.known = saved;
    }

    /// Saves a number that was typed.
    pub fn keep_number(&mut self) {
        let RenameBox { start, known, .. } = self.forms.rename;
        if start == known { return }
        self.forms.rename.known = start;
        self.change_library(move |l| l.next_number = Some(start));
    }

    /// The next rename goes on from this one, wherever it is. The larger number stays if another
    /// open copy has counted further. A number that was typed meanwhile stays too.
    fn count_on(&mut self, start: usize, files: usize, numbered: bool) {
        if !numbered { return }
        let end = start + files;
        self.forms.rename.began = Some((start, end));
        // Nobody typed since the press, so the field takes what the library says next.
        if self.forms.rename.start == start { self.forms.rename.known = start }
        self.change_library(move |l| l.next_number = Some(l.next_number.unwrap_or(1).max(end)));
        self.take_number();
    }

    /// The number the undone rename began with is offered again, unless another one came since.
    fn give_back(&mut self) {
        let Some((start, end)) = self.forms.rename.began.take() else { return };
        if self.forms.rename.start == end { self.forms.rename.known = end }
        self.change_library(move |l| if l.next_number == Some(end) { l.next_number = Some(start) });
        self.take_number();
    }

    /// What a press leaves to the job.
    pub(crate) fn pressed(&self) -> Pressed {
        let how = self.naming();
        let read = self.files.selection().filter(|e| how.originals.is_some() && e.kind != Kind::Folder);
        let files = read.map(|e| (e.path.clone(), e.stamp(), e.sidecar)).collect();
        Pressed { how, files }
    }

    /// Writes each photo's name into it in the background, and renames when all of them have it.
    fn write_names(&mut self, steps: Vec<Step>, from: (Place, usize)) {
        let photos = written_into(&steps);
        // The names of the press are kept through the job.
        let pressed = self.pressed();
        let kept = self.thumbs.kept.clone();
        self.forms.dialog = Dialog::None;
        // Or each photo that gets its name would be taken for a change from outside.
        self.watcher.rest();
        self.set_off(PathBuf::new(), photos.len(), Doing::Names, move |count, stop| Answer::Named(name_all(&photos, steps, from, pressed, kept.as_deref(), count, stop)));
    }

    /// The names are written: now the files can be renamed. Not if they aren't all written, or if
    /// Stop was pressed or the window is closing, also after the last one.
    pub(crate) fn after_names(&mut self, named: Named, stopping: bool) {
        let Named { steps, written, problem, stopped, from, noted } = named;
        let numbered = noted.as_ref().is_some_and(|n| numbered(&n.pressed.how.pattern));
        let why = match problem {
            // Also after Stop: the write that failed can have left a photo under a hidden name.
            Some(Problem::Said(why)) => Some(tr!("Nothing was renamed: {why}", why)),
            _ if stopped || stopping => Some(t("Stopped. Nothing was renamed").into()),
            Some(Problem::Lost) => Some(t("Nothing was renamed").into()),
            // The answer can have waited for hours, with the window closed to the tray.
            None => noted.and_then(|n| as_pressed(&n.pressed, true).and_then(|()| still_as_noted(&n.all, &steps, n.pressed.how, n.start)).err()).map(|why| tr!("Nothing was renamed: {why}", why)),
        };
        match why {
            Some(why) => {
                for (p, (before, after)) in &written { self.thumbs.tagged(p, *before, *after) }
                self.message = why;
                self.load_again()
            }
            None => {
                let n = steps.len();
                if let (true, Some(from)) = (self.rename_with(steps, false, Some(&written)), from) { self.count_on(from.1, n, numbered) }
            }
        }
    }

    pub fn run_rename(&mut self, steps: Vec<rename::Step>, undoing: bool) { self.rename_with(steps, undoing, None); }

    /// `written` says that the original names were written first, and into which photos. That took a
    /// while, so what is selected and open by now stays as it is. Says whether the files were renamed.
    fn rename_with(&mut self, steps: Vec<Step>, undoing: bool, written: Option<&[(PathBuf, (Stamp, Stamp))]>) -> bool {
        if self.still_saving() {
            if let Some(written) = written {
                for (p, (before, after)) in written { self.thumbs.tagged(p, *before, *after) }
                self.load_again()
            }
            return false
        }
        // Until the end, also if it fails: what is decoded while names change isn't saved.
        let kept = self.thumbs.kept.clone();
        let _renaming = kept.as_ref().map(|k| k.renaming());
        // Names may have changed halfway, and which ones isn't known, so no picture stays.
        if let Err(e) = rename::apply(&steps, &self.config) { self.clip.let_go(); self.load(); self.message = e; return false }
        self.clip.follow(&steps);
        self.files.follow(&steps);
        self.thumbs.follow(&steps);
        // Those that got their names are the same pictures as before.
        if let Some(written) = written {
            let to: HashMap<&Path, &Path> = steps.iter().map(|s| (s.from.as_path(), s.to.as_path())).collect();
            for (p, (before, after)) in written { self.thumbs.tagged(to.get(p.as_path()).copied().unwrap_or(p), *before, *after) }
        }
        if let Some(k) = &kept { k.follow(&steps) }
        let lost = arranged::follow(&steps).err();
        // Right after the press all of them are selected, under their new names already.
        if written.is_none() { self.files.selected = steps.iter().map(|s| s.to.clone()).collect() }
        let changed = steps.iter().filter(|s| s.from != s.to).count();
        self.message = if undoing { tn("Restored {n} file", "Restored {n} files", changed) } else { tn("Renamed {n} file", "Renamed {n} files", changed) };
        // A rename has no places to give back: it stays in its folder, and the order follows it.
        self.taking_back.remember(if undoing { vec![] } else { rename::undo(&steps) }, vec![]);
        self.change_library(move |l| l.follow(&steps));
        // The start of an earlier rename must not come back with the undo of a later one.
        if undoing { self.give_back() } else { self.forms.rename.began = None }
        if written.is_none() { self.forms.dialog = Dialog::None }
        self.load_again();
        self.say_order(lost);
        true
    }

    /// Takes back the last rename or move.
    pub fn undo_last(&mut self) {
        if self.taking_back.was_a_move() { self.move_back() } else if !self.taking_back.undo.is_empty() { self.run_rename(self.taking_back.undo.clone(), true) }
    }

    pub fn rename_box(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.take_number();
        let r = &mut self.forms.rename;
        if r.rows.is_empty() || rename::text(&r.rows) != r.pattern { r.rows = rows_of(&r.pattern) }
        // The buttons take their width first, and the rest scrolls if the window is low.
        let left = ui.available_width() - BUTTONS - ui.spacing().item_spacing.x;
        let height = ui.ctx().content_rect().height() - 90.0;
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(left);
                egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, true]).show(ui, |ui| self.rename_sections(ui));
            });
            ui.vertical(|ui| {
                ui.set_width(BUTTONS);
                ui.vertical_centered_justified(|ui| self.rename_buttons(ui, acts));
            });
        });
    }

    /// The preset that the window shows, and whether the rows or the box differ from it: the one
    /// chosen, or else the first that is what is there.
    fn shown_preset(&self) -> Option<(String, bool)> {
        let now = Preset { pattern: self.forms.rename.pattern.clone(), keep: self.forms.rename.keep };
        let chosen = self.forms.rename.chosen.as_ref().and_then(|n| self.library.presets.get(n).map(|p| (n.clone(), *p != now)));
        chosen.or_else(|| self.library.presets.iter().find(|p| *p.1 == now).map(|p| (p.0.clone(), false)))
    }

    fn rename_presets(&mut self, ui: &mut Ui) {
        let shown = self.shown_preset();
        let words = match &shown {
            None => t("No preset").to_owned(),
            Some((name, false)) => name.clone(),
            Some((name, true)) => tr!("{name} (changed)", name),
        };
        // Rows that can't be read would be a preset that can never rename.
        let readable = rename::pieces(&self.forms.rename.pattern).is_ok_and(|all| !all.is_empty());
        let (mut pick, mut save, mut delete) = (None, None, None);
        // From the right, so that the list takes what the buttons leave.
        ui.horizontal(|ui| ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_enabled_ui(shown.is_some(), |ui| ui.menu_button(t("Delete…"), |ui| {
                // It can't be undone, so it takes a second click.
                let Some((name, _)) = &shown else { return };
                if ui.button(tr!("Delete {name}", name)).clicked() { delete = Some(name.clone()); ui.close() }
            }));
            if ui.add_enabled(readable, egui::Button::new(t("Save…"))).clicked() {
                // A second click closes the line again.
                self.forms.rename.naming = match self.forms.rename.naming { Some(_) => None, None => Some(shown.as_ref().map(|s| s.0.clone()).unwrap_or_default()) };
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| match &mut self.forms.rename.naming {
                Some(name) => {
                    if name.chars().count() > LONGEST_NAME { *name = name.chars().take(LONGEST_NAME).collect() }
                    let button = if self.library.presets.contains_key(name.trim()) { t("Replace") } else { t("Save") };
                    let wide = (ui.available_width() - 90.0).max(60.0);
                    let (line, ready) = typed(ui, name, t("Name of the preset"), button, wide);
                    if ui.memory(|m| m.focused().is_none()) { line.request_focus() }
                    if ready { save = Some(name.trim().to_owned()) }
                }
                None => {
                    let list = egui::ComboBox::from_id_salt("preset").width(ui.available_width()).truncate().selected_text(words.clone()).show_ui(ui, |ui| {
                        for name in self.library.presets.keys() {
                            if ui.selectable_label(shown.as_ref().is_some_and(|s| s.0 == *name), name).clicked() { pick = Some(name.clone()) }
                        }
                    });
                    if shown.is_some() { list.response.on_hover_text(words.clone()); }
                }
            });
        }));
        if let Some(name) = pick {
            if let Some(preset) = self.library.presets.get(&name).cloned() {
                let r = &mut self.forms.rename;
                (r.rows, r.pattern, r.keep, r.chosen) = (rows_of(&preset.pattern), preset.pattern, preset.keep, Some(name));
            }
        }
        if let Some(name) = save {
            let preset = Preset { pattern: self.forms.rename.pattern.clone(), keep: self.forms.rename.keep };
            (self.forms.rename.chosen, self.forms.rename.naming) = (Some(name.clone()), None);
            self.change_library(move |l| { l.presets.insert(name.clone(), preset.clone()); });
        }
        if let Some(name) = delete {
            self.forms.rename.chosen = None;
            self.change_library(move |l| { l.presets.remove(&name); });
        }
    }

    fn rename_sections(&mut self, ui: &mut Ui) {
        headed(ui, t("Presets"));
        self.rename_presets(ui);
        headed(ui, t("New names"));
        self.rename_rows(ui);
        headed(ui, t("Options"));
        ui.checkbox(&mut self.forms.rename.keep, t("Keep the original name in the photo"));
        ui.weak(t("Every photo is written again first, which can take minutes. A name kept earlier stays. Files that aren't photos don't keep theirs."));
        headed(ui, t("Preview"));
        let waits = self.reading_words().or_else(|| self.originals_wait().map(str::to_owned));
        // Photos that the date order couldn't place are numbered all the same, so they are said here.
        let dates = if self.waits_for_dates() { String::new() } else { self.date_order_words() };
        match self.shown_plan() {
            Err(e) => { ui.colored_label(color::REJECTED, e); }
            Ok(s) if s.is_empty() => { ui.weak(t("Select some files first.")); }
            Ok(s) => {
                first_few(ui, s.iter().map(|x| tr!("{from}  to  {to}", from = file_name(&x.from), to = file_name(&x.to)).into()));
                ui.add_space(6.0);
                if let Some(dates) = dates.strip_prefix(". ") { ui.weak(dates); }
                if s.iter().all(|x| x.from == x.to) { ui.weak(t("These files have this name already")); }
                if let Some(why) = waits { ui.weak(why); }
            }
        }
        let missing = self.forms.rename.preview.as_ref().map_or(0, |p| p.missing);
        if missing > 0 { ui.weak(tn("No original name was found for {n} file. Its current name is used", "No original name was found for {n} files. Their current name is used", missing)); }
    }

    fn rename_rows(&mut self, ui: &mut Ui) {
        let RenameBox { rows, start, pattern, .. } = &mut self.forms.rename;
        let (one, mut add, mut remove) = (rows.len() == 1, None, None);
        for (i, piece) in rows.iter_mut().enumerate() {
            ui.push_id(i, |ui| ui.horizontal(|ui| {
                row(ui, piece, start);
                if sign(ui, !one, "−", t("Remove this row")) { remove = Some(i) }
                if sign(ui, true, "+", t("Add a row")) { add = Some(i + 1) }
            }));
        }
        if let Some(i) = add { rows.insert(i, Piece::Text(String::new())) }
        if let Some(i) = remove { rows.remove(i); }
        *pattern = rename::text(rows);
    }

    /// The buttons at the right. The plan was made for the preview, which is drawn first.
    fn rename_buttons(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        // Only those whose name changes are counted.
        let files = match self.forms.rename.preview.as_ref().map(|p| &p.plan) { Some(Ok(steps)) => steps.iter().filter(|s| s.from != s.to).count(), _ => 0 };
        if files > 0 && self.reading_words().is_none() && self.originals_wait().is_none() && ui.button(tn("Rename {n} file", "Rename {n} files", files)).clicked() { acts.push(Act::Rename) }
        crate::dialogs::cancel(ui, acts);
    }
}

#[cfg(test)]
pub mod tests { thread_local! { /** How many previews were made. */ pub static PLANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; } }
