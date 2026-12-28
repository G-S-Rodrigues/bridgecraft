//! Renaming: the current photo stays the current one, a rename waits for what it goes by,
//! and the photos keep the names they had.
use super::*;
use bridgecraft_core::rename::Step;

fn steps(d: &Path, names: &[(&str, &str)]) -> Vec<Step> { names.iter().map(|&(from, to)| Step { from: d.join(from), to: d.join(to) }).collect() }

#[test]
fn the_current_photo_stays_after_a_rename_that_shifts_names() {
    let (d, home) = (scratch(), scratch());
    for n in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] { picture(&d.join(n)) }
    let mut b = open(&egui::Context::default(), &d, &home);
    settle(&mut b);
    b.act(Act::PickAll(vec![0, 1, 2, 3], 1));
    for large in [false, true] {
        b.act(Act::Review(large));
        b.run_rename(steps(&d, &[("a.jpg", "b.jpg"), ("b.jpg", "c.jpg"), ("c.jpg", "d.jpg"), ("d.jpg", "e.jpg")]), false);
        assert_eq!((b.review, current(&b), picked(&b).len()), (large, "c.jpg", 4), "{}", b.message);
        b.act(Act::UndoRename);
        assert_eq!((b.review, current(&b), picked(&b).len()), (large, "b.jpg", 4), "{}", b.message);
    }
}
