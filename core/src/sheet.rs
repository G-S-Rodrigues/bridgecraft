//! The contact sheet: a PDF of the photos, nine to a page, with their names.
use crate::fsutil;
use skrifa::instance::{LocationRef, Size};
use skrifa::{FontRef, GlyphId, MetadataProvider, Tag};

/// A4, lying down, in points.
pub const PAGE: [f32; 2] = [842.0, 595.0];
const COLUMNS: usize = 3;
const PER_PAGE: usize = 9;
const CELL: [f32; 2] = [280.0, 198.0];
const CAPTION: f32 = 20.0;

/// Where one photo goes: each is x, y, width and height, from the top left.
pub struct Place { pub page: usize, pub cell: [f32; 4], pub picture: [f32; 4], pub caption: [f32; 4] }

fn place(n: usize) -> Place {
    let [w, h] = CELL;
    let (x, y) = ((n % COLUMNS) as f32 * w, (n % PER_PAGE / COLUMNS) as f32 * h);
    Place { page: n / PER_PAGE, cell: [x, y, w, h], picture: [x, y, w, h - CAPTION], caption: [x, y + h - CAPTION, w, CAPTION] }
}

pub fn places(count: usize) -> Vec<Place> { (0..count).map(place).collect() }

/// The photo as large as it fits in the box, in its middle: from the box's top left.
pub fn fitted(photo: [u32; 2], cell: [f32; 2]) -> [f32; 4] {
    let [w, h] = photo.map(|n| n as f32);
    if w == 0.0 || h == 0.0 { return [cell[0] / 2.0, cell[1] / 2.0, 0.0, 0.0] }
    let k = (cell[0] / w).min(cell[1] / h);
    let (w, h) = (w * k, h * k);
    [(cell[0] - w) / 2.0, (cell[1] - h) / 2.0, w, h]
}

/// The size of a name's letters, which is never made smaller.
const SIZE: f32 = 16.0;

/// The font the names are written with.
pub struct Letters { font: Vec<u8> }

impl Letters {
    /// None for a damaged one, or one without TrueType outlines or a table of its letters.
    pub fn new(font: Vec<u8>) -> Option<Letters> {
        let read = FontRef::new(&font).ok()?;
        if [b"glyf", b"loca", b"head", b"hhea", b"hmtx", b"maxp", b"cmap"].into_iter().any(|t| read.table_data(Tag::new(t)).is_none()) { return None }
        if read.charmap().map('a').is_none() || read.metrics(Size::unscaled(), LocationRef::default()).units_per_em == 0 { return None }
        Some(Letters { font })
    }

    fn read(&self) -> FontRef<'_> { FontRef::new(&self.font).expect("it was read when it came in") }

    /// The number of the letter in the font. None if it can't be written.
    fn glyph(&self, c: char) -> Option<u16> {
        if right_to_left(c) { return None }
        self.read().charmap().map(c).and_then(|g| u16::try_from(g.to_u32()).ok()).filter(|g| *g != 0)
    }

    /// How far a glyph goes, in thousandths of the letter size.
    fn thousandths(&self, glyph: u16) -> f32 {
        let read = self.read();
        let upem = read.metrics(Size::unscaled(), LocationRef::default()).units_per_em;
        read.glyph_metrics(Size::unscaled(), LocationRef::default()).advance_width(GlyphId::from(glyph)).unwrap_or(0.0) * 1000.0 / upem as f32
    }

    /// How wide the text is on the page, in points. A letter that can't be written is an empty box.
    fn wide(&self, text: &str) -> f32 { text.chars().map(|c| self.thousandths(self.glyph(c).unwrap_or(0))).sum::<f32>() * SIZE / 1000.0 }

    /// Whether the name has a letter that will be an empty box.
    pub fn lacks(&self, name: &str) -> bool { name.chars().any(|c| !fsutil::unseen(c) && self.glyph(c).is_none()) }

    /// The name as it is written: its middle becomes "…" until it is no wider than `wide`.
    /// The end stays, which is what tells files apart.
    pub fn cut(&self, name: &str, wide: f32) -> String {
        let all: Vec<char> = name.chars().filter(|c| !fsutil::unseen(*c)).collect();
        let whole: String = all.iter().collect();
        if self.wide(&whole) <= wide { return whole }
        (0..all.len()).rev().map(|kept| all[..kept.div_ceil(2)].iter().chain(&['…']).chain(&all[all.len() - kept / 2..]).collect::<String>())
            .find(|cut| self.wide(cut) <= wide).unwrap_or_default()
    }
}

/// Hebrew, Arabic and the other scripts that read from the right.
fn right_to_left(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}' | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlap(a: [f32; 4], b: [f32; 4]) -> bool { a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3] }

    const OURS: &[u8] = include_bytes!("../../app/assets/FamiljenGrotesk.ttf");

    #[test]
    fn a_long_name_loses_its_middle() {
        let l = Letters::new(OURS.to_vec()).unwrap();
        let long: String = ('a'..='z').cycle().take(80).collect();
        let cut = l.cut(&long, 272.);
        assert!(l.wide(&cut) <= 272. && l.wide(&cut) > 240., "{cut}");
        let (head, tail) = cut.split_once('…').unwrap();
        assert!(head.len() > 3 && tail.len() > 3 && long.starts_with(head) && long.ends_with(tail) && !tail.contains('…'), "{cut}");
        assert_eq!(l.cut("IMG_0412", 272.), "IMG_0412");
        assert_eq!(l.cut("", 272.), "");
        assert_eq!(l.cut("IMG\u{200b}_1\n", 272.), "IMG_1");
    }

    #[test]
    fn names_the_font_cannot_write() {
        let l = Letters::new(OURS.to_vec()).unwrap();
        for name in ["IMG_0412", "São João", "Žižka", "a\u{200f}b"] { assert!(!l.lacks(name), "{name}") }
        for name in ["写真", "😀", "תמונה"] { assert!(l.lacks(name), "{name}") }
        // Arial has Hebrew, and without a library for it such a name would read backwards.
        for c in ['ת', 'م', '\u{fb1d}', '\u{fe8d}', '\u{10900}', '\u{1e900}'] { assert!(right_to_left(c), "{c:?}") }
        for c in ['a', 'Ž', 'α', 'я', '写', '…'] { assert!(!right_to_left(c), "{c:?}") }
    }

    #[test]
    fn a_damaged_font_is_no_font() {
        for font in [&[][..], &OURS[..100], &OURS[..1000], &b"not a font at all, only some words".repeat(100)] {
            assert!(Letters::new(font.to_vec()).is_none(), "{}", font.len());
        }
    }

    #[test]
    fn nine_photos_fill_a_page() {
        assert!(places(0).is_empty());
        for (count, last) in [(1, 0), (9, 0), (10, 1), (412, 45)] {
            let all = places(count);
            assert_eq!(all.len(), count);
            assert_eq!(all[count - 1].page, last, "{count}");
        }
        let all = places(10);
        assert!(all[1].cell[0] > all[0].cell[0] && all[1].cell[1] == all[0].cell[1]);
        assert!(all[3].cell[1] > all[0].cell[1] && all[3].cell[0] == all[0].cell[0]);
        for (i, a) in all[..9].iter().enumerate() {
            let [x, y, w, h] = a.cell;
            assert!(x >= 0. && y >= 0. && x + w <= PAGE[0] && y + h <= PAGE[1]);
            assert!(all[..i].iter().all(|b| !overlap(a.cell, b.cell)));
            assert_eq!((a.picture[2], a.picture[3], a.caption[3]), (280., 178., 20.));
            assert_eq!(a.caption[1], a.picture[1] + a.picture[3]);
        }
    }

    #[test]
    fn a_photo_is_fitted_whole() {
        const BOX: [f32; 2] = [280., 178.];
        for photo in [[3000, 2000], [2000, 3000], [1000, 100], [100, 1000], [500, 500], [1, 1], [24, 16]] {
            let [x, y, w, h] = fitted(photo, BOX);
            assert!(x >= 0. && y >= 0. && x + w <= BOX[0] + 0.01 && y + h <= BOX[1] + 0.01, "{photo:?}");
            assert!((w - BOX[0]).abs() < 0.01 || (h - BOX[1]).abs() < 0.01, "{photo:?}");
            assert!((w / h - photo[0] as f32 / photo[1] as f32).abs() < 0.01, "{photo:?}");
            assert!((x - (BOX[0] - x - w)).abs() < 0.01 && (y - (BOX[1] - y - h)).abs() < 0.01, "{photo:?}");
        }
        for photo in [[0, 5], [5, 0], [0, 0]] {
            let [x, y, w, h] = fitted(photo, BOX);
            assert!(x.is_finite() && y.is_finite());
            assert_eq!((w, h), (0., 0.));
        }
    }
}
