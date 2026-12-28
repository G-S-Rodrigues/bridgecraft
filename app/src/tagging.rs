//! Rating, labelling and rotating the selected files, and whether they can be written to now.
use crate::app::Bridge;
use crate::lang::{t, tn, tn_spaced};
use bridgecraft_core::entry::Kind;
use bridgecraft_core::meta::{turn::can_turn, Edit};
use std::path::PathBuf;

impl Bridge {
    /// Files that are online only stay as they are: they may have tags we can't see.
    pub fn tag(&mut self, edit: Edit) { for p in self.writable(false, |_| true) { self.mark(p, edit.clone()) } }

    /// X, and Reject in the menu and the panel. A mark is taken back only when every file that can
    /// be marked has it, so no star is cleared by taking a reject back.
    pub fn reject(&mut self) {
        // Looked at now, not when the key was read: two presses in one frame cancel out.
        let all = self.files.selection().filter(|e| e.kind != Kind::Folder && !e.online_only && !e.sidecar_online_only).all(|e| self.files.tags_of(&e.path).rating == -1);
        self.tag(Edit::Rating(if all { 0 } else { -1 }))
    }

    pub fn turn(&mut self, right: bool) {
        let all = self.files.selection().filter(|e| e.kind != Kind::Folder).count();
        let can = self.files.selection().filter(|e| can_turn(&e.path)).count();
        self.message.clear();
        for p in self.writable(true, can_turn) { self.tagger.turn(p, right) }
        if can < all && self.message.is_empty() { self.message = tn("{n} file left as they were. Only JPEG, PNG, TIFF and RAW photos can be rotated", "{n} files left as they were. Only JPEG, PNG, TIFF and RAW photos can be rotated", all - can) }
    }

    /// The selected files that can be written to now. Says so if some can't.
    fn writable(&mut self, to_rotate: bool, wanted: impl Fn(&std::path::Path) -> bool) -> Vec<PathBuf> {
        if (self.taking_back.putting_back.is_some() || self.moving.is_busy()) && self.still_saving() { return vec![] }
        let files: Vec<(PathBuf, bool)> = self.files.selection().filter(|e| e.kind != Kind::Folder && wanted(&e.path)).map(|e| (e.path.clone(), e.online_only || e.sidecar_online_only)).collect();
        let away = files.iter().filter(|f| f.1).count();
        if away > 0 {
            self.message = if to_rotate { tn("{n} file is online only and can't be rotated. Download it first", "{n} files are online only and can't be rotated. Download them first", away) }
                else { tn("{n} file is online only and can't be tagged. Download it first", "{n} files are online only and can't be tagged. Download them first", away) };
        }
        files.into_iter().filter(|f| !f.1).map(|f| f.0).collect()
    }

    /// Why something that goes by every file can't be done yet.
    pub fn unread_words(&self) -> Option<String> {
        if let Some(why) = self.opening_text() { return Some(why) }
        let left = self.files.progress.total - self.files.progress.read;
        (left > 0).then(|| tn_spaced("{n} file is still to be read. Try again in a moment, or refresh if it stays so", "{n} files are still to be read. Try again in a moment, or refresh if it stays so", left))
    }

    /// Why something that goes by the order shown can't be done yet.
    pub fn reading_words(&self) -> Option<String> { self.unread_words().or_else(|| self.waits_for_dates().then(|| t("Date order is waiting").into())) }

    /// Says so, if it can't.
    pub fn still_reading(&mut self) -> bool {
        let why = self.reading_words();
        let reading = why.is_some();
        if let Some(why) = why { self.message = why }
        reading
    }

    /// Files mustn't move while their tags are being saved, nor while they move already.
    pub fn still_saving(&mut self) -> bool {
        if self.taking_back.putting_back.is_some() { self.message = t("The old names are still being put back. Try again in a moment.").into(); return true }
        if self.moving.is_busy() { self.message = t("Files are still being moved. Try again in a moment.").into(); return true }
        let saving = self.tagger.pending > 0;
        if saving { self.message = t("Still saving tags. Try again in a moment.").into() }
        saving
    }
}
