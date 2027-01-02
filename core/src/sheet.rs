//! The contact sheet: a PDF of the photos, nine to a page, with their names.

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

#[cfg(test)]
mod tests {
    use super::*;

    fn overlap(a: [f32; 4], b: [f32; 4]) -> bool { a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3] }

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
