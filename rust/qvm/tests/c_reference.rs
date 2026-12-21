//! The C sources are the spec: the instruction numbering must match
//! `opcode_t`, and the operands what `VM_PrepareInterpreter` decodes.
use qvm::{Opcode, OperandKind};

const VM_LOCAL: &str = include_str!("../../../engine/code/qcommon/vm_local.h");
const INTERPRETER: &str = include_str!("../../../engine/code/qcommon/vm_interpreted.c");

fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let (_, rest) = text.split_once(start).expect(start);
    rest.split_once(end).expect(end).0
}

/// `OP_BLOCK_COPY` and `BlockCopy` both become `BLOCKCOPY`.
fn rust_name(op: Opcode) -> String {
    format!("{op:?}").to_uppercase()
}

fn c_name(token: &str) -> Option<String> {
    Some(token.trim().strip_prefix("OP_")?.replace('_', ""))
}

fn c_opcodes() -> Vec<String> {
    between(VM_LOCAL, "typedef enum {", "} opcode_t;")
        .lines()
        .map(|line| line.split("//").next().unwrap())
        .flat_map(|line| line.split(','))
        .filter_map(c_name)
        .collect()
}

/// The instructions of a run of `case OP_X:` labels.
fn cases(text: &str) -> Vec<String> {
    text.split("case ")
        .filter_map(|s| c_name(s.split(':').next().unwrap()))
        .collect()
}

#[test]
fn numbering_matches_opcode_t() {
    let ours: Vec<_> = Opcode::ALL.into_iter().map(rust_name).collect();
    assert_eq!(ours, c_opcodes());
}

#[test]
fn operands_match_what_the_c_loader_decodes() {
    let loader = between(
        INTERPRETER,
        "void VM_PrepareInterpreter(",
        "#define\tDEBUGSTR",
    );
    let (decode, translate) = loader
        .split_once("int_pc = 0;\n\tinstruction = 0;")
        .unwrap();
    let decode = between(decode, "switch ( op ) {", "default:");
    let (words, bytes) = decode.split_once("loadWord").unwrap();
    let (words, bytes) = (cases(words), cases(bytes));
    let targets = cases(between(
        translate,
        "switch ( op ) {",
        "Jump to invalid instruction",
    ));
    assert_eq!((words.len(), bytes.len(), targets.len()), (21, 1, 16));

    for op in Opcode::ALL {
        let name = rust_name(op);
        let expected = if targets.contains(&name) {
            OperandKind::Instruction
        } else if words.contains(&name) {
            OperandKind::Word
        } else if bytes.contains(&name) {
            OperandKind::Byte
        } else {
            OperandKind::None
        };
        assert_eq!(op.operand(), expected, "{op:?}");
        let len = if words.contains(&name) {
            4
        } else {
            usize::from(bytes.contains(&name))
        };
        assert_eq!(op.operand().encoded_len(), len, "{op:?}");
    }
}
