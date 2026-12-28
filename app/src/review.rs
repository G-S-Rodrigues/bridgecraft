//! One picture at a time, as large as the window.
use crate::act::Act;
use crate::app::Bridge;
use crate::commands::Command;
use crate::draw::{icon_button, Icon};
use crate::lang::{spaced, t};
use crate::text::{facet_text, label_name};
use crate::theme::{color, label_color};
use crate::tr;
use crate::views::{fit, rating_row, stand_in, told, GAP};
use crate::widgets::{middle, WHOLE};
use bridgecraft_core::entry::Kind;
use bridgecraft_core::filter::Facet;
use eframe::egui::scroll_area::ScrollBarVisibility;
use eframe::egui::{self, pos2, vec2, Color32, Rect, Sense, Ui, UiBuilder, Vec2};
use std::path::PathBuf;

/// The bar's height, a photo's place in it, and how much of that is the picture.
const BAR: f32 = 100.0;
const CELL: Vec2 = vec2(108.0, 90.0);
const PICTURE: f32 = 72.0;

/// The keys of the large view, three spaces apart.
pub fn hint() -> &'static str { t("Click zooms   Arrow keys move   1–5 stars   X reject   F bar   0 clears   6–9 labels") }

impl Bridge {
    pub fn review_screen(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        egui::Panel::bottom("review").show(ui, |ui| ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(t("Close")).clicked() { acts.push(Act::Review(false)) }
                let c = Command::PhotoBar;
                let name = c.shortcut().map_or_else(|| c.name(), |s| format!("{} ({})", c.name(), ui.ctx().format_shortcut(&s)));
                if icon_button(ui, Icon::Filmstrip, self.look.photo_bar, &name).clicked() { acts.push(c.act(self)) }
                // What is left, from the left. The number comes first and is never cut.
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| self.review_line(ui));
            });
        }));
        // The photos in the bar without a picture, the nearest first, and how many places wide the bar is.
        let (mut wanted, mut wide) = (vec![], 0);
        if self.look.photo_bar {
            egui::Panel::bottom("photo bar").exact_size(BAR).show_separator_line(false).show(ui, |ui| {
                wide = (ui.available_width() / (CELL.x + GAP)) as usize;
                wanted = self.photo_bar(ui, acts);
            });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            let area = ui.available_rect_before_wrap();
            if let Some(e) = self.files.current().cloned() { self.reviewed(ui, &e, area, acts) }
            self.ready_neighbours();
            // What is ahead in the bar is decoded once for both sizes, since an arrow key gets there.
            let ahead = self.shown_ahead(wide, &wanted);
            self.ready_further(&ahead);
        });
        // After the large ones are asked for, so that it asks for none of those.
        self.thumbs.fill_bar(&asked_for(wanted, cfg!(target_arch = "wasm32")));
    }

    /// Of the photos after the current one, no further than `wide` places: those the bar lacks (`wanted`),
    /// and those whose large picture it had decoded before, which are kept until passed. A RAW photo's small
    /// picture is another one inside the file, so it is left to the bar.
    fn shown_ahead(&self, wide: usize, wanted: &[PathBuf]) -> Vec<PathBuf> {
        let next = self.files.cursor + 1;
        (next..next + wide).filter_map(|at| self.files.at(at))
            .filter(|e| e.kind.is_photo() && e.kind != Kind::Raw && !e.online_only && e.drive.is_none())
            .filter(|e| wanted.contains(&e.path) || self.thumbs.has_large(&e.path))
            .map(|e| e.path.clone()).collect()
    }

    /// The row of small photos, which keeps the current one in the middle. Gives those that it has no
    /// picture of and would like.
    fn photo_bar(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) -> Vec<PathBuf> {
        let (full, cursor, all) = (ui.available_rect_before_wrap(), self.files.cursor, self.files.shown.len());
        let step = CELL.x + GAP;
        // Its stars are wanted first, before those of the photos to its left.
        if let Some(e) = self.files.current().cloned() { self.note_on_screen(&e) }
        // A row that fits stands in the middle.
        let long = (all as f32 * step - GAP).max(0.0);
        let room = full.shrink2(vec2(((full.width() - long) / 2.0).max(0.0), 0.0));
        // In between, the row stays where the wheel or a drag leaves it.
        let now = (cursor, all, full.width());
        let to = (self.film.centred != Some(now)).then(|| (cursor as f32 * step - (room.width() - CELL.x) / 2.0).clamp(0.0, (long - room.width()).max(0.0)));
        self.film.centred = Some(now);
        let (mut wanted, mut picked) = (vec![], None);
        let mut row = ui.new_child(UiBuilder::new().max_rect(room));
        self.slide(&mut row, "bar", CELL, to, ScrollBarVisibility::AlwaysHidden, |b, cell, at| b.bar_cell(cell, at, &mut wanted, &mut picked), |_, _| {});
        acts.extend(picked.map(Act::Pick));
        wanted.sort_by_key(|(at, _)| at.abs_diff(cursor));
        wanted.into_iter().map(|w| w.1).collect()
    }

    fn bar_cell(&mut self, ui: &mut Ui, at: usize, wanted: &mut Vec<(usize, PathBuf)>, picked: &mut Option<usize>) {
        let Some(e) = self.files.at(at).cloned() else { return };
        let tags = self.files.tags_to_show(&e.path);
        let on = self.files.selected.contains(&e.path);
        // Without the keyboard's focus, which would keep the arrow keys from moving on.
        let (r, resp) = ui.allocate_exact_size(CELL, Sense::CLICK);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, told(&e)));
        if resp.clicked() { *picked = Some(at) }
        self.note_on_screen(&e);
        let square = Rect::from_min_size(r.min, vec2(CELL.x, PICTURE));
        ui.painter().rect_filled(square, 6.0, color::SURFACE);
        let area = square.shrink(4.0);
        let painter = ui.painter_at(area);
        if e.online_only {
            self.picture_online(&painter, &e, area);
        } else if let Some(t) = self.thumbs.there(&e.path) {
            painter.image(t.id(), fit(t.resolution_vec2(), area), WHOLE, Color32::WHITE);
        } else if e.kind.is_photo() && e.drive.is_none() && !self.thumbs.failed(&e.path) {
            wanted.push((at, e.path.clone()));
        } else {
            let icon = self.thumbs.icon_there(&e);
            stand_in(&painter, &e, area, icon);
        }
        let marks = Rect::from_min_size(pos2(r.min.x + 6.0, square.max.y), vec2(CELL.x - 12.0, r.max.y - square.max.y));
        rating_row(ui, &e, &tags, false, marks, &mut vec![]);
        self.outline(ui, square, on, &resp);
    }

    /// The photo's place among those in view, such as "3 of 120".
    pub fn number_text(&self) -> Option<String> {
        self.files.photo_number().map(|(at, all)| tr!("{at} of {all}", at = spaced(at), all = spaced(all)))
    }

    /// What is said about the photo, the most important first, and the keys where there is room left.
    fn review_line(&mut self, ui: &mut Ui) {
        /// How wide the name is where there is room, and how narrow it may get.
        const NAME: (f32, f32) = (340.0, 80.0);
        let body = egui::TextStyle::Body.resolve(ui.style());
        let width = |ui: &Ui, text: &str| ui.painter().layout_no_wrap(text.to_owned(), body.clone(), color::TEXT).size().x;
        if let Some(number) = self.number_text() { ui.label(number); }
        if let Some(e) = self.files.current().cloned() {
            let tags = self.files.tags_of(&e.path);
            let rating = facet_text(Facet::Rating, &tags.rating.to_string());
            let label = label_color(&tags.label).map(|c| (c, label_name(&tags.label)));
            let gap = ui.spacing().item_spacing.x;
            let after = width(ui, &rating) + gap + label.as_ref().map_or(0.0, |l| width(ui, l.1) + gap);
            let room = (ui.available_width() - after - gap).clamp(NAME.1, NAME.0);
            ui.label(middle(ui, &e.name, 14.0, room)).on_hover_text(&e.name);
            ui.colored_label(color::GOLD, rating);
            if let Some((c, name)) = label { ui.colored_label(c, name); }
        }
        // No room for even a few letters, and they would be drawn over the button.
        const LEAST: f32 = 24.0;
        for said in [self.closeup.says.clone(), self.said().to_owned()] {
            if !said.is_empty() && ui.available_width() > LEAST { ui.add(egui::Label::new(egui::RichText::new(said).weak()).truncate()); }
        }
        let hint = hint();
        let shown = whole_parts(hint, |s| width(ui, s) <= ui.available_width() - ui.spacing().item_spacing.x);
        if !shown.is_empty() {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.weak(shown).on_hover_text(hint));
        }
    }
}

/// A browser decodes only a few at a time, so there the bar shows what is there already.
fn asked_for(wanted: Vec<PathBuf>, web: bool) -> Vec<PathBuf> { if web { vec![] } else { wanted } }

/// The hint without the parts that there is no room for, from its end. Its parts are three spaces apart.
fn whole_parts(hint: &str, fits: impl Fn(&str) -> bool) -> String {
    let mut parts: Vec<&str> = hint.split("   ").collect();
    while !parts.is_empty() {
        let shown = parts.join("   ");
        if fits(&shown) { return shown }
        parts.pop();
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_a_browser_the_bar_asks_for_nothing() {
        let wanted = vec![PathBuf::from("a.jpg")];
        assert_eq!(asked_for(wanted.clone(), true), Vec::<PathBuf>::new());
        assert_eq!(asked_for(wanted.clone(), false), wanted);
    }

    #[test]
    fn a_hint_loses_whole_parts() {
        let hint = "Click zooms   Arrow keys move   1–5 stars";
        let room = |most: usize| move |s: &str| s.chars().count() <= most;
        assert_eq!(whole_parts(hint, room(100)), hint);
        assert_eq!(whole_parts(hint, room(35)), "Click zooms   Arrow keys move");
        assert_eq!(whole_parts(hint, room(12)), "Click zooms");
        assert_eq!(whole_parts(hint, room(5)), "");
    }
}
