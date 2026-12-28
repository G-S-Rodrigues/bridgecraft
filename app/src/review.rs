//! One picture at a time, as large as the window.
use crate::act::Act;
use crate::app::Bridge;
use crate::lang::{spaced, t};
use crate::tr;
use crate::text::{facet_text, label_name};
use crate::theme::{color, label_color};
use crate::widgets::middle;
use bridgecraft_core::filter::Facet;
use eframe::egui::{self, Ui};

/// The keys of the large view, three spaces apart.
pub fn hint() -> &'static str { t("Click zooms   Arrow keys move   1–5 stars   X reject   0 clears   6–9 labels") }

impl Bridge {
    pub fn review_screen(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        egui::Panel::bottom("review").show(ui, |ui| ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(t("Close")).clicked() { acts.push(Act::Review(false)) }
                // What is left, from the left. The number comes first and is never cut.
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| self.review_line(ui));
            });
        }));
        egui::CentralPanel::default().show(ui, |ui| {
            let area = ui.available_rect_before_wrap();
            if let Some(e) = self.files.current().cloned() { self.reviewed(ui, &e, area, acts) }
            self.ready_neighbours();
        });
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
            let after = width(ui, &rating) + gap + label.as_ref().map_or(0.0, |l| width(ui, &l.1) + gap);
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
    fn a_hint_loses_whole_parts() {
        let hint = "Click zooms   Arrow keys move   1–5 stars";
        let room = |most: usize| move |s: &str| s.chars().count() <= most;
        assert_eq!(whole_parts(hint, room(100)), hint);
        assert_eq!(whole_parts(hint, room(35)), "Click zooms   Arrow keys move");
        assert_eq!(whole_parts(hint, room(12)), "Click zooms");
        assert_eq!(whole_parts(hint, room(5)), "");
    }
}
