//! Size and tags of models. The numbers are compared with C in
//! harness/oracles/model-tags; here are the rules, one by one.
use formats::model::{Error, Model, Placement};
use render::Rig;

fn ints(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn floats(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn padded(text: &str, length: usize) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.resize(length, 0);
    bytes
}

const AXES: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// Frames that are as large as their number. Each has the tags at x = 10 times
/// the frame plus the tag.
fn md3(frames: i32, tags: &[&str]) -> Vec<u8> {
    let tags_at = 108 + frames * 56;
    let mut file = [b"IDP3".to_vec(), ints(&[15]), padded("", 64)].concat();
    file.extend(ints(&[
        0,
        frames,
        tags.len() as i32,
        0,
        0,
        108,
        tags_at,
        0,
        0,
    ]));
    for frame in 0..frames {
        let size = frame as f32 + 1.0;
        file.extend(floats(&[
            -size, -size, -size, size, size, size, 0.0, 0.0, 0.0, size,
        ]));
        file.extend(padded("", 16));
    }
    for frame in 0..frames {
        for (number, name) in tags.iter().enumerate() {
            // Only the names in the first frame count
            file.extend(padded(if frame == 0 { name } else { "other" }, 64));
            file.extend(floats(&[frame as f32 * 10.0 + number as f32, 0.0, 0.0]));
            file.extend(floats(&AXES));
        }
    }
    file
}

/// One frame with two bones and a tag on the second.
fn mdr(packed: bool, bone: i32) -> Vec<u8> {
    let frame = if packed { 40 + 2 * 24 } else { 56 + 2 * 48 };
    let mut file = [b"RDM5".to_vec(), ints(&[2]), padded("", 64)].concat();
    file.extend(ints(&[
        1,
        2,
        if packed { -104 } else { 104 },
        0,
        0,
        1,
        104 + frame,
        0,
    ]));
    file.extend(floats(&[
        -1.0, -2.0, -3.0, 1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 4.0,
    ]));
    if packed {
        file.extend([0; 24]);
        let one = 0x8000 + 32766;
        for value in [
            0x8000_u32 + 64,
            0x8000,
            0x8000 - 64,
            0x8000,
            one,
            0x8000,
            0x8000,
            0x8000,
            one,
            one,
            0x8000,
            0x8000,
        ] {
            file.extend((value as u16).to_le_bytes());
        }
    } else {
        file.extend([0; 16 + 48]);
        file.extend(floats(&[
            0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, -1.0,
        ]));
    }
    file.extend(ints(&[bone]));
    file.extend(padded("tag_head", 32));
    file
}

fn rig(file: &[u8]) -> Rig {
    Rig::new(&Model::open(file).unwrap())
}

fn x(rig: &Rig, tag: &str, frames: [i32; 2], part: f32) -> Option<f32> {
    rig.place(tag.as_bytes(), frames, part)
        .map(|place| place.origin[0])
}

#[test]
fn tags_move_between_frames() {
    let rig = rig(&md3(3, &["tag_a", "tag_b"]));
    assert_eq!(x(&rig, "tag_b", [0, 2], 0.0), Some(1.0));
    assert_eq!(x(&rig, "tag_b", [0, 2], 0.5), Some(11.0));
    assert_eq!(x(&rig, "tag_b", [0, 2], 1.0), Some(21.0));
    assert_eq!(x(&rig, "tag_a", [0, 1], 2.0), Some(20.0));
}

#[test]
fn names_are_exact_and_the_first_of_two_counts() {
    let rig = rig(&md3(2, &["tag_a", "tag_b", "tag_a"]));
    assert_eq!(x(&rig, "tag_a", [0, 0], 0.0), Some(0.0));
    for name in ["", "tag", "TAG_A", "tag_a ", "other"] {
        assert_eq!(x(&rig, name, [0, 0], 0.0), None);
    }
}

#[test]
fn frames_that_do_not_exist_are_the_nearest() {
    let rig = rig(&md3(3, &["tag_a"]));
    assert_eq!(x(&rig, "tag_a", [3, i32::MAX], 0.5), Some(20.0));
    assert_eq!(x(&rig, "tag_a", [-1, i32::MIN], 0.5), Some(0.0));
}

#[test]
fn the_first_frame_is_the_size() {
    assert_eq!(rig(&md3(3, &[])).bounds(), [[-1.0; 3], [1.0; 3]]);
    assert_eq!(
        rig(&mdr(false, 1)).bounds(),
        [[-1.0, -2.0, -3.0], [1.0, 2.0, 3.0]]
    );
}

#[test]
fn a_bone_is_a_tag_like_any_other() {
    let expected = Placement {
        origin: [1.0, 0.0, -1.0],
        axes: [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    };
    for packed in [false, true] {
        assert_eq!(
            rig(&mdr(packed, 1)).place(b"tag_head", [0, 0], 0.0),
            Some(expected)
        );
    }
}

#[test]
fn damaged_files_are_refused() {
    let error = |file: &[u8]| Model::open(file).err();
    for file in [md3(2, &["tag_a"]), mdr(false, 1), mdr(true, 1)] {
        assert_eq!(error(&file), None);
        assert!((0..file.len()).all(|length| error(&file[..length]) == Some(Error::CutOff)));
    }
    for bone in [2, -1] {
        assert_eq!(error(&mdr(true, bone)), Some(Error::NoSuchBone));
    }
    assert_eq!(error(&md3(0, &[])), Some(Error::NoFrames));
    assert_eq!(error(b"IDP3\x0e\0\0\0"), Some(Error::Unknown));

    // Any number in the header may be nonsense
    for (file, header) in [(md3(2, &["tag_a"]), 72..108), (mdr(true, 1), 72..104)] {
        for at in header.step_by(4) {
            for value in [i32::MIN, -1, 0, 1, 1 << 30, i32::MAX] {
                let mut file = file.clone();
                file[at..at + 4].copy_from_slice(&value.to_le_bytes());
                if let Ok(model) = Model::open(&file) {
                    Rig::new(&model).place(b"tag_a", [0, 1], 0.5);
                }
            }
        }
    }
}
