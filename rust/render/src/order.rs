//! The order in which a view's surfaces are drawn: by sort key, and surfaces
//! with the same key stay in the order they were added.

use alloc::vec::Vec;

/// Puts `items` in drawing order. `key` is the packed sort value (shader,
/// entity, fog, shadow and light bits); equal keys keep their relative order,
/// which matters because blended surfaces of one shader are layered by it.
pub fn draw_order<T>(items: &mut [T], key: impl Fn(&T) -> u32) {
    items.sort_by_key(key);
}

/// The same order as a list of positions, for callers that cannot move their
/// records: `result[i]` is the position of the record that draws `i`th.
pub fn draw_positions(keys: &[u32]) -> Vec<u32> {
    let mut at: Vec<u32> = (0..keys.len() as u32).collect();
    at.sort_by_key(|&i| keys[i as usize]);
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_keys_keep_their_order() {
        let mut v = [(5u32, 'a'), (1, 'b'), (5, 'c'), (1, 'd'), (0, 'e')];
        draw_order(&mut v, |t| t.0);
        assert_eq!(v.map(|t| t.1), ['e', 'b', 'd', 'a', 'c']);
        assert_eq!(draw_positions(&[5, 1, 5, 1, 0]), [4, 1, 3, 0, 2]);
    }
}
