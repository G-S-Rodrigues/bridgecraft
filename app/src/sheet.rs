//! Tools > Contact sheet: the photos that are selected, or all that are shown, nine to a page of a
//! PDF with their names, saved beside them.
use crate::act::Act;
use crate::ahead;
use crate::app::{Bridge, Dialog};
use crate::cut_off;
use crate::moving::{Answer, Doing};
use crate::thumbs;
use crate::dialogs::cancel;
use crate::lang::{t, tn_spaced};
use crate::text::file_name;
use crate::theme::color;
use crate::tr;
use crate::widgets::first_few;
use bridgecraft_core::entry::{Entry, Kind};
use bridgecraft_core::sheet::{for_decoding, make, save, unchanged, Letters, Made, Wanted, SIDE};
use bridgecraft_core::{background, files, fsutil, memory};
use eframe::egui::{RichText, Ui};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

/// The name it is saved under, if that one is free.
const NAME: &str = "Contact sheet.pdf";

#[derive(Default)]
pub struct Sheets {
    /// Read when the dialog opens.
    letters: Option<Letters>,
    /// The photos whose names were last gone through, and how many have letters the font lacks.
    counted: Vec<PathBuf>,
    lacking: usize,
    /// A sheet that waits to hear about the photos it couldn't show, and the folder for it.
    asks: Option<(Made, PathBuf)>,
}

/// How the job ended, if it did not fail.
pub enum Sheet { Saved { path: PathBuf, photos: usize }, /** Some photos can't be shown: without them? */ Asks(Made) }

/// Once saving has begun it is finished.
fn save_sheet(made: Made, folder: &Path, stop: &AtomicBool) -> Result<Sheet, String> {
    if stop.load(SeqCst) { return Err(t("Stopped. No contact sheet was saved").into()) }
    match save(&made.pdf, folder) {
        Ok(path) => Ok(Sheet::Saved { path, photos: made.photos }),
        Err(why) => Err(tr!("No contact sheet was saved: {why}", why)),
    }
}

/// Arial as Windows has it, or else our own font.
fn font() -> Letters {
    crate::fonts::folders().iter().find_map(|f| files::read(&f.join("arial.ttf"), files::LARGEST).ok().and_then(Letters::new))
        .or_else(|| Letters::new(include_bytes!("../assets/FamiljenGrotesk.ttf").to_vec())).expect("our own font can be read")
}

impl Bridge {
    pub fn ask_sheet(&mut self) {
        self.sheet = Sheets { letters: Some(font()), ..Default::default() };
        self.message.clear();
        self.forms.dialog = Dialog::Sheet;
    }

    /// The photos that are selected, or all that are shown if nothing is, in the order shown.
    pub fn sheet_photos(&self) -> Vec<&Entry> {
        let picked = self.files.selection().next().is_some();
        (0..self.files.shown.len()).filter_map(|i| self.files.at(i)).filter(|e| e.kind.is_photo() && (!picked || self.files.selected.contains(&e.path))).collect()
    }

    /// Why the sheet can't be made yet: it must not miss a photo that is still on its way.
    pub fn sheet_waits(&self) -> Option<String> {
        self.reading_words()
            // Hidden photos aren't in the list.
            .or_else(|| self.cut_off_here().map(|c| cut_off::words(c).into()))
            .or_else(|| self.open.stopped.then(|| t("Not all folders were read. Refresh reads them").into()))
            // A Refresh, or a filter that hasn't taken in the last stars.
            .or_else(|| (self.files.owes_dates() || self.refilter.waiting().is_some()).then(|| t("Files are being read again. Try again in a moment, or refresh if it stays so").into()))
    }

    /// Asked again on the press, in the frame that showed the count.
    pub fn make_sheet(&mut self) { self.make_sheet_with(|p| thumbs::needs(p, SIDE), background::many()) }

    /// Starts the job, in which `needs` says how much memory reading a photo takes.
    pub(crate) fn make_sheet_with(&mut self, needs: impl Fn(&Path) -> u64 + Send + Sync + 'static, workers: usize) {
        if self.still_saving() { return }
        if let Some(why) = self.sheet_waits() { self.message = why; return }
        let photos: Vec<PathBuf> = self.sheet_photos().iter().map(|e| e.path.clone()).collect();
        let Some(folder) = photos.first().and_then(|p| self.sheet_folder(p)) else { return };
        let letters = self.sheet.letters.take().unwrap_or_else(font);
        let share = ahead::decoding(self.thumbs.memory);
        self.forms.dialog = Dialog::None;
        self.set_off(folder.clone(), photos.len(), Doing::Sheet, move |count, stop| {
            // This comes on top of the photos kept ready and of the window's own reading.
            let memory = for_decoding(share, memory::free(), photos.len());
            let made = make(Wanted { photos, folder: folder.clone(), letters, workers, memory }, needs, count, stop);
            Answer::Sheet(made.and_then(|made| if made.left_out.is_empty() { save_sheet(made, &folder, stop) } else { Ok(Sheet::Asks(made)) }))
        });
    }

    pub fn after_sheet(&mut self, folder: PathBuf, ended: Result<Sheet, String>) {
        match ended {
            Ok(Sheet::Saved { path, photos }) => {
                let (pages, name) = (photos.div_ceil(9), file_name(&path));
                self.message = tr!("Saved {photos} on {pages} in “{name}”", photos = tn_spaced("{n} photo", "{n} photos", photos), pages = tn_spaced("{n} page", "{n} pages", pages), name);
            }
            Ok(Sheet::Asks(made)) => {
                self.sheet.asks = Some((made, folder));
                self.ask_about_gaps();
            }
            Err(why) => self.message = why,
        }
    }

    /// Asks about the photos that couldn't be shown, once no other dialog is open.
    pub fn ask_about_gaps(&mut self) {
        if self.sheet.asks.is_some() && self.forms.dialog == Dialog::None { self.forms.dialog = Dialog::SheetGaps }
    }

    /// Closing the question drops the sheet.
    pub fn leave_gaps(&mut self) {
        if self.forms.dialog == Dialog::SheetGaps { self.sheet.asks = None }
    }

    pub fn sheet_without_them(&mut self) {
        if self.still_saving() { return }
        let Some((made, folder)) = self.sheet.asks.take() else { return };
        self.forms.dialog = Dialog::None;
        // Hundreds of MB aren't written in the window's thread.
        let photos = made.photos;
        self.set_off(folder.clone(), photos, Doing::Sheet, move |count, stop| {
            count.store(photos, SeqCst);
            // Photos could be renamed while the question was open.
            Answer::Sheet(unchanged(&made.was).and_then(|_| save_sheet(made, &folder, stop)))
        });
    }

    pub fn gaps_box(&self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let Some((made, _)) = &self.sheet.asks else { return };
        ui.label(tn_spaced("{n} photo can't be shown", "{n} photos can't be shown", made.left_out.len()));
        first_few(ui, made.left_out.iter().map(|p| RichText::new(file_name(p))));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if made.photos > 0 && ui.button(t("Save without them")).clicked() { acts.push(Act::SheetWithoutThem) }
            cancel(ui, acts);
        });
        if !self.message.is_empty() { ui.colored_label(color::REJECTED, &self.message); }
    }

    pub fn sheet_box(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let picked = self.files.selection().next().is_some();
        let meant = (0..self.files.shown.len()).filter_map(|i| self.files.at(i)).filter(|e| !picked || self.files.selected.contains(&e.path));
        let others = meant.filter(|e| !e.kind.is_photo() && e.kind != Kind::Folder).count();
        let photos: Vec<PathBuf> = self.sheet_photos().iter().map(|e| e.path.clone()).collect();
        let n = photos.len();
        // Looking up every letter of every name is left for when the photos change.
        if photos != self.sheet.counted {
            let name = |p: &PathBuf| p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            self.sheet.lacking = self.sheet.letters.as_ref().map_or(0, |l| photos.iter().filter(|p| l.lacks(&name(p))).count());
            self.sheet.counted.clone_from(&photos);
        }
        let pages = n.div_ceil(9);
        ui.label(tr!("{photos} on {pages}", photos = tn_spaced("{n} photo", "{n} photos", n), pages = tn_spaced("{n} page", "{n} pages", pages)));
        let here = self.files.entries.iter().filter(|e| e.kind.is_photo()).count();
        if here > n { ui.label(tn_spaced("This place has {n} photo. The others aren't selected or aren't shown.", "This place has {n} photos. The others aren't selected or aren't shown.", here)); }
        if self.sheet.lacking > 0 { ui.label(tn_spaced("{n} name has letters that will be shown as boxes", "{n} names have letters that will be shown as boxes", self.sheet.lacking)); }
        if others > 0 { ui.label(tn_spaced("{n} file that isn't a photo is left out", "{n} files that aren't photos are left out", others)); }
        if self.open.inside && self.open.closed > 0 { ui.label(tn_spaced("{n} folder couldn't be opened, so its photos aren't in it", "{n} folders couldn't be opened, so their photos aren't in it", self.open.closed)); }
        if let Some(folder) = photos.first().and_then(|p| self.sheet_folder(p)) {
            let folder = fsutil::shown(&file_name(&folder));
            ui.weak(tr!("It is saved in “{folder}” as “{name}”", folder, name = NAME));
        }
        ui.add_space(6.0);
        let waits = self.sheet_waits();
        if let Some(why) = &waits { ui.colored_label(color::GOLD, why); }
        ui.horizontal(|ui| {
            if n > 0 && waits.is_none() && ui.button(t("Save contact sheet")).clicked() { acts.push(Act::MakeSheet) }
            cancel(ui, acts);
        });
        if !self.message.is_empty() { ui.colored_label(color::REJECTED, &self.message); }
    }

    /// The open folder, also with subfolders shown. In a collection, the first photo's folder.
    fn sheet_folder(&self, first: &Path) -> Option<PathBuf> {
        match &self.history.place {
            bridgecraft_core::library::Place::Folder(p) => Some(p.clone()),
            _ => first.parent().map(Into::into),
        }
    }
}
