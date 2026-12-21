//! The C sources are the spec: the field tables must match msg.c. That the
//! words are right is checked by `harness/oracles/snapshot-codec`.
use netcode::{Coding, Field, entity, player};

const MSG_C: &str = include_str!("../../../engine/code/qcommon/msg.c");

/// (name, bits) of each `{ MACRO(name), bits }`.
fn fields(prefix: &str) -> Vec<(String, i32)> {
    let entries = MSG_C
        .lines()
        .filter_map(|line| line.strip_prefix(prefix)?.split_once("), "));
    let bits = |text: &str| match text.split([' ', '}']).next().unwrap() {
        "GENTITYNUM_BITS" => 10,
        "MAX_POWERUPS" => 16,
        number => number.parse().unwrap(),
    };
    entries
        .map(|(name, rest)| (name.to_owned(), bits(rest)))
        .collect()
}

fn ours(table: &[Field]) -> Vec<(String, i32)> {
    let bits = |coding| match coding {
        Coding::Float => 0,
        Coding::Unsigned(bits) => i32::from(bits),
        Coding::Signed(bits) => -i32::from(bits),
    };
    table
        .iter()
        .map(|f| (f.name.to_str().unwrap().to_owned(), bits(f.coding)))
        .collect()
}

#[test]
fn field_order_and_sizes() {
    assert_eq!(ours(&entity::FIELDS), fields("{ NETF("));
    assert_eq!(ours(&player::FIELDS), fields("{ PSF("));
}
