//! Tools > Contact sheet: the photos that are selected, or all that are shown, nine to a page of a
//! PDF with their names, saved beside them.
use crate::act::Act;
use crate::app::{Bridge, Dialog};
use crate::dialogs::cancel;
use crate::lang::{t, tn_spaced};
use crate::text::file_name;
use crate::theme::color;
use crate::tr;
use bridgecraft_core::entry::{Entry, Kind};
use bridgecraft_core::sheet::Letters;
use bridgecraft_core::{files, fsutil};
use eframe::egui::Ui;
use std::path::{Path, PathBuf};

/// The name it is saved under, if that one is free.
const NAME: &str = "Contact sheet.pdf";

#[derive(Default)]
pub struct Sheets {
    /// Read when the dialog opens.
    letters: Option<Letters>,
    /// The photos whose names were last gone through, and how many have letters the font lacks.
    counted: Vec<PathBuf>,
    lacking: usize,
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
            .or_else(|| self.open.stopped.then(|| t("Not all folders were read. Refresh reads them").into()))
            // A Refresh, or a filter that hasn't taken in the last stars.
            .or_else(|| (self.files.owes_dates() || self.refilter.waiting().is_some()).then(|| t("Files are being read again. Try again in a moment, or refresh if it stays so").into()))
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
            if n > 0 && waits.is_none() && ui.button(t("Save contact sheet")).clicked() {}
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
