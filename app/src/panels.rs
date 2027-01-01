//! The window's layout, and the panels on either side of the files.
use crate::act::Act;
use crate::app::{Bridge, View, COLLECTIONS, FILTER};
use crate::commands::Command;
use crate::draw::Icon;
use crate::lang::t;
use crate::tr;
use crate::text::{computer_name, file_name, keys_text, trash_name, type_words};
use crate::theme::color;
use crate::widgets::{block, bordered, fold_button, tab, tabs, tabs_and_fold, tinted_row, typed, wide_row, Side};
use bridgecraft_core::entry::Kind;
use bridgecraft_core::library::Place;
use eframe::egui::{self, Align, Button, Frame, Layout, Margin, Panel, Ui};
use std::path::Path;

const PAD: Margin = Margin::same(8);
/// How wide the strip of a hidden column is.
const STRIP: f32 = 32.0;
/// The browser version starts without its columns in a window narrower than this, and has no room for their strips there.
const NARROW: f32 = 700.0;

/// Whether a hidden column leaves its strip. The program's window counts as narrow too, once Ctrl and + has made everything larger.
pub(crate) fn has_strips(wide: f32, web: bool) -> bool { !web || wide >= NARROW }

/// How narrow and how wide the left and right columns may be made.
fn side_limits(wide: f32, left_open: bool) -> [std::ops::RangeInclusive<f32>; 2] {
    /// The files never get less than this.
    const CENTER: f32 = 390.0;
    const LEFT: f32 = 180.0;
    const RIGHT: f32 = 230.0;
    /// What the left column takes at its narrowest, with its edges.
    const LEFT_IN_ALL: f32 = LEFT + 25.0;
    let left = if left_open { LEFT_IN_ALL } else { STRIP };
    [LEFT..=(wide - CENTER - RIGHT).clamp(LEFT, 420.0), RIGHT..=(wide - CENTER - left).clamp(RIGHT, 900.0)]
}

fn favorite_words(kept: bool) -> &'static str { if kept { t("Remove from Favorites") } else { t("Add to Favorites") } }

/// Scrolls up and down, and fills the space it has.
fn rolling(id: impl egui::AsIdSalt) -> egui::ScrollArea { egui::ScrollArea::vertical().id_salt(id).min_scrolled_height(0.0).auto_shrink(false) }

impl Bridge {
    pub fn panels(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.look.drag_to = None;
        let wide = ui.available_width();
        let bar = |name| Panel::top(name).frame(block(Margin::symmetric(8, 3))).show_separator_line(false);
        let side = |p: Panel| p.frame(Frame::NONE).show_separator_line(false).resizable(true);
        bar("menus").show(ui, |ui| self.menu_bar(ui, acts));
        bar("path").show(ui, |ui| self.path_row(ui, acts));
        let [left, right] = side_limits(wide, self.look.left_open);
        // What is left of a hidden column: a strip with the button that brings it back, as high up
        // as the one that hid it.
        let strip = |ui: &mut Ui, p: Panel, side: Side| {
            let mut clicked = false;
            if has_strips(wide, crate::WEB) {
                let frame = block(Margin { left: 1, right: 1, top: 8, bottom: 8 });
                p.frame(frame).show_separator_line(false).resizable(false).exact_size(STRIP).show(ui, |ui| clicked = fold_button(ui, side, false));
            }
            clicked
        };
        if self.look.left_open {
            side(Panel::left("left")).default_size((wide * 0.1).max(200.0)).size_range(left).show(ui, |ui| self.left_column(ui, acts));
        } else if strip(ui, Panel::left("left_strip"), Side::Left) { self.look.left_open = true }
        if self.look.right_open {
            side(Panel::right("right")).default_size(wide * 0.28).size_range(right).show(ui, |ui| self.right_column(ui, acts));
        } else if strip(ui, Panel::right("right_strip"), Side::Right) { self.look.right_open = true }
        egui::CentralPanel::default().frame(Frame::NONE).show(ui, |ui| self.middle_column(ui, acts));
    }

    fn left_column(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.upper_block(ui, "left_top", 0.52, |b, ui| {
            if tabs_and_fold(ui, &[t("Favorites"), t("Folders")], &mut b.look.left_top, Side::Left) { b.look.left_open = false }
            egui::ScrollArea::both().id_salt(("places", b.look.left_top)).auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                if b.look.left_top == 0 { b.favorites(ui, acts) }
                // It names folders that an assistant may not have been given.
                else if b.remote.is_posing() { ui.weak(t("Left out of screenshots for assistants")); }
                else { b.computer(ui, acts) }
            });
        });
        egui::CentralPanel::default().frame(block(PAD)).show(ui, |ui| {
            // In the order of their numbers.
            tabs(ui, &[t("Filter"), t("Collections")], &mut self.look.left_bottom);
            let tab = self.look.left_bottom;
            let frame = match tab {
                FILTER => { Panel::bottom("filter_bar").frame(Frame::NONE).show_separator_line(false).show(ui, |ui| self.filter_bar(ui)); bordered() }
                _ => Frame::NONE,
            };
            frame.show(ui, |ui| rolling(("lower", tab)).show(ui, |ui| match tab {
                FILTER => self.filters(ui, acts),
                COLLECTIONS => self.collections(ui, acts),
                _ => {}
            }));
        });
    }

    fn right_column(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        /// With room to spare, only the properties scroll, inside their own box.
        const ROOMY: f32 = 260.0;
        // The filmstrip has it larger.
        if self.look.view != View::Filmstrip { self.upper_block(ui, "right_top", 0.55, |b, ui| b.preview(ui, acts)) }
        egui::CentralPanel::default().frame(block(PAD)).show(ui, |ui| {
            let names = [t("Metadata"), t("Keywords")];
            // In the Filmstrip view there is no Preview above, so this is the top of the column.
            if self.look.view != View::Filmstrip { tabs(ui, &names, &mut self.look.right_bottom) }
            else if tabs_and_fold(ui, &names, &mut self.look.right_bottom, Side::Right) { self.look.right_open = false }
            let metadata = self.look.right_bottom == 0;
            if metadata && ui.available_height() > ROOMY { return self.metadata(ui, acts, true) }
            rolling(("info", metadata)).show(ui, |ui| if metadata { self.metadata(ui, acts, false) } else { self.keywords(ui, acts) });
        });
    }

    fn middle_column(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        Panel::bottom("status").frame(block(Margin::symmetric(8, 3))).show_separator_line(false).exact_size(36.0).show(ui, |ui| self.status(ui, acts));
        egui::CentralPanel::default().frame(block(PAD)).show(ui, |ui| {
            self.header(ui, acts);
            self.cut_off_line(ui, acts);
            ui.add_space(6.0);
            self.content(ui, acts);
        });
    }

    /// The upper block of a side column. The edge below it can be dragged.
    fn upper_block(&mut self, ui: &mut Ui, name: &str, share: f32, add: impl FnOnce(&mut Self, &mut Ui)) {
        const LEAST: f32 = 120.0;
        let high = ui.available_height();
        Panel::top(name.to_owned()).frame(block(Margin::same(8))).show_separator_line(false).resizable(true)
            .default_size(high * share).size_range(LEAST..=(high - LEAST).max(LEAST)).show(ui, |ui| add(self, ui));
    }

    /// Names what is shown, with the most used actions beside it.
    fn header(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let name = self.name_of(&self.history.place);
        ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for (name, c) in [(t("Review"), Command::Review), (t("Rename…"), Command::Rename)] {
                let tip = c.shortcut().map_or(String::new(), |k| format!("{}. {}", c.name().trim_end_matches('…'), keys_text(ui.ctx(), k)));
                if ui.add_enabled(c.enabled(self), Button::new(name)).on_hover_text(tip).clicked() { acts.push(c.act(self)) }
            }
            ui.add_enabled_ui(self.files.has_files(), |ui| ui.menu_button(t("Open in"), |ui| self.open_menu(ui, acts)));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| tab(ui, &name, true));
        }));
    }

    fn favorites(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        // Left out only here: `sidebar.standard` stays whole.
        let mut built_in = self.sidebar.standard.clone();
        built_in.retain(|(_, p)| !self.library.taken_out.contains(&Place::Folder(p.clone())));
        let computer = self.is_favorite(&Place::Computer);
        if computer { self.computer_row(ui, acts) }
        let above = computer || !built_in.is_empty();
        for (icon, p) in built_in { self.place_row(ui, icon, &p, false, acts) }
        if above && !self.library.favorites.is_empty() { ui.separator(); }
        for p in self.library.favorites.clone() { self.place_row(ui, Icon::Folder, &p, false, acts) }
        if let Place::Folder(p) = &self.history.place {
            if !self.is_favorite(&self.history.place) {
                ui.add_space(6.0);
                if ui.button(t("Add this folder")).clicked() { acts.push(Act::Favorite(p.clone())) }
            }
        }
    }

    fn computer_row(&self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let r = wide_row(ui, (Icon::Computer, None), computer_name(), "", self.at_computer());
        if r.clicked() { acts.push(Act::Go(Place::Computer)) }
        let kept = self.is_favorite(&Place::Computer);
        r.context_menu(|ui| if ui.button(favorite_words(kept)).clicked() { acts.push(Act::FavoriteComputer); ui.close() });
    }

    /// The tree: the computer with its drives, and then the person's own folder.
    fn computer(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let id = ui.make_persistent_id("computer");
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true).show_header(ui, |ui| self.computer_row(ui, acts)).body(|ui| {
            for d in self.sidebar.drives.list() { self.folder(ui, &d.path, acts) }
            let home = self.home.clone();
            self.folder(ui, &home, acts);
        });
    }

    /// A folder with its icon. The whole row is the button. Only the tree offers to delete one:
    /// among the favorites it could be taken for taking it off the list.
    fn place_row(&mut self, ui: &mut Ui, icon: Icon, p: &Path, in_tree: bool, acts: &mut Vec<Act>) {
        let here = self.history.place == Place::Folder(p.to_path_buf());
        let r = if let Some(d) = self.sidebar.drives.get(p) {
            // The system isn't asked for an icon, because it might have to wait for the drive.
            let (note, tint) = if d.is_away() { (type_words(d.says()), color::MUTED) } else { (String::new(), color::TEXT) };
            tinted_row(ui, (Icon::Drive, None), &self.name_of(&Place::Folder(p.into())), &note, here, tint)
        } else {
            let system = self.thumbs.icon(p, Kind::Folder);
            wide_row(ui, (icon, system), &file_name(p), "", here)
        };
        if self.sidebar.drives.get(p).is_none_or(|d| !d.is_away()) { self.drop_here(ui, &r, p) }
        let r = r.on_hover_text(p.display().to_string());
        if r.clicked() { acts.push(Act::Go(Place::Folder(p.to_path_buf()))) }
        let kept = self.is_favorite(&Place::Folder(p.to_path_buf()));
        let can_go = in_tree && self.can_bin_folder(p);
        // The row has the keyboard after Tab, and then the usual key is about this folder.
        if can_go && r.has_focus() && Command::Bin.shortcut().is_some_and(|k| ui.input_mut(|i| i.consume_shortcut(&k))) { acts.push(Act::AskBinFolder(p.to_path_buf())) }
        r.context_menu(|ui| {
            if ui.button(favorite_words(kept)).clicked() { acts.push(Act::Favorite(p.to_path_buf())); ui.close() }
            // Among the favorites it could be read as doing something to the folder.
            if !in_tree { ui.weak(t("The folder itself stays where it is")); }
            if can_go {
                ui.separator();
                if ui.button(tr!("Move folder to {trash}…", trash = trash_name())).clicked() { acts.push(Act::AskBinFolder(p.to_path_buf())); ui.close() }
            }
        });
    }

    fn folder(&mut self, ui: &mut Ui, p: &Path, acts: &mut Vec<Act>) {
        let id = ui.make_persistent_id(p);
        let state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, p == self.home);
        let open = state.is_open();
        state.show_header(ui, |ui| self.place_row(ui, Icon::Folder, p, true, acts)).body(|ui| {
            if !open { return }
            let b = self.branch(p);
            let (kids, note) = (b.folders.clone(), b.note);
            match note { "" => {} "Opening…" => { ui.weak(t("Opening…")); } _ => { ui.weak(t("Can't be opened now")); } }
            for k in kids { self.folder(ui, &k, acts) }
        });
    }

    fn collections(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        for (n, files) in &self.library.collections {
            let here = self.history.place == Place::Collection(n.clone());
            // Its menu belongs to its name, not to its place in the list, which can change.
            let r = ui.scope_builder(egui::UiBuilder::new().scope_id(ui.scope_id().with(n)), |ui| wide_row(ui, (Icon::Collection, None), n, &files.len().to_string(), here)).inner.on_hover_text(n);
            if r.clicked() { acts.push(Act::Go(Place::Collection(n.clone()))) }
            r.context_menu(|ui| {
                // It can't be undone, so it takes a second click.
                ui.menu_button(t("Delete collection"), |ui| {
                    if ui.button(t("Delete it, and leave the files")).clicked() { acts.push(Act::DeleteCollection(n.clone())); ui.close() }
                });
            });
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let wide = (ui.available_width() - 70.0).max(60.0);
            if typed(ui, &mut self.forms.new_collection, t("New collection"), t("Create"), wide).1 {
                acts.push(Act::NewCollection(std::mem::take(&mut self.forms.new_collection)));
            }
        });
        ui.weak(t("Starts with the files you have selected."));
    }
}
