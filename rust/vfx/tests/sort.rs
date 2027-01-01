//! Back-to-front depth order.
//!
//! Oracle: a plain stable sort of `(index, depth)` by depth descending
//! (`Vec::sort_by` with `total_cmp`, the definition of the order, not
//! a transcription); Tremulous `CG_CompactAndSortParticles` is the
//! behavioral precedent only.

mod common;

use common::{lcg, lcg_f32};
use vfx::{DepthOrder, Vec3};

fn oracle(positions: &[Vec3], eye: Vec3, forward: Vec3) -> Vec<usize> {
    let mut keyed: Vec<(usize, f32)> = positions
        .iter()
        .enumerate()
        .map(|(index, p)| {
            let delta = [p[0] - eye[0], p[1] - eye[1], p[2] - eye[2]];
            // `+ 0.0` folds -0.0 to 0.0, as the crate does, so equal
            // zero depths keep age order under the stable sort.
            let depth = delta[0] * forward[0] + delta[1] * forward[1] + delta[2] * forward[2] + 0.0;
            (index, depth)
        })
        .collect();
    // Stable sort: equal depths keep age order.
    keyed.sort_by(|a, b| b.1.total_cmp(&a.1));
    keyed.into_iter().map(|(index, _)| index).collect()
}

#[test]
fn orders_far_to_near_along_forward() {
    let mut state = 0x5077_u64;
    let eye = [10.0, -5.0, 3.0];
    let forward = [0.6, 0.8, 0.0];
    let positions: Vec<Vec3> = (0..200)
        .map(|_| {
            [
                lcg_f32(&mut state, -500.0, 500.0),
                lcg_f32(&mut state, -500.0, 500.0),
                lcg_f32(&mut state, -100.0, 100.0),
            ]
        })
        .collect();
    let mut order = DepthOrder::with_capacity(positions.len());
    order.sort_back_to_front(positions.iter().copied(), eye, forward);
    assert_eq!(
        order.indices().collect::<Vec<_>>(),
        oracle(&positions, eye, forward)
    );
}

#[test]
fn equal_depths_keep_age_order() {
    // Side by side at one depth along +x.
    let positions: Vec<Vec3> = (0..10).map(|i| [100.0, i as f32 * 10.0, 0.0]).collect();
    let mut order = DepthOrder::default();
    order.sort_back_to_front(positions.iter().copied(), [0.0; 3], [1.0, 0.0, 0.0]);
    assert_eq!(
        order.indices().collect::<Vec<_>>(),
        (0..10).collect::<Vec<_>>()
    );
}

#[test]
fn signed_zero_depths_keep_age_order() {
    // At the eye with a negative forward, depth is -0.0; beside it,
    // depth is +0.0. They are equal depths, so age order decides,
    // not total order splitting -0.0 below +0.0.
    let positions = [[0.0, 0.0, 0.0], [1.0, -1.0, 0.0]];
    let mut order = DepthOrder::default();
    order.sort_back_to_front(positions, [0.0; 3], [-1.0, -1.0, -1.0]);
    assert_eq!(order.indices().collect::<Vec<_>>(), [0, 1]);
}

#[test]
fn seeded_sets_match_stable_sort() {
    let mut state = 0x57ab1e_u64;
    for _ in 0..200 {
        let count = (lcg(&mut state) % 64) as usize;
        // Coarse depths force duplicates.
        let positions: Vec<Vec3> = (0..count)
            .map(|_| {
                [
                    (lcg(&mut state) % 8) as f32 * 10.0,
                    lcg_f32(&mut state, -50.0, 50.0),
                    0.0,
                ]
            })
            .collect();
        let eye = [lcg_f32(&mut state, -10.0, 10.0), 0.0, 0.0];
        let forward = [1.0, 0.0, 0.0];
        let mut order = DepthOrder::with_capacity(count);
        order.sort_back_to_front(positions.iter().copied(), eye, forward);
        assert_eq!(
            order.indices().collect::<Vec<_>>(),
            oracle(&positions, eye, forward)
        );
    }
}

#[test]
fn nan_positions_sort_deterministically() {
    let positions = [
        [f32::NAN, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [f32::INFINITY, 0.0, 0.0],
        [-5.0, 0.0, 0.0],
        [f32::NAN, 1.0, 0.0],
    ];
    let mut first = DepthOrder::default();
    first.sort_back_to_front(positions, [0.0; 3], [1.0, 0.0, 0.0]);
    let want: Vec<usize> = first.indices().collect();
    for _ in 0..10 {
        let mut again = DepthOrder::default();
        again.sort_back_to_front(positions, [0.0; 3], [1.0, 0.0, 0.0]);
        assert_eq!(again.indices().collect::<Vec<_>>(), want);
        first.sort_back_to_front(positions, [0.0; 3], [1.0, 0.0, 0.0]);
        assert_eq!(first.indices().collect::<Vec<_>>(), want);
    }
    // Every index appears exactly once.
    let mut sorted = want.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, [0, 1, 2, 3, 4]);
}

#[test]
fn reuse_replaces_previous_order() {
    let mut order = DepthOrder::with_capacity(8);
    order.sort_back_to_front(
        [[30.0, 0.0, 0.0], [10.0, 0.0, 0.0], [20.0, 0.0, 0.0]],
        [0.0; 3],
        [1.0, 0.0, 0.0],
    );
    assert_eq!(order.indices().collect::<Vec<_>>(), [0, 2, 1]);
    order.sort_back_to_front([[5.0, 0.0, 0.0]], [0.0; 3], [1.0, 0.0, 0.0]);
    assert_eq!(order.indices().collect::<Vec<_>>(), [0]);
}

#[test]
fn empty_is_empty() {
    let mut order = DepthOrder::default();
    order.sort_back_to_front([], [0.0; 3], [1.0, 0.0, 0.0]);
    assert_eq!(order.indices().len(), 0);
}
