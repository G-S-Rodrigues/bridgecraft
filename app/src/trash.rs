//! Moving things to the trash, and what of ours has to forget them.
use crate::app::{Bridge, Dialog};
use crate::lang::{fill, t, tn, tn_spaced};
use crate::moving::Answer;
use crate::tagger::guarded;
use crate::tr;
use crate::opening::away;
use crate::text::trash_name;
use bridgecraft_core::{arranged, disk as fs};
use bridgecraft_core::entry::Kind;
use bridgecraft_core::library::Place;
use bridgecraft_core::{background, deep, files, fsutil, meta};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

/// How clearing the rejects went. A file that never got its turn isn't one of those that `stayed`.
#[derive(Default)]
pub struct Cleared { moved: Vec<PathBuf>, stayed: usize, stopped: bool, problem: Option<String> }

/// Moves them one at a time, and each only if its own file still says, right before, that it is
/// rejected. What the window shows can be old, and another app may have given a star meanwhile.
fn take_out(to_bin: fn(&[PathBuf]) -> Result<(), String>, going: &[PathBuf], count: &AtomicUsize, stop: &AtomicBool) -> Cleared {
    let mut done = Cleared::default();
    for p in going {
        if stop.load(SeqCst) { done.stopped = true; break }
        // A RAW photo's rating can be read also while the photo itself is online only.
        // Nor may one go whose sidecar is online only, since the sidecar goes to the Bin with it.
        if !files::is_online_only(p) && !files::is_online_only(&meta::sidecar(p)) && guarded(|| meta::read(p)).is_ok_and(|t| t.rating == -1) {
            let failed = to_bin(std::slice::from_ref(p)).err();
            // Gone also when it was its sidecar that couldn't follow.
            // A file that is still there stayed, also when the Bin said that all went well.
            if !fsutil::is_taken(p) { done.moved.push(p.clone()) } else if failed.is_none() { done.stayed += 1 }
            if failed.is_some() { done.problem = failed; break }
        } else { done.stayed += 1 }
        count.fetch_add(1, SeqCst);
    }
    done
}

impl Bridge {
    /// Only when everything is read and saved: the question counts what the files say.
    pub fn ask_rejects(&mut self) {
        if self.still_saving() { return }
        if let Some(why) = self.opening_text() { self.message = why; return }
        let left = self.files.progress.total - self.files.progress.read;
        if left > 0 {
            self.message = tn_spaced("{n} file is still to be read. Try again in a moment, or refresh if it stays so", "{n} files are still to be read. Try again in a moment, or refresh if it stays so", left);
            return
        }
        self.forms.rejects = self.files.rejected_files();
        self.forms.dialog = Dialog::Rejects;
    }

    /// Moves the files that the question was about, in the background.
    pub fn bin_rejects(&mut self) {
        // Not a list that was asked about earlier, when the answer was no.
        let asked = self.forms.dialog == Dialog::Rejects;
        self.forms.dialog = Dialog::None;
        let mut going = std::mem::take(&mut self.forms.rejects);
        if !asked || self.still_saving() { return }
        let still: HashSet<PathBuf> = self.files.rejected_files().into_iter().collect();
        let asked_for = going.len();
        going.retain(|p| still.contains(p));
        let changed = asked_for - going.len();
        let to_bin = self.to_bin;
        self.set_off(PathBuf::new(), going.len(), false, false, move |count, stop| {
            let mut done = take_out(to_bin, &going, count, stop);
            done.stayed += changed;
            Answer::Cleared(done)
        });
    }

    pub fn after_clearing_rejects(&mut self, done: Cleared) {
        let order = self.forget(&done.moved).err();
        self.load_again();
        let moved = tn_spaced("Moved {n} item to the {trash}", "Moved {n} items to the {trash}", done.moved.len());
        let mut all = vec![fill(&moved, &[("trash", trash_name())])];
        if done.stayed > 0 { all.push(tn_spaced("{n} stayed: no longer rejected, or can't be read", "{n} stayed: no longer rejected, or can't be read", done.stayed)) }
        if done.stopped { all.push(t("Stopped before the rest").into()) }
        if let Some(why) = done.problem { all.push(tr!("Couldn't move {why}", why)) }
        self.message = all.join(". ");
        self.say_order(order);
        self.keep_reviewing();
    }

    pub fn discard(&mut self) {
        self.forms.dialog = Dialog::None;
        if self.at_computer() || self.still_saving() { return }
        let going: Vec<PathBuf> = self.files.selection().map(|e| e.path.clone()).collect();
        if going.is_empty() { return }
        // A link to such a folder may go: only the link does.
        if let Some(p) = self.files.selection().filter(|e| e.kind == Kind::Folder && !fs::is_symlink(&e.path)).map(|e| &e.path).find(|p| !self.can_bin_folder(p)) {
            self.message = tr!("{name} stays: your computer, your cloud or BridgeCraft needs this folder", name = fsutil::name_of(p));
            return
        }
        let done = (self.to_bin)(&going);
        // Some of them can have gone even if others couldn't.
        let gone: Vec<PathBuf> = going.iter().filter(|p| !fsutil::is_taken(p)).cloned().collect();
        let order = self.forget(&gone).err();
        self.message = done.map_or_else(|e| tr!("Couldn't move {why}", why = e), |_| fill(&tn("Moved {n} item to the {trash}", "Moved {n} items to the {trash}", going.len()), &[("trash", trash_name())]));
        self.say_order(order);
        self.load_again();
        // While reviewing, carry on with the next picture.
        self.keep_reviewing();
    }

    /// Adds to the message that the order of a folder isn't right any more.
    pub fn say_order(&mut self, failed: Option<std::io::Error>) {
        if let Some(e) = failed { self.message += &format!(". {}", tr!("Your own order couldn't be saved: {why}", why = e)) }
    }

    /// Photos that left their place: nothing of ours still names or shows them there.
    pub fn forget(&mut self, gone: &[PathBuf]) -> std::io::Result<Vec<arranged::Left>> {
        if let Some(k) = &self.thumbs.kept { k.forget(gone) }
        // Also in memory, and before a slow list is there: another photo can take such a name meanwhile.
        self.thumbs.gone_all(&gone.iter().map(PathBuf::as_path).collect());
        arranged::forget(gone)
    }

    /// What is in a folder that is about to go, as far as that can be said in a moment.
    fn inside(&self, folder: &Path) -> Vec<PathBuf> {
        const MOMENT: std::time::Duration = std::time::Duration::from_secs(1);
        if self.thumbs.kept.is_none() { return vec![] }
        let (stop, so_far) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(vec![])));
        let (halt, found, folder) = (stop.clone(), so_far.clone(), folder.to_path_buf());
        let answer = away(&self.ctx, move || { let _ = deep::list(&folder, true, &halt, |new| found.lock().unwrap().extend(new.iter().map(|e| e.path.clone()))); });
        let _ = background::wait(&answer, MOMENT);
        stop.store(true, SeqCst);
        let all = std::mem::take(&mut *so_far.lock().unwrap());
        all
    }

    /// Not a drive, nor a folder that the person's own things or BridgeCraft's are in.
    /// A link can lead to one of those under another name, so it is about where the folder really is.
    pub fn can_bin_folder(&self, p: &Path) -> bool {
        let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.into());
        let Ok(place) = fs::canonicalize(p) else { return false };
        let home = real(&self.home);
        let needed = [&self.home, &self.config].into_iter().chain(self.sidebar.standard.iter().map(|s| &s.1));
        // What the system itself is made of is at the top of its disk, and on a Mac in the Library.
        let up = place.parent();
        let library = home.join("Library");
        let of_the_system = cfg!(unix) && up.is_some_and(|up| up.parent().is_none()) || cfg!(target_os = "macos") && (place == library || up == Some(&library));
        // Everything in a cloud's own folder would go from the cloud and from other computers too.
        const CLOUDS: [&str; 7] = ["Dropbox", "OneDrive", "Google Drive", "iCloudDrive", "Box", "Nextcloud", "ownCloud"];
        let named = |n: &str| CLOUDS.iter().any(|c| n.strip_prefix(c).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '-', '('])));
        let is_cloud = up == Some(&home) && named(&fsutil::name_of(&place)) || cfg!(target_os = "macos") && ["CloudStorage", "Mobile Documents"].iter().any(|n| up == Some(&library.join(n)));
        !self.sidebar.drives.is_root(p) && !self.sidebar.drives.is_root(&place) && !of_the_system && !is_cloud && !needed.into_iter().any(|n| real(n).starts_with(&place))
    }

    pub fn ask_bin_folder(&mut self, p: PathBuf) {
        if self.can_bin_folder(&p) { self.forms.going = p; self.forms.dialog = Dialog::BinFolder }
    }

    pub fn discard_folder(&mut self) {
        // Not one that was asked about earlier, when the answer was no.
        let asked = self.forms.dialog == Dialog::BinFolder;
        self.forms.dialog = Dialog::None;
        let going = std::mem::take(&mut self.forms.going);
        if !asked || !self.can_bin_folder(&going) || self.still_saving() { return }
        // Some systems keep a folder that is being looked at.
        self.watcher.rest();
        let photos = self.inside(&going);
        let done = (self.to_bin)(std::slice::from_ref(&going));
        let name = fsutil::name_of(&going);
        if done.is_ok() {
            if let Some(k) = &self.thumbs.kept { k.forget(&photos) }
            self.sidebar.tree.retain(|p, _| !p.starts_with(&going));
            let is_gone = |p: &Place| matches!(p, Place::Folder(f) if f.starts_with(&going));
            self.history.forget(is_gone);
            if is_gone(&self.history.place) {
                self.history.place = going.parent().map_or(Place::Computer, |up| Place::Folder(up.into()));
                self.enter();
            } else { self.load() }
        } else { self.load() }
        self.message = done.map_or_else(|e| tr!("Couldn't move {why}", why = e), |_| tr!("Moved {name} to the {trash}", name, trash = trash_name()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridgecraft_core::meta::Edit;
    use std::fs;

    /// Removes from the scratch folder what the Recycle Bin would have taken.
    fn bin(files: &[PathBuf]) -> Result<(), String> {
        for (file, side) in bridgecraft_core::discard::with_sidecars(files) {
            for p in [Some(file), side].into_iter().flatten() { fs::remove_file(p).map_err(|e| e.to_string())? }
        }
        Ok(())
    }
    fn rate(p: &Path, rating: i8) { meta::edit(p, &[Edit::Rating(rating)]).unwrap(); }
    fn picture(p: &Path) { image::RgbImage::from_pixel(16, 16, image::Rgb([9, 99, 9])).save(p).unwrap() }

    fn run(going: &[PathBuf], stop: bool) -> (Cleared, usize) {
        let (count, stop) = (AtomicUsize::new(0), AtomicBool::new(stop));
        let done = take_out(bin, going, &count, &stop);
        (done, count.into_inner())
    }

    #[test]
    fn clearing_stops_and_leaves_what_it_cannot_read() {
        let d = tempfile::tempdir().unwrap();
        // RAW files, whose rating is in a file beside each.
        let files: Vec<PathBuf> = (0..25).map(|i| d.path().join(format!("{i:02}.cr3"))).collect();
        for p in &files { fs::write(p, "raw").unwrap(); rate(p, -1) }
        let (done, _) = run(&files, true);
        assert!(done.stopped && done.moved.is_empty() && done.stayed == 0);

        rate(&files[3], 2);
        fs::write(files[7].with_extension("xmp"), "<oops").unwrap();
        let (done, count) = run(&files, false);
        assert_eq!((done.moved.len(), done.stayed, done.stopped, done.problem, count), (23, 2, false, None, 25));
        assert!(files[3].exists() && files[7].exists());

        // Online only by now. A RAW photo's rating can still be read then, from the file beside it.
        #[cfg(debug_assertions)]
        {
            let online = ["x.cr3", "y.jpg", "z.jpg"].map(|n| d.path().join(n));
            fs::write(&online[0], "raw").unwrap();
            for p in &online[1..] { picture(p) }
            for p in &online { rate(p, -1) }
            // Of the last one it is only the file beside it that is online only.
            let side = meta::sidecar(&online[2]);
            fs::write(&side, "").unwrap();
            for p in [&online[0], &online[1], &side] {
                fs::write(p.with_file_name(format!(".{}.online", p.file_name().unwrap().to_str().unwrap())), "").unwrap();
            }
            let (done, _) = run(&online, false);
            assert_eq!((done.moved.len(), done.stayed), (0, 3));
            assert!(online.iter().all(|p| p.exists()) && side.exists());
        }
    }

    #[test]
    fn a_file_the_bin_leaves_behind_counts_as_stayed() {
        fn says_yes(_: &[PathBuf]) -> Result<(), String> { Ok(()) }
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("a.png");
        picture(&file);
        rate(&file, -1);
        let done = take_out(says_yes, std::slice::from_ref(&file), &AtomicUsize::new(0), &AtomicBool::new(false));
        assert_eq!((done.moved.len(), done.stayed, done.problem), (0, 1, None));
    }

    #[test]
    fn a_star_given_during_the_clearing_saves_the_photo() {
        /// While it takes a.png, another app gives b.png four stars.
        fn bin_and_star(files: &[PathBuf]) -> Result<(), String> {
            if files[0].ends_with("a.png") { rate(&files[0].with_file_name("b.png"), 4) }
            bin(files)
        }
        let d = tempfile::tempdir().unwrap();
        let files = ["a.png", "b.png", "c.png"].map(|n| d.path().join(n));
        for p in &files { picture(p); rate(p, -1) }
        let done = take_out(bin_and_star, &files, &AtomicUsize::new(0), &AtomicBool::new(false));
        assert!(!files[0].exists() && !files[2].exists());
        assert_eq!(meta::read(&files[1]).unwrap().rating, 4);
        assert_eq!((done.moved.len(), done.stayed), (2, 1));
    }
}
