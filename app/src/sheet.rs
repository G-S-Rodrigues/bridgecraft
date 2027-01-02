//! Tools > Contact sheet: the photos that are selected, or all that are shown, nine to a page of a
//! PDF with their names, saved beside them. Before that, the window shows the pages.
use crate::act::Act;
use crate::ahead;
use crate::app::{Bridge, Dialog};
use crate::cut_off;
use crate::moving::{Answer, Doing};
use crate::thumbs::{self, Pic};
use crate::dialogs::cancel;
use crate::lang::{t, tn_spaced};
use crate::text::file_name;
use crate::theme::color;
use crate::tr;
use crate::widgets::{block, first_few};
use bridgecraft_core::entry::{Entry, Kind};
use bridgecraft_core::sheet::{fitted, for_decoding, make, places, save, unchanged, Letters, Made, Wanted, PAGE, PER_PAGE, SIDE, SIZE};
use bridgecraft_core::{background, files, fsutil, memory};
use eframe::egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
use eframe::egui::{self, pos2, vec2, Align, Button, Color32, FontData, FontDefinitions, FontFamily, FontId, Key, Label, Margin, Rect, RichText, TextureHandle, TextureId, Ui};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

/// The name it is saved under, if that one is free.
const NAME: &str = "Contact sheet.pdf";
/// How wide the column beside the page is.
const COLUMN: f32 = 280.0;
/// How far a touchpad goes for one page, in points.
const A_PAGE: f32 = 40.0;
/// What egui calls the font of the names, and the family that it is alone in.
const FONT: &str = "sheet";

#[derive(Default)]
pub struct Sheets {
    /// Read when the dialog opens.
    letters: Option<Letters>,
    /// The photos whose names were last gone through, and how many have letters the font lacks.
    counted: Vec<PathBuf>,
    lacking: usize,
    /// A sheet that waits to hear about the photos it couldn't show, and the folder for it.
    asks: Option<(Made, PathBuf)>,
    /// Photos were selected when the sheet was asked for.
    picked: bool,
    /// The pages have been drawn, so there is something to let go of once they are left.
    pub open: bool,
    /// The page in sight, from 0.
    page: usize,
    /// How far a touchpad has gone towards the next page.
    wheel: f32,
    /// The photos of the page in sight, and each name as the PDF has it, with where it starts.
    lines: (Vec<PathBuf>, Vec<(String, [f32; 2])>),
    /// The photos whose pictures are held on to.
    kept: Vec<PathBuf>,
}

impl Sheets {
    pub fn pick_none(&mut self) { self.picked = false }

    /// Whether it holds anything that only the preview needs.
    #[cfg(test)]
    pub fn holds_something(&self) -> bool { self.letters.is_some() || !self.counted.is_empty() || !self.lines.0.is_empty() || !self.kept.is_empty() }
}

/// How the job ended, if it did not fail.
pub enum Sheet { Saved { path: PathBuf, photos: usize }, /** Some photos can't be shown: without them? */ Asks(Made) }

/// The keys and the wheel that turn the pages.
fn turn(sheet: &mut Sheets, ctx: &egui::Context, pages: usize) {
    let last = pages - 1;
    let mut page = sheet.page.min(last);
    ctx.input(|i| for e in &i.events {
        match e {
            egui::Event::Key { key, pressed: true, modifiers, .. } if modifiers.is_none() => page = match key {
                Key::ArrowRight | Key::ArrowDown | Key::PageDown => (page + 1).min(last),
                Key::ArrowLeft | Key::ArrowUp | Key::PageUp => page.saturating_sub(1),
                Key::Home => 0,
                Key::End => last,
                _ => page,
            },
            // With Ctrl the wheel makes things larger, which is not asked for here.
            egui::Event::MouseWheel { unit, delta, modifiers, .. } if !modifiers.ctrl && !modifiers.command => {
                // A notch of a mouse is one page. A touchpad sends points, many for one move.
                let (gone, most) = if *unit == egui::MouseWheelUnit::Point { (delta.y, 1.0) } else { (delta.y * A_PAGE, f32::INFINITY) };
                sheet.wheel += gone;
                let pages = (sheet.wheel / A_PAGE).trunc().clamp(-most, most);
                if pages != 0.0 { sheet.wheel = if most == 1.0 { 0.0 } else { sheet.wheel - pages * A_PAGE } }
                page = page.saturating_add_signed(-pages as isize).min(last);
            }
            _ => {}
        }
    });
    sheet.page = page;
}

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
        self.sheet = Sheets { letters: Some(font()), picked: self.files.selection().next().is_some(), ..Default::default() };
        self.message.clear();
        self.forms.dialog = Dialog::Sheet;
    }

    /// Whether only selected photos are meant. A preview that was opened on a selection keeps to it, also
    /// once nothing of it is left: never all photos instead.
    fn only_selected(&self) -> bool { self.files.selection().next().is_some() || self.forms.dialog == Dialog::Sheet && self.sheet.picked }

    /// The photos that are selected, or all that are shown if nothing is, in the order shown.
    pub fn sheet_photos(&self) -> Vec<&Entry> {
        let picked = self.only_selected();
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
                let (pages, name) = (photos.div_ceil(PER_PAGE), file_name(&path));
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

    /// The whole window while the sheet is looked at: one page, and beside it what is said about it.
    pub fn sheet_screen(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.sheet.open = true;
        let column = egui::Panel::right("sheet_column").frame(block(Margin::same(8))).exact_size(COLUMN).resizable(false).show_separator_line(false);
        column.show(ui, |ui| self.sheet_box(ui, acts));
        egui::CentralPanel::default().frame(block(Margin::same(8))).show(ui, |ui| self.sheet_pages(ui));
    }

    /// Lets go of what only the pages need. A sheet that waits for an answer stays.
    pub fn leave_sheet(&mut self) {
        self.thumbs.keep_sheet(&[]);
        self.sheet = Sheets { asks: self.sheet.asks.take(), ..Default::default() };
    }

    fn sheet_pages(&mut self, ui: &mut Ui) {
        // Nothing is loaded before all files are read. The column says why.
        let photos: Vec<(PathBuf, bool)> = match self.sheet_waits() {
            Some(_) => vec![],
            None => self.sheet_photos().iter().map(|e| (e.path.clone(), e.online_only)).collect(),
        };
        let pages = photos.len().div_ceil(PER_PAGE);
        if pages == 0 { return }
        turn(&mut self.sheet, ui.ctx(), pages);
        let all = ui.available_rect_before_wrap();
        let bar = Rect::from_min_max(pos2(all.min.x, all.max.y - 28.0), all.max);
        let middle = bar.center();
        let button = |ui: &mut Ui, on: bool, x: f32, sign: &str, says: &str| {
            ui.add_enabled_ui(on, |ui| ui.put(Rect::from_center_size(middle + vec2(x, 0.0), vec2(36.0, 24.0)), Button::new(sign)).on_hover_text(says).clicked()).inner
        };
        if button(ui, self.sheet.page > 0, -110.0, "<", t("Previous page")) { self.sheet.page -= 1 }
        if button(ui, self.sheet.page + 1 < pages, 110.0, ">", t("Next page")) { self.sheet.page += 1 }
        let page = self.sheet.page;
        ui.put(Rect::from_center_size(middle, vec2(170.0, 24.0)), Label::new(tr!("Page {n} of {all}", n = page + 1, all = pages)));

        let room = Rect::from_min_max(all.min, pos2(all.max.x, bar.min.y - 4.0));
        let scale = (room.width() / PAGE[0]).min(room.height() / PAGE[1]);
        let sheet = Rect::from_center_size(room.center(), vec2(PAGE[0], PAGE[1]) * scale);
        ui.painter().rect_filled(sheet, 0.0, Color32::WHITE);
        let of = |page: usize| &photos[(page * PER_PAGE).min(photos.len())..((page + 1) * PER_PAGE).min(photos.len())];
        self.hold_pictures(page.checked_sub(1).map_or(&[], of), of(page), of(page + 1));
        let there = self.draw_photos(ui, sheet, scale, of(page));
        self.draw_names(ui, sheet, scale, of(page));
        // Then the next page is on its way before it is turned to.
        if there {
            for (path, _) in of(page + 1).iter().filter(|p| !p.1) { self.thumbs.get(path, SIDE); }
        }
    }

    /// Keeps the pictures of this page and of those beside it, and drops all others, also from the line.
    fn hold_pictures(&mut self, before: &[(PathBuf, bool)], here: &[(PathBuf, bool)], next: &[(PathBuf, bool)]) {
        let all: Vec<PathBuf> = before.iter().chain(here).chain(next).map(|p| p.0.clone()).collect();
        if self.sheet.kept == all { return }
        // Of the pages beside it only what is there already: the line is for the page in sight.
        let keep: Vec<PathBuf> = all.iter().filter(|p| here.iter().any(|h| h.0 == **p) || self.thumbs.sheet_made(p)).cloned().collect();
        self.thumbs.keep_sheet(&keep);
        self.sheet.kept = all;
    }

    /// Whether every photo of the page has its picture, or never will.
    fn draw_photos(&mut self, ui: &Ui, sheet: Rect, scale: f32, photos: &[(PathBuf, bool)]) -> bool {
        let mut there = true;
        let of = |t: &TextureHandle| (t.id(), t.resolution().map(|n| n as u32));
        for (place, (path, online)) in places(photos.len()).iter().zip(photos) {
            let [x, y, w, h] = place.picture;
            let space = Rect::from_min_size(sheet.min + vec2(x, y) * scale, vec2(w, h) * scale);
            // One that is online only is never read, so nothing is downloaded.
            let (picture, failed): (Option<(TextureId, [u32; 2])>, bool) = if *online { (None, true) } else {
                match self.thumbs.get(path, SIDE) {
                    Pic::Ready(t) => (Some(of(t)), false),
                    Pic::Failed => (None, true),
                    // The grid's picture until the sheet's own is there.
                    _ => { there = false; (self.thumbs.ready(path).map(of), false) }
                }
            };
            if let Some((id, size)) = picture {
                let [x, y, w, h] = fitted(size, [space.width(), space.height()]);
                ui.painter().image(id, Rect::from_min_size(space.min + vec2(x, y), vec2(w, h)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
            }
            if failed {
                let gray = Color32::from_gray(110);
                let mut words = egui::text::LayoutJob::simple(t("Can't be shown. Photos after it move up").into(), FontId::proportional(12.0), gray, space.width());
                words.halign = Align::Center;
                let words = ui.painter().layout_job(words);
                ui.painter().galley(pos2(space.center().x, space.center().y - words.size().y / 2.0), words, gray);
            }
        }
        there
    }

    /// The names below the photos, in the PDF's own font, cut and placed as it has them.
    fn draw_names(&mut self, ui: &Ui, sheet: Rect, scale: f32, photos: &[(PathBuf, bool)]) {
        let Some(letters) = &self.sheet.letters else { return };
        let family = FontFamily::Name(FONT.into());
        // It is there from the frame after it was given.
        if !ui.ctx().fonts(|f| f.definitions().families.contains_key(&family)) {
            let into = || vec![InsertFontFamily { family: family.clone(), priority: FontPriority::Highest }];
            ui.ctx().add_font(FontInsert::new(FONT, FontData::from_owned(letters.font().to_vec()), into()));
            // The box that stands for a letter the font lacks, from egui's own fonts.
            if letters.lacks("□") {
                let lowest = vec![InsertFontFamily { family: family.clone(), priority: FontPriority::Lowest }];
                if let Some(data) = FontDefinitions::default().font_data.get("Hack") { ui.ctx().add_font(FontInsert::new("sheet-box", (**data).clone(), lowest)) }
            }
            ui.ctx().request_repaint();
            return;
        }
        if !self.sheet.lines.0.iter().eq(photos.iter().map(|p| &p.0)) {
            let line = |(n, (path, _)): (usize, &(PathBuf, bool))| {
                let (name, start) = letters.line(n, &path.file_stem().unwrap_or_default().to_string_lossy());
                // egui would show letters that the PDF doesn't have.
                (name.chars().map(|c| if letters.lacks(c.encode_utf8(&mut [0; 4])) { '□' } else { c }).collect(), start)
            };
            self.sheet.lines = (photos.iter().map(|p| p.0.clone()).collect(), photos.iter().enumerate().map(line).collect());
        }
        for (name, [x, y]) in &self.sheet.lines.1 {
            let words = ui.painter().layout_no_wrap(name.clone(), FontId::new(SIZE * scale, family.clone()), Color32::BLACK);
            // The line it stands on is where the PDF has it.
            let baseline = words.rows.first().and_then(|r| r.row.glyphs.first().map(|g| r.pos.y + g.pos.y)).unwrap_or(0.0);
            ui.painter().galley(sheet.min + vec2(*x, *y) * scale - vec2(0.0, baseline), words, Color32::BLACK);
        }
    }

    pub fn sheet_box(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let picked = self.only_selected();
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
        let pages = n.div_ceil(PER_PAGE);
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
            if ui.button(t("Back")).clicked() { acts.push(Act::Ask(Dialog::None)) }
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
