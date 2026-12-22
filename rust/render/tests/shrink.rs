//! Picture shrinking: what can be said without the C reference (which
//! harness/checks/picture-shrink compares bit for bit).
use render::{Content, Halver, stretch};

fn halver() -> Halver<impl Fn(f32, f32) -> f32> {
    Halver::new(|x: f32, y: f32| x.powf(y))
}

#[test]
fn flat_colour_stays_flat() {
    let mut rgba: Vec<u8> = [200, 100, 50, 80].repeat(16);
    halver().halve(&mut rgba, 4, 4, Content::Colour);
    for p in rgba[..16].chunks(4) {
        assert!(p[0].abs_diff(200) <= 1 && p[1].abs_diff(100) <= 1 && p[2].abs_diff(50) <= 1);
        assert_eq!(p[3], 80);
    }
}

#[test]
fn colour_averages_in_light() {
    // Black and white average to about 186 in light, not 127.
    let mut rgba = vec![0, 0, 0, 0, 255, 255, 255, 255];
    halver().halve(&mut rgba, 2, 1, Content::Colour);
    assert!(rgba[0] > 180 && rgba[0] < 190);
    assert_eq!(rgba[3], 127);
}

#[test]
fn thin_normal_map_stays() {
    let mut rgba = vec![1, 2, 3, 4, 5, 6, 7, 8];
    halver().halve(&mut rgba, 1, 2, Content::Normal { alpha_first: false });
    assert_eq!(rgba, [1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test]
fn normal_height_keeps_the_highest() {
    let mut rgba: Vec<u8> = [128, 128, 255, 10].repeat(4);
    rgba[7] = 99;
    halver().halve(&mut rgba, 2, 2, Content::Normal { alpha_first: false });
    assert_eq!(rgba[3], 99);
    assert!(rgba[2] >= 254);
}

#[test]
fn stretch_same_size_is_identity_for_flat() {
    let from: Vec<u8> = [9, 8, 7, 6].repeat(6);
    let mut to = vec![0; 4 * 4 * 2];
    stretch(&from, 3, 2, &mut to, 4, 2);
    assert!(to.chunks(4).all(|p| p == [9, 8, 7, 6]));
}
