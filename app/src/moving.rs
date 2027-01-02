//! Taking the selected files to another folder: dragged onto it in the sidebar, or picked in a
//! small window. It happens in the background, since they can be large and on another disk.
use crate::act::Act;
use crate::app::{Bridge, Dialog};
use crate::dialogs::cancel;
use crate::lang::{fill, t, tn};
use crate::renaming::{Named, Problem};
use crate::sheet::Sheet;
use crate::tr;
use crate::opening::away;
use crate::trash::Cleared;
use bridgecraft_core::library::Place;
use crate::text::file_name;
use crate::theme::color;
use crate::widgets::{first_few, wide_row};
use bridgecraft_core::moving::{self, Done, Plan};
use bridgecraft_core::{background, disk, fsutil::name_of, rename};
use eframe::egui::{self, Align2, FontId, Id, LayerId, Order, Response, RichText, Stroke, StrokeKind, Ui};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

/// What the thread came back with.
pub(crate) enum Answer { /** Names are taken: what now? */ Asks(Plan), Did(Done), /** The rejects of a folder are in the trash. */ Cleared(Cleared), /** Original names are written, or not all of them. */ Named(Named), /** How the contact sheet ended. */ Sheet(Result<Sheet, String>) }
/// What the thread is at, for the words about it.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Doing { Move, Back, Copy, /** Ctrl+V of what was copied, or cut. */ PasteCopy, PasteCut, /** Writing the original names, before a rename. */ Names, /** A contact sheet, which moves nothing but reads every photo. */ Sheet }
impl Doing {
    fn copies(self) -> bool { matches!(self, Doing::Copy | Doing::PasteCopy) }
    fn pastes(self) -> bool { matches!(self, Doing::PasteCopy | Doing::PasteCut) }
}
struct Going { to: PathBuf, total: usize, doing: Doing, count: Arc<AtomicUsize>, stop: Arc<AtomicBool>, answer: Receiver<Answer>, /** What was selected when it was asked for, and nothing once something was refused because the job runs. */ chosen: Option<HashSet<PathBuf>>, /** Someone tried to close the window since it began. */ was_closing: bool }

#[derive(Default)]
pub struct Moving {
    going: Option<Going>,
    /// Waits for an answer about names that are taken: where to, and what was being done.
    asked: Option<(Plan, PathBuf, Doing, Option<HashSet<PathBuf>>)>,
    /// The next thread waits until this is dropped, so that a test can act while it runs.
    #[cfg(test)]
    pub(crate) gate: Option<Receiver<()>>,
}

impl Moving {
    pub fn is_busy(&self) -> bool { self.going.is_some() }
    /// A key or a button that has to wait was meant for what is selected now, so that stays.
    pub fn refused(&mut self) { if let Some(g) = &mut self.going { g.chosen = None } }
    /// Whether the original names are being written.
    pub fn writes_names(&self) -> bool { self.going.as_ref().is_some_and(|g| g.doing == Doing::Names) }
    fn doing(&self) -> Option<Doing> { self.going.as_ref().map(|g| g.doing) }
    /// Why something else can't be done now.
    pub fn busy_words(&self) -> &'static str {
        match self.doing() {
            Some(Doing::Names) => t("Original names are still being written. Try again in a moment."),
            Some(Doing::Sheet) => t("The contact sheet is still being made. Try again in a moment."),
            _ => t("Files are still being moved. Try again in a moment."),
        }
    }
    /// What the button that stops it says.
    pub fn stop_words(&self) -> &'static str {
        match self.doing() { Some(Doing::Names) => t("Stop writing original names"), Some(Doing::Sheet) => t("Stop the contact sheet"), _ => t("Stop moving files") }
    }
    /// Whether closing the window has to wait. Only once for each move: who closes it again means it,
    /// and from then on it stops.
    pub fn holds_closing(&mut self) -> bool {
        let Some(g) = &mut self.going else { return false };
        let held = !std::mem::replace(&mut g.was_closing, true);
        if !held { g.stop.store(true, SeqCst) }
        held
    }
    pub fn stop(&self) { if let Some(g) = &self.going { g.stop.store(true, SeqCst) } }
    pub fn text(&self) -> Option<String> {
        let g = self.going.as_ref()?;
        if g.stop.load(SeqCst) { return Some(t("Stopping after this file…").into()) }
        // The sheet counts what is done, the others the file they are at.
        if g.doing == Doing::Sheet { return Some(fill(&tn("Contact sheet: {done} of {n} photo", "Contact sheet: {done} of {n} photos", g.total), &[("done", &g.count.load(SeqCst).to_string())])) }
        let (done, all) = ((g.count.load(SeqCst) + 1).min(g.total), g.total);
        Some(match g.doing {
            Doing::Copy | Doing::PasteCopy => tr!("Copying {done} of {all}…", done, all),
            Doing::Names => tr!("Writing original names, {done} of {all}…", done, all),
            Doing::Move | Doing::PasteCut | Doing::Back | Doing::Sheet => tr!("Moving {done} of {all}…", done, all),
        })
    }
}

impl Bridge {
    pub fn move_files(&mut self, to: PathBuf, copy: bool) {
        let files = self.files.selected_files();
        if files.is_empty() || self.at_computer() || self.still_saving() { return }
        self.send(files, to, if copy { Doing::Copy } else { Doing::Move });
    }

    /// Moves or copies these to `to`, and asks first about names that are taken.
    pub(crate) fn send(&mut self, files: Vec<PathBuf>, to: PathBuf, doing: Doing) {
        self.forms.dialog = Dialog::None;
        let to_bin = self.to_bin;
        self.set_off(to.clone(), files.len(), doing, move |count, stop| {
            if !disk::is_dir(&to) { return Answer::Did(Done { problems: vec![tr!("{name}: that folder isn't there", name = name_of(&to))], ..Default::default() }) }
            let plan = moving::plan(&files, &to);
            if plan.taken().is_empty() { Answer::Did(carry(plan, doing, false, to_bin, count, stop)) } else { Answer::Asks(plan) }
        });
    }

    pub fn move_on(&mut self, skip: bool) {
        let Some((plan, to, doing, chosen)) = self.moving.asked.take() else { return };
        self.forms.dialog = Dialog::None;
        if self.still_saving() { return }
        let to_bin = self.to_bin;
        self.set_off(to, plan.files(), doing, move |count, stop| Answer::Did(carry(plan, doing, skip, to_bin, count, stop)));
        // The one of the key press, not of the answer about the names.
        if let Some(g) = &mut self.moving.going { g.chosen = chosen }
    }

    pub fn move_back(&mut self) {
        if self.still_saving() { return }
        let steps = self.taking_back.undo.clone();
        let to = steps.first().and_then(|s| s.to.parent()).map(Path::to_path_buf).unwrap_or_default();
        let to_bin = self.to_bin;
        self.set_off(to, steps.len(), Doing::Back, move |count, stop| Answer::Did(carry(moving::plan_back(&steps), Doing::Back, false, to_bin, count, stop)));
    }

    pub(crate) fn set_off(&mut self, to: PathBuf, total: usize, doing: Doing, work: impl FnOnce(&AtomicUsize, &AtomicBool) -> Answer + Send + 'static) {
        let (count, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let (n, halt) = (count.clone(), stop.clone());
        self.message.clear();
        #[cfg(test)]
        let gate = self.moving.gate.take();
        let answer = away(&self.ctx, move || {
            #[cfg(test)]
            if let Some(g) = gate { let _ = g.recv(); }
            work(&n, &halt)
        });
        self.moving.going = Some(Going { to, total, doing, count, stop, answer, chosen: Some(self.files.selected.clone()), was_closing: false });
        self.take_moved(self.patience.files);
    }

    /// A copy that goes on until it is stopped. A real one of small files could be done before.
    #[cfg(test)]
    pub fn copy_until_stopped(&mut self, to: PathBuf) {
        self.set_off(to, 2, Doing::Copy, |_, stop| {
            while !stop.load(SeqCst) { std::thread::sleep(Duration::from_millis(1)) }
            Answer::Did(Done::default())
        });
    }

    /// Takes in how it went, if it is done within `wait`.
    pub fn take_moved(&mut self, wait: Duration) {
        /// So that the count on screen keeps up.
        const AGAIN: Duration = Duration::from_millis(200);
        let Some(g) = &self.moving.going else { return };
        let answer = match background::wait(&g.answer, wait) {
            Err(RecvTimeoutError::Timeout) => return self.ctx.request_repaint_after(AGAIN),
            Err(RecvTimeoutError::Disconnected) if g.doing == Doing::Names => Answer::Named(Named { problem: Some(Problem::Lost), ..Default::default() }),
            Err(RecvTimeoutError::Disconnected) if g.doing == Doing::Sheet => Answer::Sheet(Err(t("No contact sheet was saved").into())),
            Err(RecvTimeoutError::Disconnected) => Answer::Did(Done { problems: vec![t("BridgeCraft stopped halfway. Look in both folders to see what is where").into()], ..Default::default() }),
            Ok(a) => a,
        };
        let Some(g) = self.moving.going.take() else { return };
        match answer {
            Answer::Asks(plan) => { self.moving.asked = Some((plan, g.to, g.doing, g.chosen)); self.forms.dialog = Dialog::Taken }
            Answer::Did(done) => self.after_moving(&g, done),
            Answer::Cleared(done) => self.after_clearing_rejects(done),
            Answer::Named(named) => self.after_names(named, g.stop.load(SeqCst)),
            Answer::Sheet(ended) => self.after_sheet(g.to, ended),
        }
    }

    /// The app is about to go. The file that is on its way gets a moment to arrive.
    pub fn leave_moving(&mut self) {
        const MOMENT: Duration = Duration::from_secs(3);
        self.moving.stop();
        self.take_moved(MOMENT);
    }

    fn after_moving(&mut self, g: &Going, done: Done) {
        let mut order = None;
        if !done.moved.is_empty() {
            let steps = done.moved.clone();
            self.clip.follow(&steps);
            let left = self.forget(&steps.iter().map(|s| s.from.clone()).collect::<Vec<_>>()).unwrap_or_else(|e| { order = Some(e); vec![] });
            if g.doing == Doing::Back { order = self.taking_back.came_back(&steps).err().or(order) } else { self.taking_back.remember(rename::undo(&steps), left) }
            self.change_library(move |l| l.follow(&steps));
        }
        // Those that came back are what one wants to see.
        if g.doing == Doing::Back && self.may_select(g) && !matches!(&self.history.place, Place::Folder(p) if *p != g.to) {
            self.files.selected = done.moved.iter().map(|s| s.to.clone()).collect()
        }
        if g.doing.pastes() { self.after_pasting(g, &done) }
        self.load_again();
        self.sidebar.wilt();
        self.message = said(&name_of(&g.to), g.doing, &done);
        self.say_order(order);
        // While reviewing, carry on with the next picture, as after a Delete.
        self.keep_reviewing();
    }

    /// A paste or an undo can take minutes. What was chosen meanwhile stays, and a question that is
    /// open by then goes by what is selected.
    fn may_select(&self, g: &Going) -> bool { g.chosen.as_ref() == Some(&self.files.selected) && self.forms.dialog == Dialog::None && !self.review }

    fn after_pasting(&mut self, g: &Going, done: &Done) {
        if done.moved.is_empty() && done.copies.is_empty() { return }
        // Nothing to take back, and Ctrl+Z mustn't take back something from long before.
        if done.moved.is_empty() { self.taking_back.remember(vec![], vec![]) }
        // A cut is pasted once. What didn't go stays where it is.
        if g.doing == Doing::PasteCut { self.clip.let_go() }
        if !matches!(&self.history.place, Place::Folder(p) if *p == g.to) || !self.may_select(g) { return }
        self.files.selected = done.moved.iter().map(|s| &s.to).chain(&done.copies).cloned().collect();
    }

    /// In the sidebar: marks the folder that files are held over.
    pub fn drop_here(&mut self, ui: &Ui, row: &Response, p: &Path) {
        if self.look.drag.is_none() || self.moving.is_busy() { return }
        let over = ui.input(|i| i.pointer.latest_pos()).is_some_and(|at| row.rect.contains(at) && ui.clip_rect().contains(at));
        // They are there already.
        if !over || self.files.selection().all(|e| e.path.parent() == Some(p)) { return }
        ui.painter().rect_stroke(row.rect, 4.0, Stroke::new(2.0, color::GOLD), StrokeKind::Inside);
        self.look.drag_to = Some(p.into());
    }

    /// Beside the pointer: what letting go would do.
    pub fn say_drag(&self, ui: &Ui, to: &Path) {
        let (at, copy) = ui.input(|i| (i.pointer.latest_pos(), i.modifiers.alt));
        let Some(at) = at else { return };
        ui.ctx().set_cursor_icon(if copy { egui::CursorIcon::Copy } else { egui::CursorIcon::Grabbing });
        let over = ui.ctx().layer_painter(LayerId::new(Order::Tooltip, Id::unique("dragged files")));
        let n = self.files.selected_files().len();
        let words = if copy { tn("Copy {n} file to {folder}", "Copy {n} files to {folder}", n) } else { tn("Move {n} file to {folder}", "Move {n} files to {folder}", n) };
        let words = fill(&words, &[("folder", &name_of(to))]);
        let g = over.layout_no_wrap(words, FontId::proportional(13.0), color::TEXT);
        let r = Align2::LEFT_TOP.anchor_size(at + egui::vec2(16.0, 12.0), g.size()).expand2(egui::vec2(8.0, 5.0));
        over.rect(r, 4.0, color::SURFACE, Stroke::new(1.0, color::GOLD), StrokeKind::Inside);
        over.galley(r.min + egui::vec2(8.0, 5.0), g, color::TEXT);
    }

    pub fn move_box(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        const LISTED: usize = 8;
        ui.label(tn("Where should {n} file go?", "Where should {n} files go?", self.files.selected_files().len()));
        let line = ui.add(egui::TextEdit::singleline(&mut self.forms.move_to).hint_text(t("A folder, such as ~/Pictures/Rome")).desired_width(f32::INFINITY));
        // Before it gets the keyboard back, which would hide that Enter was pressed.
        let enter = line.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.memory(|m| m.focused().is_none()) { line.request_focus() }
        ui.add_space(4.0);
        let here = match &self.history.place { bridgecraft_core::library::Place::Folder(p) => p.clone(), _ => PathBuf::new() };
        let mut known: Vec<PathBuf> = vec![];
        for p in self.library.favorites.iter().chain(&self.library.recent).chain(self.sidebar.standard.iter().map(|s| &s.1)) { if *p != here && !known.contains(p) && known.len() < LISTED { known.push(p.clone()) } }
        for p in known {
            let path = p.display().to_string();
            // Two folders can have one name, so what is around it is said too.
            let around = p.parent().map(file_name).unwrap_or_default();
            if wide_row(ui, (crate::draw::Icon::Folder, None), &file_name(&p), &around, self.forms.move_to == path).on_hover_text(&path).clicked() { self.forms.move_to = path }
        }
        ui.add_space(4.0);
        let to = typed_path(&self.forms.move_to, &self.home);
        ui.weak(t("Tags go along. To another disk, files are copied and stay here too."));
        ui.horizontal(|ui| {
            let mut pick = |ui: &mut Ui, name: &str, copy: bool| if ui.add_enabled(to.is_some(), egui::Button::new(name)).clicked() || (enter && !copy) { if let Some(to) = &to { acts.push(Act::MoveFiles(to.clone(), copy)) } };
            pick(ui, t("Move"), false);
            pick(ui, t("Copy"), true);
            cancel(ui, acts);
        });
        if !self.message.is_empty() { ui.colored_label(color::REJECTED, &self.message); }
    }

    pub fn taken_box(&self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let Some((plan, to, doing, _)) = &self.moving.asked else { return };
        let taken = plan.taken();
        let others = plan.files() - taken.len();
        let one = taken.len() == 1;
        ui.label(fill(&tn("{n} name is already taken in {folder}:", "{n} names are already taken in {folder}:", taken.len()), &[("folder", &name_of(to))]));
        first_few(ui, taken.iter().map(|s| RichText::new(tr!("{from} would become {to}", from = file_name(&s.from), to = file_name(&s.to))).weak()));
        ui.weak(t("Nothing is replaced either way."));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if ui.button(t("Keep both")).clicked() { acts.push(Act::MoveOn(false)) }
            // Pasted files would arrive "here", so those that don't go stay where they are.
            let leave = match (doing.pastes(), one) {
                (false, true) => t("Leave that one here"), (false, false) => t("Leave those here"),
                (true, true) => t("Leave that one where it is"), (true, false) => t("Leave those where they are"),
            };
            if others > 0 && ui.button(leave).clicked() { acts.push(Act::MoveOn(true)) }
            cancel(ui, acts);
        });
    }
}

/// A cut that is pasted, and one that is taken back, also move between disks: what was copied goes to
/// the Recycle Bin. Everything else is as `carry_out` has it.
fn carry(plan: Plan, doing: Doing, skip_taken: bool, to_bin: fn(&[PathBuf]) -> Result<(), String>, count: &AtomicUsize, stop: &AtomicBool) -> Done {
    if matches!(doing, Doing::PasteCut | Doing::Back) { moving::cut_out(plan, skip_taken, to_bin, count, stop) }
    else { moving::carry_out(plan, doing.copies(), skip_taken, count, stop) }
}

/// A whole path, or one from the home folder.
fn typed_path(text: &str, home: &Path) -> Option<PathBuf> {
    let text = text.trim();
    if text == "~" { return Some(home.into()) }
    let p = match text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) { Some(rest) => home.join(rest), None => PathBuf::from(text) };
    p.is_absolute().then_some(p)
}

fn said(to: &str, doing: Doing, d: &Done) -> String {
    let (back, mut all) = (doing == Doing::Back, vec![]);
    let into = |words: String| fill(&words, &[("folder", to)]);
    if !d.moved.is_empty() { all.push(if back { tn("Moved {n} file back", "Moved {n} files back", d.moved.len()) } else { into(tn("Moved {n} file to {folder}", "Moved {n} files to {folder}", d.moved.len())) }) }
    if d.copied > 0 { all.push(into(tn("Copied {n} file to {folder}", "Copied {n} files to {folder}", d.copied))) }
    if d.copied > 0 && doing == Doing::PasteCut { all.push(tn("The {n} copied file also stays where it was, on the other disk", "The {n} copied files also stay where they were, on the other disk", d.copied)) }
    if d.skipped > 0 { all.push(if doing.pastes() { tn("Left {n} file where it was", "Left {n} files where they were", d.skipped) } else { tn("Left {n} file here", "Left {n} files here", d.skipped) }) }
    if d.stopped { all.push(t("Stopped before the rest").into()) }
    if let Some(p) = d.problems.first() {
        let more = d.problems.len() - 1;
        all.push(if more == 0 { tr!("Couldn't move {why}", why = p) } else { fill(&tn("Couldn't move {why}, and {n} more", "Couldn't move {why}, and {n} more", more), &[("why", p)]) });
    }
    if all.is_empty() { all.push(t("These files are in that folder already").into()) }
    all.join(". ")
}
