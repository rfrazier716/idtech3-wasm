//! The C headers are the spec: every constant must match them.
use abi::{DEFAULT_ENTITY_CAPACITY, EntityNum, TRAP_ARGS, VMMAIN_ARGS};

const Q_SHARED: &str = include_str!("../../../engine/code/qcommon/q_shared.h");
const VM_LOCAL: &str = include_str!("../../../engine/code/qcommon/vm_local.h");

/// The text of `#define NAME VALUE`, without comments.
fn define<'a>(header: &'a str, name: &str) -> &'a str {
    header
        .lines()
        .filter_map(|line| {
            line.strip_prefix("#define")?
                .trim_start()
                .strip_prefix(name)
        })
        .find(|rest| rest.starts_with([' ', '\t']))
        .map(|rest| rest.split("//").next().unwrap().trim())
        .unwrap_or_else(|| panic!("{name} not found"))
}

#[test]
fn call_sizes() {
    assert_eq!(define(VM_LOCAL, "MAX_VMMAIN_ARGS"), VMMAIN_ARGS.to_string());
    assert_eq!(
        define(VM_LOCAL, "MAX_VMSYSCALL_ARGS"),
        TRAP_ARGS.to_string()
    );
}

#[test]
fn entity_numbers() {
    let bits: u32 = define(Q_SHARED, "GENTITYNUM_BITS").parse().unwrap();
    assert_eq!(define(Q_SHARED, "MAX_GENTITIES"), "(1<<GENTITYNUM_BITS)");
    assert_eq!(DEFAULT_ENTITY_CAPACITY, 1 << bits);

    assert_eq!(define(Q_SHARED, "ENTITYNUM_NONE"), "(MAX_GENTITIES-1)");
    assert_eq!(EntityNum::NONE.get(), (1 << bits) - 1);
    assert_eq!(define(Q_SHARED, "ENTITYNUM_WORLD"), "(MAX_GENTITIES-2)");
    assert_eq!(EntityNum::WORLD.get(), (1 << bits) - 2);
}
