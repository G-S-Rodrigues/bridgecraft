//! One picture at a time, as large as the window.
use crate::act::Act;
use crate::app::Bridge;
use crate::commands::Command;
use crate::draw::{icon_button, Icon};
use crate::lang::spaced;
use crate::text::{facet_text, label_name};
use crate::theme::{color, label_color};
use crate::tr;
use crate::views::{fit, rating_row, stand_in, told, GAP, SCROLL_BAR};
use crate::widgets::{middle, patch, WHOLE};
use bridgecraft_core::entry::Kind;
use bridgecraft_core::filter::Facet;
use eframe::egui::scroll_area::ScrollBarVisibility;
use eframe::egui::style::ScrollStyle;
use eframe::egui::{self, pos2, vec2, Color32, Frame, Margin, Rect, Sense, Ui, UiBuilder, Vec2};
use std::path::PathBuf;

/// The bar's height with its scroll bar, a photo's place in it, and how much of that is the picture.
const BAR: f32 = 100.0 + SCROLL_BAR;
const CELL: Vec2 = vec2(108.0, 90.0);
const PICTURE: f32 = 72.0;

impl Bridge {
    /// The large view fills the whole screen. Whatever closes that view gives the window back as it was.
    pub fn fill_screen(&mut self, ctx: &egui::Context) {
        // Leaving the full screen could show a window that rests in the tray.
        if crate::WEB || self.tray.hidden { return }
        let (closing, full, minimised) = ctx.input(|i| { let v = i.viewport(); (v.close_requested(), v.fullscreen == Some(true), v.minimized == Some(true)) });
        // `mind_closing` has seen to it. If the window stays after all, the next frame goes on from here.
        if closing { return ctx.request_repaint() }
        // One that the person made full stays so. A minimised one, painted for an assistant's picture, would be
        // opened over their work by such an order: the first frame after they open it catches up.
        if minimised || self.review == self.fills || self.review && full { return }
        self.fills = self.review;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.review));
    }

    pub fn review_screen(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        // The photos in the bar without a picture, the nearest first, and how many places wide the bar is.
        let (mut wanted, mut wide) = (vec![], 0);
        if self.look.photo_bar {
            // Nothing below it, so that the scroll bar can be caught at the screen's edge.
            let around = Frame::side_top_panel(ui.style());
            let around = around.inner_margin(Margin { bottom: 0, ..around.inner_margin });
            egui::Panel::bottom("photo bar").frame(around).exact_size(BAR).show_separator_line(false).show(ui, |ui| {
                wide = (ui.available_width() / (CELL.x + GAP)) as usize;
                wanted = self.photo_bar(ui, acts);
            });
        }
        egui::CentralPanel::default().frame(Frame::NONE.fill(color::BG)).show(ui, |ui| {
            let area = ui.available_rect_before_wrap();
            if let Some(e) = self.files.current().cloned() { self.reviewed(ui, &e, area, acts) }
            self.corners(ui, area, acts);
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
        // The bar of the thumbnails: a thin line, wide under the mouse. There it goes away when the mouse leaves
        // the photos. Here the mouse rests on the large one, so the line stays, as faint as it is there.
        let usual = row.spacing().scroll;
        row.spacing_mut().scroll = ScrollStyle { handle_min_length: 40.0, dormant_handle_opacity: usual.active_handle_opacity, dormant_background_opacity: usual.active_background_opacity, ..usual };
        self.slide(&mut row, "bar", CELL, to, ScrollBarVisibility::VisibleWhenNeeded, |b, cell, at| b.bar_cell(cell, at, &mut wanted, &mut picked), |_, _| {});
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
        let full = self.fade(ui, &e.path);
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
        ui.set_opacity(full);
        self.outline(ui, square, on, &resp);
    }

    /// The photo's place among those in view, such as "3 of 120".
    pub fn number_text(&self) -> Option<String> {
        self.files.photo_number().map(|(at, all)| tr!("{at} of {all}", at = spaced(at), all = spaced(all)))
    }

    /// What is said about the photo at its lower left and the photo bar's button at its lower right, each on
    /// a dark patch, to be read over any photo. Drawn after the photo, so that they get the mouse first.
    fn corners(&mut self, ui: &mut Ui, area: Rect, acts: &mut Vec<Act>) {
        /// How far from the photo's edges, and the button's patch.
        const IN: f32 = 8.0;
        const BUTTON: Vec2 = vec2(38.0, 30.0);
        let inner = area.shrink(IN);
        let corner = Rect::from_min_max(inner.max - BUTTON, inner.max);
        // The patch takes a click beside the button, which would else zoom the photo.
        ui.interact(corner, ui.scope_id().with("patch"), Sense::CLICK);
        patch().show(&mut ui.new_child(UiBuilder::new().max_rect(corner)), |ui| {
            let c = Command::PhotoBar;
            let name = c.shortcut().map_or_else(|| c.name(), |s| format!("{} ({})", c.name(), ui.ctx().format_shortcut(&s)));
            if icon_button(ui, Icon::Filmstrip, self.look.photo_bar, &name).clicked() { acts.push(c.act(self)) }
        });
        let room = Rect::from_min_max(inner.min, pos2(corner.min.x - IN, inner.max.y));
        let mut lines = ui.new_child(UiBuilder::new().max_rect(room).layout(egui::Layout::bottom_up(egui::Align::Min)));
        // A label that can be selected would take the click and the drag from the photo.
        lines.style_mut().interaction.selectable_labels = false;
        self.review_line(&mut lines);
        for said in [self.closeup.says.clone(), self.said().to_owned()] {
            if said.is_empty() { continue }
            patch().show(&mut lines, |ui| ui.add(egui::Label::new(egui::RichText::new(said).color(color::TEXT)).truncate()));
        }
    }

    /// The photo's number, name and marks. The number comes first and is never cut.
    fn review_line(&mut self, ui: &mut Ui) {
        /// How wide the name is where there is room, and how narrow it may get, and a label's dot.
        const NAME: (f32, f32) = (340.0, 80.0);
        const DOT: f32 = 10.0;
        let (number, e) = (self.number_text(), self.files.current().cloned());
        if number.is_none() && e.is_none() { return }
        let body = egui::TextStyle::Body.resolve(ui.style());
        let width = |ui: &Ui, text: &str| ui.painter().layout_no_wrap(text.to_owned(), body.clone(), color::TEXT).size().x;
        let said = |ui: &mut Ui, text: String, tint: Color32| ui.label(egui::RichText::new(text).color(tint));
        patch().show(ui, |ui| ui.horizontal(|ui| {
            if let Some(number) = number { said(ui, number, color::TEXT); }
            let Some(e) = e else { return };
            let tags = self.files.tags_of(&e.path);
            let rating = facet_text(Facet::Rating, &tags.rating.to_string());
            let label = label_color(&tags.label).map(|c| (c, label_name(&tags.label)));
            let gap = ui.spacing().item_spacing.x;
            let after = width(ui, &rating) + gap + label.as_ref().map_or(0.0, |l| DOT + gap + width(ui, l.1) + gap);
            let room = (ui.available_width() - after - gap).clamp(NAME.1, NAME.0);
            let short = middle(ui, &e.name, 14.0, room);
            said(ui, short, color::TEXT).on_hover_text(&e.name);
            said(ui, rating, color::GOLD);
            if let Some((c, name)) = label {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(DOT), Sense::hover());
                ui.painter().circle_filled(r.center(), DOT / 2.0, c);
                said(ui, name.to_owned(), color::TEXT);
            }
        }));
    }
}

/// A browser decodes only a few at a time, so there the bar shows what is there already.
fn asked_for(wanted: Vec<PathBuf>, web: bool) -> Vec<PathBuf> { if web { vec![] } else { wanted } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_a_browser_the_bar_asks_for_nothing() {
        let wanted = vec![PathBuf::from("a.jpg")];
        assert_eq!(asked_for(wanted.clone(), true), Vec::<PathBuf>::new());
        assert_eq!(asked_for(wanted.clone(), false), wanted);
    }

}
