//! What is in the open place, which of it the filter lets through, and what is
//! selected. Nothing here draws or touches a file.
use crate::filters::MOST_ROWS;
use crate::tagger::Ticket;
use bridgecraft_core::meta::{self, Edit};
use bridgecraft_core::entry::{self, Entry, Kind, SortBy};
use bridgecraft_core::facts::Facts;
use bridgecraft_core::filter::{Counts, Filter};
use bridgecraft_core::rename::Step;
use bridgecraft_core::arranged;
use bridgecraft_core::clock::Instant;
use bridgecraft_core::timeline;
use bridgecraft_core::xmp::Tags;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// When to filter again, after tags or facts came in from the background.
pub struct Refilter {
    /// Tags or facts came in that the filter hasn't seen, when it last ran, and how long that took.
    news: bool,
    filtered: (Instant, Duration),
}

impl Default for Refilter { fn default() -> Refilter { Refilter { news: false, filtered: (Instant::now(), Duration::ZERO) } } }

impl Refilter {
    /// Filters if there is news and it is time for that, and says whether it did.
    pub fn catch_up(&mut self, files: &mut Listing, changed: bool) -> bool {
        self.news |= changed;
        // Filtering a large folder takes a moment. While its files are being read,
        // leave most of the time to the window.
        const LARGE: usize = 1000;
        const REST: u32 = 5;
        let (since, took) = self.filtered;
        if !self.news || (files.entries.len() > LARGE && since.elapsed() < took * REST) { return false }
        let start = Instant::now();
        files.refilter();
        (self.news, self.filtered) = (false, (Instant::now(), start.elapsed()));
        true
    }

    /// Something changed that the filter hasn't seen.
    pub fn note(&mut self, changed: bool) { self.news |= changed }

    /// While there is news left, when to look again.
    pub fn waiting(&self) -> Option<Duration> { self.news.then_some(self.filtered.1) }

    #[cfg(test)]
    pub fn just_ran(&mut self, took: Duration) { self.filtered = (Instant::now(), took) }
}

/// How far the reading of the files' tags and facts has come.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress { pub read: usize, pub total: usize, /** Read, but their tags can't be. */ pub failed: usize }

/// Whether its tags and facts are to be read. An online-only file would be downloaded by that.
pub fn to_read(e: &Entry) -> bool { e.kind != Kind::Folder && !e.online_only }

/// A file is read when its facts are there, and its tags or why they can't be.
fn is_read(path: &Path, tags: &HashMap<PathBuf, Tags>, facts: &HashMap<PathBuf, Facts>, problems: &HashMap<PathBuf, String>) -> bool {
    facts.contains_key(path) && (tags.contains_key(path) || problems.contains_key(path))
}

/// For each entry, whether all there is to read of it is read.
fn known(entries: &[Entry], tags: &HashMap<PathBuf, Tags>, facts: &HashMap<PathBuf, Facts>, problems: &HashMap<PathBuf, String>) -> Vec<bool> {
    entries.iter().map(|e| !to_read(e) || is_read(&e.path, tags, facts, problems)).collect()
}

fn progress(entries: &[Entry], known: &[bool], problems: &HashMap<PathBuf, String>) -> Progress {
    let mut p = Progress::default();
    for (e, known) in entries.iter().zip(known).filter(|(e, _)| to_read(e)) {
        p.total += 1;
        if !known { continue }
        p.read += 1;
        p.failed += usize::from(problems.contains_key(&e.path));
    }
    p
}

/// Marks on their way to a file, oldest first, and what the file is known to hold without them.
struct Waiting { saved: Option<Tags>, edits: VecDeque<Edit> }

impl Waiting {
    fn shown(&self) -> Option<Tags> {
        if self.edits.is_empty() { return self.saved.clone() }
        let mut tags = self.saved.clone().unwrap_or_default();
        for e in &self.edits { meta::combine(&mut tags, std::slice::from_ref(e)); }
        Some(tags)
    }
}

#[derive(Default)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// Indexes into `entries` that pass the filter, in order. By time, only photos and videos.
    pub shown: Vec<usize>,
    pub tags: HashMap<PathBuf, Tags>,
    pub facts: HashMap<PathBuf, Facts>,
    /// These count up when other files are shown, and when more is known about them.
    pub version: u64,
    pub facts_version: u64,
    /// Why a file's tags can't be read.
    pub problems: HashMap<PathBuf, String>,
    /// How new the tags and facts shown for each file are.
    newest_tags: HashMap<PathBuf, Ticket>,
    newest_facts: HashMap<PathBuf, Ticket>,
    /// `tags` is what is shown: what the file holds, with these on it.
    marks: HashMap<PathBuf, Waiting>,
    pub selected: HashSet<PathBuf>,
    /// What is selected, or was last, was chosen on the map, which an assistant may not
    /// be told. It stays so until something else is chosen or another place is opened.
    /// If it went with the selection, a filter could be used to find out what that was.
    pub from_map: bool,
    /// The files may still be scrolled to a choice made on the map before this one.
    pub map_trace: bool,
    /// The file that Preview, Metadata and the arrow keys are about, as an index into `shown`.
    pub cursor: usize,
    /// Where a Shift-click selects from.
    anchor: usize,
    pub sort: (SortBy, bool),
    /// The order made by dragging, if this place has one.
    pub order: Vec<PathBuf>,
    /// For the timeline: by when they were taken instead, and whether the oldest comes first.
    pub by_time: bool,
    pub oldest_first: bool,
    /// What passes the filter and has no place on the timeline.
    pub left_out: usize,
    pub filter: Filter,
    pub counts: Counts,
    /// As of when the files were last counted.
    pub progress: Progress,
    /// How many of the unread files are photos.
    pub photos_left: usize,
    /// How many files of the listing, shown or not, say that they are rejected.
    pub rejected: usize,
    /// Keeps the filter when the folder changes.
    pub keep_filter: bool,
}

impl Listing {
    pub fn tags_of(&self, p: &Path) -> &Tags {
        static NONE: Tags = Tags { rating: 0, label: String::new(), keywords: vec![] };
        self.tags.get(p).unwrap_or(&NONE)
    }
    /// The same, with no more keywords than fit on screen.
    pub fn tags_to_show(&self, p: &Path) -> Tags {
        let t = self.tags_of(p);
        Tags { rating: t.rating, label: t.label.clone(), keywords: t.keywords.iter().take(MOST_ROWS).cloned().collect() }
    }
    pub fn is_unread(&self, e: &Entry) -> bool { to_read(e) && (!is_read(&e.path, &self.tags, &self.facts, &self.problems) || self.only_marked(&e.path)) }
    /// What is shown of it is only what was marked: the file itself isn't read yet.
    fn only_marked(&self, p: &Path) -> bool { self.marks.get(p).is_some_and(|w| w.saved.is_none()) && !self.problems.contains_key(p) }
    /// How many files have marks on the way.
    #[cfg(test)]
    pub fn waiting_marks(&self) -> usize { self.marks.len() }
    /// Its own tags say that it is rejected. Not one that can't be read, whatever was said of it before.
    fn is_rejected(&self, e: &Entry) -> bool { self.tags_of(&e.path).rating == -1 && to_read(e) && !self.is_unread(e) && !self.problems.contains_key(&e.path) }
    /// The rejected files, in the order of the listing.
    pub fn rejected_files(&self) -> Vec<PathBuf> { self.entries.iter().filter(|e| self.is_rejected(e)).map(|e| e.path.clone()).collect() }
    /// The entry at a place in the view.
    pub fn at(&self, i: usize) -> Option<&Entry> { self.shown.get(i).map(|&e| &self.entries[e]) }
    /// Where a file is among those shown.
    pub fn position(&self, p: &Path) -> Option<usize> { self.shown.iter().position(|&i| self.entries[i].path == p) }
    pub fn current(&self) -> Option<&Entry> { self.at(self.cursor).filter(|e| self.selected.contains(&e.path)) }
    /// The current photo's place among the photos in view, and how many those are.
    /// Nothing for a file that isn't a photo, which isn't counted either.
    pub fn photo_number(&self) -> Option<(usize, usize)> {
        self.current().filter(|e| e.kind.is_photo())?;
        let photos = |to: usize| self.shown[..to].iter().filter(|&&i| self.entries[i].kind.is_photo()).count();
        Some((photos(self.cursor + 1), photos(self.shown.len())))
    }
    pub fn selection(&self) -> impl Iterator<Item = &Entry> {
        self.shown.iter().map(|&i| &self.entries[i]).filter(|e| self.selected.contains(&e.path))
    }
    /// Selected files, without folders, in the order they are shown.
    pub fn selected_files(&self) -> Vec<PathBuf> { self.selection().filter(|e| e.kind != Kind::Folder).map(|e| e.path.clone()).collect() }
    /// Whether any file is selected, not just folders.
    pub fn has_files(&self) -> bool { self.selection().any(|e| e.kind != Kind::Folder) }

    pub fn pick(&mut self, i: usize) {
        let Some(e) = self.at(i) else { return };
        self.selected = HashSet::from([e.path.clone()]);
        (self.cursor, self.anchor) = (i, i);
    }
    /// Selects these, and makes one of them the current file.
    pub fn pick_all(&mut self, all: &[usize], current: usize) {
        self.selected = all.iter().filter_map(|&i| self.at(i)).map(|e| e.path.clone()).collect();
        if all.contains(&current) { (self.cursor, self.anchor) = (current, current) }
    }
    /// Selects only these, with nothing left of the choice before.
    pub fn choose(&mut self, all: &[usize]) {
        self.selected.clear();
        (self.cursor, self.anchor, self.from_map, self.map_trace) = (0, 0, false, false);
        for &i in all { self.toggle(i) }
    }
    /// Selects a file as well, or takes it out of the selection.
    pub fn toggle(&mut self, i: usize) {
        let Some(p) = self.at(i).map(|e| e.path.clone()) else { return };
        if !self.selected.remove(&p) { self.selected.insert(p); }
        (self.cursor, self.anchor) = (i, i);
        self.settle_cursor();
    }
    /// Selects everything from the last file clicked to this one.
    pub fn extend_to(&mut self, i: usize) {
        if i >= self.shown.len() { return }
        let (a, b) = (self.anchor.min(i), self.anchor.max(i));
        self.selected = self.shown[a..=b].iter().map(|&e| self.entries[e].path.clone()).collect();
        self.cursor = i;
    }
    pub fn step(&mut self, by: isize) {
        if self.shown.is_empty() { return }
        let to = if self.selected.is_empty() { 0 } else { self.cursor.saturating_add_signed(by).min(self.shown.len() - 1) };
        self.pick(to);
    }
    pub fn select_all(&mut self) { self.selected = self.shown.iter().map(|&i| self.entries[i].path.clone()).collect() }

    /// While anything is selected, one of the selected files is the current one.
    fn settle_cursor(&mut self) {
        if self.current().is_none() { self.cursor = self.nearest(|e| self.selected.contains(&e.path)).unwrap_or(self.cursor) }
    }

    /// The files in view that aren't hidden, and how many of them are before the cursor.
    fn unhidden(&self) -> (Vec<usize>, usize) {
        let all: Vec<usize> = (0..self.shown.len()).filter(|&i| self.at(i).is_some_and(|e| !e.hidden)).collect();
        let before = all.partition_point(|&i| i < self.cursor);
        (all, before)
    }
    /// The place closest to the cursor, counted as if hidden files weren't there: an assistant
    /// that sees which file is next must not learn of them. A hidden one only if there is no other.
    pub fn nearest(&self, wanted: impl Fn(&Entry) -> bool) -> Option<usize> {
        let wanted = |i: usize| self.at(i).is_some_and(&wanted);
        let (all, before) = self.unhidden();
        let near = all.iter().enumerate().filter(|(_, &i)| wanted(i)).min_by_key(|(n, _)| n.abs_diff(before)).map(|(_, &i)| i);
        near.or_else(|| (0..self.shown.len()).filter(|&i| wanted(i)).min_by_key(|i| i.abs_diff(self.cursor)))
    }
    /// What the current file would be without the hidden ones.
    pub fn unhidden_current(&self) -> Option<&Entry> {
        self.current().filter(|e| !e.hidden).or_else(|| self.at(self.nearest(|e| !e.hidden && self.selected.contains(&e.path))?))
    }
    pub fn unselect_hidden(&mut self) {
        for e in self.entries.iter().filter(|e| e.hidden) { self.selected.remove(&e.path); }
        self.settle_cursor();
    }

    /// Forgets the place that was open.
    pub fn leave(&mut self) {
        for w in self.marks.values_mut() { w.saved = None }
        self.tags.clear();
        self.facts.clear();
        self.problems.clear();
        self.order.clear();
        self.selected.clear();
        (self.cursor, self.anchor, self.from_map, self.map_trace) = (0, 0, false, false);
        if !self.keep_filter { self.filter.clear() }
    }

    /// Takes in what is in the place now, in any order.
    pub fn replace(&mut self, entries: Vec<Entry>) {
        let here: HashSet<&PathBuf> = entries.iter().map(|e| &e.path).collect();
        self.tags.retain(|p, _| here.contains(p));
        self.facts.retain(|p, _| here.contains(p));
        self.problems.retain(|p, _| here.contains(p));
        for (p, w) in &mut self.marks {
            // Old tags of a file that isn't here mustn't come back with it.
            if !here.contains(p) { w.saved = None } else if let Some(t) = w.shown() { self.tags.insert(p.clone(), t); }
        }
        let at = self.marks();
        self.entries = entries;
        self.put_in_order();
        self.version += 1;
        self.show(at);
    }
    /// Renamed files keep what is known about them.
    pub fn follow(&mut self, steps: &[Step]) {
        fn moved<T>(map: &mut HashMap<PathBuf, T>, steps: &[Step]) {
            let known: Vec<_> = steps.iter().filter_map(|s| Some((s.to.clone(), map.remove(&s.from)?))).collect();
            map.extend(known);
        }
        moved(&mut self.tags, steps);
        moved(&mut self.facts, steps);
        moved(&mut self.problems, steps);
        let to: HashMap<&PathBuf, &PathBuf> = steps.iter().map(|s| (&s.from, &s.to)).collect();
        for p in &mut self.order { if let Some(new) = to.get(p) { *p = new.to_path_buf() } }
    }
    pub fn sort_by(&mut self, by: SortBy, down: bool) {
        self.sort = (by, down);
        self.version += 1;
        let at = self.marks();
        self.put_in_order();
        self.show(at);
    }
    fn put_in_order(&mut self) {
        // One's own order goes one way.
        if self.sort.0 == SortBy::Manual { self.sort.1 = false; arranged::sort(&mut self.entries, &self.order) } else { entry::sort(&mut self.entries, self.sort.0, self.sort.1) }
    }

    /// Moves the selected files in front of the one at this place in the view, or behind the
    /// last. Files that a filter hides keep their neighbours. Says whether anything moved.
    pub fn move_to(&mut self, to: usize) -> bool {
        let is_file = |e: &Entry| e.kind != Kind::Folder;
        let going: Vec<PathBuf> = self.selected_files();
        let set: HashSet<&PathBuf> = going.iter().collect();
        let stays = |i: &usize| self.at(*i).filter(|e| is_file(e) && !set.contains(&e.path));
        if going.is_empty() || self.by_time { return false }
        let next = (to..self.shown.len()).find_map(|i| stays(&i)).map(|e| &e.path);
        let before = (0..to.min(self.shown.len())).rev().find_map(|i| stays(&i)).map(|e| &e.path);
        let now: Vec<&PathBuf> = self.entries.iter().filter(|e| is_file(e)).map(|e| &e.path).collect();
        let mut new: Vec<&PathBuf> = now.iter().copied().filter(|p| !set.contains(p)).collect();
        let find = |p: &PathBuf| new.iter().position(|n| *n == p);
        let at = next.and_then(find).or(before.and_then(find).map(|i| i + 1)).unwrap_or(new.len());
        new.splice(at..at, &going);
        if new == now { return false }
        self.order = new.into_iter().cloned().collect();
        self.sort_by(SortBy::Manual, false);
        true
    }
    /// The same by one place, earlier or later.
    pub fn shift(&mut self, later: bool) -> bool {
        let mut chosen = (0..self.shown.len()).filter(|&i| self.at(i).is_some_and(|e| e.kind != Kind::Folder && self.selected.contains(&e.path)));
        let Some(first) = chosen.next() else { return false };
        let to = if later { chosen.next_back().unwrap_or(first) + 2 } else { first.saturating_sub(1) };
        self.move_to(to)
    }
    /// Ask for this after the filter changes, and after tags do, since they decide what passes.
    pub fn refilter(&mut self) { let at = self.marks(); self.show(at) }

    /// Shows a mark that is still to be saved. Says whether that changed anything.
    pub fn mark(&mut self, path: &Path, edit: Edit) -> bool {
        let w = self.marks.entry(path.to_path_buf()).or_insert_with(|| Waiting { saved: self.tags.get(path).cloned(), edits: VecDeque::new() });
        w.edits.push_back(edit);
        let Some(now) = w.shown() else { return false };
        self.tags.insert(path.to_path_buf(), now.clone()) != Some(now)
    }

    /// The oldest mark of this file was saved, with these tags as the result, or couldn't be.
    pub fn written(&mut self, path: PathBuf, ticket: Ticket, now: Option<Tags>) -> bool {
        let Some(w) = self.marks.get_mut(&path) else { return now.is_some_and(|t| self.take_tags(path, ticket, t)) };
        w.edits.pop_front();
        let mut news = false;
        if let Some(t) = now {
            if newer(&mut self.newest_tags, &path, ticket) {
                w.saved = Some(t);
                news = self.problems.remove(&path).is_some();
            }
        }
        let show = w.shown();
        if w.edits.is_empty() { self.marks.remove(&path); }
        news | match show {
            Some(t) => self.tags.insert(path, t.clone()) != Some(t),
            None => self.tags.remove(&path).is_some(),
        }
    }

    /// These say whether anything changed. A reading older than the last one is ignored.
    pub fn take_tags(&mut self, path: PathBuf, ticket: Ticket, tags: Tags) -> bool {
        if !newer(&mut self.newest_tags, &path, ticket) { return false }
        // A file that was repaired is news too, with the same tags as before the damage.
        let repaired = self.problems.remove(&path).is_some();
        // Marks that wait go on top of what was just read.
        let tags = match self.marks.get_mut(&path) {
            Some(w) => { w.saved = Some(tags); w.shown().unwrap_or_default() }
            None => tags,
        };
        let changed = self.tags.insert(path, tags.clone()) != Some(tags);
        repaired || changed
    }
    pub fn take_problem(&mut self, path: PathBuf, ticket: Ticket, why: String) -> bool {
        newer(&mut self.newest_tags, &path, ticket) && self.problems.insert(path, why.clone()) != Some(why)
    }
    pub fn take_facts(&mut self, path: PathBuf, ticket: Ticket, facts: Facts) -> bool {
        if !newer(&mut self.newest_facts, &path, ticket) { return false }
        self.facts_version += 1;
        self.facts.insert(path, facts.clone()) != Some(facts)
    }

    fn order_by_time(&mut self) {
        let all = self.shown.len();
        let mut dated: Vec<_> = self.shown.iter().map(|&i| (i, &self.entries[i])).filter(|(_, e)| timeline::belongs(e.kind)).map(|(i, e)| (timeline::when(e, self.facts.get(&e.path)).0, i)).collect();
        // Pictures of the same second keep the order of their names, which is how a burst went.
        dated.sort_by(|(a, i), (b, j)| (if self.oldest_first { a.cmp(b) } else { b.cmp(a) }).then_with(|| entry::natural(&self.entries[*i].name, &self.entries[*j].name)));
        self.shown = dated.into_iter().map(|d| d.1).collect();
        self.left_out = all - self.shown.len();
    }

    /// The files at the cursor and at the anchor, and how many that aren't hidden come
    /// before the cursor. Ask before reordering `entries`.
    fn marks(&self) -> ([Option<PathBuf>; 2], usize) {
        ([self.cursor, self.anchor].map(|n| self.at(n).map(|e| e.path.clone())), self.unhidden().1)
    }

    /// Applies the filter, and puts the cursor and anchor back on their files.
    fn show(&mut self, (marks, place): ([Option<PathBuf>; 2], usize)) {
        let (none, unread) = (Tags::default(), Facts::default());
        let before = std::mem::take(&mut self.shown);
        let mut known = known(&self.entries, &self.tags, &self.facts, &self.problems);
        for (k, e) in known.iter_mut().zip(&self.entries) {
            if to_read(e) && self.only_marked(&e.path) { *k = false }
        }
        // Nothing is known yet of what is inside an unread file.
        let asks = self.filter.asks_inside();
        self.shown = (0..self.entries.len()).filter(|&i| {
            let e = &self.entries[i];
            (known[i] || !asks) && self.filter.allows(e, self.tags.get(&e.path).unwrap_or(&none), self.facts.get(&e.path).unwrap_or(&unread))
        }).collect();
        self.left_out = 0;
        if self.by_time { self.order_by_time() }
        if self.shown != before { self.version += 1 }
        let visible: HashSet<&PathBuf> = self.shown.iter().map(|&i| &self.entries[i].path).collect();
        self.selected.retain(|p| visible.contains(p));
        self.counts = self.filter.count_known(&self.entries, &self.tags, &self.facts, &known);
        self.progress = progress(&self.entries, &known, &self.problems);
        self.rejected = self.entries.iter().filter(|e| self.is_rejected(e)).count();
        self.photos_left = self.entries.iter().zip(&known).filter(|(e, known)| !**known && e.kind.is_photo()).count();
        let [cursor, anchor] = marks.map(|p| p.and_then(|p| self.position(&p)));
        let last = self.shown.len().saturating_sub(1);
        // If its file is gone, the cursor goes to the one that took its place.
        let next = || { let all = self.unhidden().0; all.get(place).or(all.last()).copied() };
        self.cursor = cursor.or_else(next).unwrap_or(self.cursor).min(last);
        self.anchor = anchor.unwrap_or(self.anchor).min(last);
        self.settle_cursor();
    }
}

/// Whether this ticket is the newest for the file, and if so, notes it.
fn newer(newest: &mut HashMap<PathBuf, Ticket>, path: &Path, ticket: Ticket) -> bool {
    if newest.get(path).is_some_and(|t| *t > ticket) { return false }
    newest.insert(path.to_path_buf(), ticket);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use bridgecraft_core::filter::Facet;

    /// `names` as files of a folder that is gone again afterwards: only the listing is used.
    fn files(names: &[&str]) -> Vec<Entry> {
        let d = tempfile::tempdir().unwrap();
        names.iter().map(|n| {
            let p = d.path().join(n);
            std::fs::write(&p, b"x").unwrap();
            entry::load(&p).unwrap()
        }).collect()
    }

    #[test]
    fn photos_are_numbered_as_they_are_shown() {
        let d = tempfile::tempdir().unwrap();
        let mut all = files(&["a.txt", "b.mp4", "c.jpg", "d.jpg", "e.jpg"]);
        all.push(entry::load(d.path()).unwrap());
        let mut l = Listing::default();
        l.replace(all);
        let at = |l: &mut Listing, name: &str| {
            let i = (0..l.shown.len()).find(|&i| l.at(i).unwrap().name == name).unwrap();
            l.pick(i);
            l.photo_number()
        };
        assert_eq!(l.photo_number(), None, "nothing is selected");
        assert_eq!(["c.jpg", "d.jpg", "e.jpg"].map(|n| at(&mut l, n)), [Some((1, 3)), Some((2, 3)), Some((3, 3))]);
        assert_eq!([at(&mut l, "a.txt"), at(&mut l, "b.mp4")], [None, None]);
        l.sort_by(SortBy::Name, true);
        assert_eq!(at(&mut l, "c.jpg"), Some((3, 3)));
        for name in ["c.jpg", "d.jpg", "e.jpg"] {
            let p = l.entries.iter().find(|e| e.name == name).unwrap().path.clone();
            l.take_facts(p.clone(), 1, Facts::default());
            l.take_tags(p, 1, rated(if name == "e.jpg" { 0 } else { 5 }));
        }
        l.filter.toggle(Facet::Rating, "5");
        l.refilter();
        assert_eq!(at(&mut l, "d.jpg").map(|n| n.1), Some(2));
    }

    #[test]
    fn progress_counts_what_is_read() {
        let mut all = files(&["whole.jpg", "tags.jpg", "facts.jpg", "broken.jpg", "broke_since.jpg", "new.jpg", "away.jpg"]);
        all[6].online_only = true;
        let d = tempfile::tempdir().unwrap();
        all.push(entry::load(d.path()).unwrap());
        let path = |n: usize| all[n].path.clone();
        let tags = HashMap::from([0, 1, 4].map(|n| (path(n), Tags::default())));
        let facts = HashMap::from([0, 2, 3, 4].map(|n| (path(n), Facts::default())));
        let problems = HashMap::from([3, 4].map(|n| (path(n), "why".to_owned())));
        assert_eq!(progress(&all, &known(&all, &tags, &facts, &problems), &problems), Progress { read: 3, total: 6, failed: 2 });
        assert_eq!(progress(&[], &[], &problems), Progress::default());
    }

    #[test]
    fn a_problem_that_goes_away_is_news() {
        let mut l = Listing::default();
        let p = PathBuf::from("a.jpg");
        assert!(l.take_tags(p.clone(), 1, Tags::default()));
        assert!(l.take_problem(p.clone(), 2, "damaged".into()));
        assert!(!l.take_problem(p.clone(), 3, "damaged".into()));
        assert!(l.take_tags(p, 4, Tags::default()), "the same tags as before the damage");
    }

    fn rated(rating: i8) -> Tags { Tags { rating, ..Default::default() } }
    /// A listing with one file that is read, and has so many stars.
    fn read_with(rating: i8) -> (Listing, PathBuf) {
        let mut l = Listing::default();
        l.replace(files(&["a.jpg"]));
        let p = l.entries[0].path.clone();
        l.take_facts(p.clone(), 1, Facts::default());
        l.take_tags(p.clone(), 1, rated(rating));
        l.refilter();
        (l, p)
    }

    #[test]
    fn marks_show_at_once_and_the_last_one_stays() {
        let (mut l, p) = read_with(3);
        for r in [-1, 0, 2] {
            assert!(l.mark(&p, Edit::Rating(r)));
            assert_eq!(l.tags_of(&p).rating, r);
        }
        for (ticket, r) in [(2, -1), (3, 0), (4, 2)] {
            assert!(!l.written(p.clone(), ticket, Some(rated(r))), "nothing to see at {r}");
            assert_eq!(l.tags_of(&p).rating, 2);
        }
        l.mark(&p, Edit::Label("Red".into()));
        l.mark(&p, Edit::Rating(5));
        assert_eq!((l.tags_of(&p).rating, l.tags_of(&p).label.as_str()), (5, "Red"));
    }

    #[test]
    fn a_mark_that_could_not_be_saved_goes_back() {
        for (second_works, want) in [(false, 3), (true, 4)] {
            let (mut l, p) = read_with(3);
            l.mark(&p, Edit::Rating(-1));
            l.mark(&p, Edit::Rating(4));
            l.written(p.clone(), 2, None);
            assert_eq!(l.tags_of(&p).rating, 4, "the newer mark waits");
            l.written(p.clone(), 3, second_works.then(|| rated(4)));
            assert_eq!(l.tags_of(&p).rating, want);
        }
        let mut l = Listing::default();
        let p = PathBuf::from("unread.jpg");
        l.mark(&p, Edit::Rating(-1));
        assert_eq!(l.tags_of(&p).rating, -1);
        assert!(l.written(p.clone(), 2, None));
        assert!(!l.tags.contains_key(&p));
    }

    #[test]
    fn a_reading_does_not_hide_a_mark() {
        let newer = Tags { rating: 2, keywords: vec!["sea".into()], ..Default::default() };
        let (mut l, p) = read_with(3);
        l.mark(&p, Edit::Rating(-1));
        l.take_tags(p.clone(), 2, newer.clone());
        assert_eq!((l.tags_of(&p).rating, &l.tags_of(&p).keywords), (-1, &newer.keywords));
        l.written(p.clone(), 3, None);
        assert_eq!(l.tags_of(&p), &newer);

        // Older than the write's result.
        l.mark(&p, Edit::Rating(5));
        l.written(p.clone(), 6, Some(rated(5)));
        assert!(!l.take_tags(p.clone(), 5, rated(1)));
        assert_eq!(l.tags_of(&p).rating, 5);

        // A reading that fails while a mark waits.
        l.mark(&p, Edit::Rating(-1));
        l.take_problem(p.clone(), 7, "half saved".into());
        assert_eq!(l.tags_of(&p).rating, -1);
        assert!(l.written(p.clone(), 8, Some(rated(-1))), "the problem is gone");
        assert!(l.problems.is_empty() && l.tags_of(&p).rating == -1);
    }

    #[test]
    fn a_mark_does_not_make_a_file_read() {
        let mut l = Listing::default();
        l.replace(files(&["a.jpg"]));
        let p = l.entries[0].path.clone();
        l.take_facts(p.clone(), 1, Facts::default());
        l.mark(&p, Edit::Rating(-1));
        l.refilter();
        assert!(l.is_unread(&l.entries[0]));
        assert_eq!(l.progress.read, 0);
        l.written(p.clone(), 2, Some(rated(-1)));
        l.refilter();
        assert!(!l.is_unread(&l.entries[0]));
        assert_eq!(l.progress.read, 1);
    }

    #[test]
    fn a_mark_outlasts_leaving_its_folder() {
        let (mine, other) = (files(&["a.jpg"]), files(&["b.jpg"]));
        let mut l = Listing::default();
        l.replace(mine.clone());
        let p = mine[0].path.clone();
        l.take_facts(p.clone(), 1, Facts::default());
        l.take_tags(p.clone(), 1, rated(3));
        l.mark(&p, Edit::Rating(-1));
        l.leave();
        l.replace(other);
        l.leave();
        l.replace(mine);
        assert_eq!(l.tags_of(&p).rating, -1);
        assert!(l.is_unread(&l.entries[0]));
    }
}
