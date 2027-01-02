//! Favorites and collections. They only name files, and never touch them.
use crate::app::Bridge;
use crate::draw::Icon;
use crate::text::{computer_name, file_name};
use crate::tr;
use bridgecraft_core::library::Place;
use std::path::{Path, PathBuf};

/// Takes a path out of one of the library's lists, or puts it at the end of it.
pub fn set_listed(list: &mut Vec<PathBuf>, p: &Path, listed: bool) {
    list.retain(|x| x != p);
    if listed { list.push(p.into()) }
}

impl Bridge {
    /// The computer, or one of the person's usual folders.
    fn is_built_in(&self, p: &Place) -> bool {
        match p {
            Place::Computer => true,
            Place::Folder(p) => self.sidebar.standard.iter().any(|s| s.1 == *p),
            Place::Collection(_) => false,
        }
    }

    /// Listed without being asked for: the computer, Desktop and Pictures.
    /// The other usual folders are listed once they are among `favorites`.
    fn is_from_start(&self, p: &Place) -> bool {
        match p {
            Place::Computer => true,
            Place::Folder(p) => self.sidebar.standard.iter().any(|s| matches!(s.0, Icon::Screen | Icon::Picture) && s.1 == *p),
            Place::Collection(_) => false,
        }
    }

    pub fn is_favorite(&self, p: &Place) -> bool {
        let listed = matches!(p, Place::Folder(f) if self.library.favorites.contains(f));
        listed || self.is_from_start(p) && !self.library.taken_out.contains(p)
    }

    /// The usual folders that are listed, each at its place, and then the person's own.
    pub fn listed_folders(&self) -> (Vec<(Icon, PathBuf)>, Vec<PathBuf>) {
        let mut usual = self.sidebar.standard.clone();
        usual.retain(|(_, p)| self.is_favorite(&Place::Folder(p.clone())));
        let mut own = self.library.favorites.clone();
        own.retain(|p| !self.is_built_in(&Place::Folder(p.clone())));
        (usual, own)
    }

    /// Takes it off the list, or back on. A built-in one is only no longer shown: `sidebar.standard`
    /// keeps it, which is what keeps its folder out of the trash.
    pub fn switch_favorite(&mut self, p: Place) {
        let (on, built_in, from_start) = (!self.is_favorite(&p), self.is_built_in(&p), self.is_from_start(&p));
        // Before the library is saved, which may have something worse to say.
        if !on && built_in {
            let name = match &p { Place::Folder(f) => file_name(f), _ => computer_name().into() };
            self.message = tr!("To bring {name} back, right-click it under Folders", name);
        }
        self.change_library(move |l| {
            l.taken_out.retain(|x| *x != p);
            // A usual folder that isn't there from the start is listed by being among these.
            if let Place::Folder(f) = &p { set_listed(&mut l.favorites, f, on && !from_start) }
            if !on && built_in { l.taken_out.push(p.clone()) }
        });
    }

    /// One without a name isn't made.
    pub fn new_collection(&mut self, name: &str) {
        if !name.trim().is_empty() { self.add_to(name.trim()) }
    }

    /// Makes the collection if there is none by that name.
    pub fn add_to(&mut self, name: &str) {
        let files = self.files.selected_files();
        let name = name.to_owned();
        self.change_library(move |l| { l.add(&name, &files); });
    }

    pub fn take_out(&mut self) {
        let Place::Collection(n) = self.history.place.clone() else { return };
        let going = self.files.selected.clone();
        self.change_library(move |l| if let Some(c) = l.collections.get_mut(&n) { c.retain(|p| !going.contains(p)) });
        self.load();
    }

    pub fn delete_collection(&mut self, name: String) {
        let gone = Place::Collection(name.clone());
        self.change_library(move |l| { l.collections.remove(&name); });
        self.history.forget(|p| *p == gone);
        if self.history.place == gone { self.history.place = Place::Folder(self.home.clone()); self.enter() }
    }
}
