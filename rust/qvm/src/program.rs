use alloc::vec::Vec;

use crate::{LoadError, Opcode, OperandKind};

/// Verified code, decoded to words: each instruction is its opcode followed
/// by its operand, if it has one, with branch targets already resolved.
///
/// Positions in `words` are observable. The guest's return addresses are
/// such positions, they live in guest memory, and a guest that reads an
/// uninitialized local sees what an earlier call left there. So the
/// numbering is part of the contract, though nothing else here is.
pub struct Program {
    words: Vec<u32>,
    /// Position in `words` of every instruction. Calls and computed jumps
    /// name instructions by index.
    starts: Vec<u32>,
}

impl Program {
    /// No instructions: the unloaded module's program.
    pub fn empty() -> Self {
        Program {
            words: Vec::new(),
            starts: Vec::new(),
        }
    }

    /// Decodes and verifies `count` instructions of a module's code segment.
    /// What follows them is padding.
    pub fn load(code: &[u8], count: u32) -> Result<Self, LoadError> {
        // Every instruction takes at least a byte, so a larger count is a
        // lie; do not allocate for it.
        if count as usize > code.len() {
            return Err(LoadError::Truncated {
                at: code.len() as u32,
            });
        }
        let mut words = Vec::with_capacity(code.len().min(2 * count as usize));
        let mut starts = Vec::with_capacity(count as usize);
        let mut rest = code;
        for at in 0..count {
            let truncated = LoadError::Truncated { at };
            let (&byte, tail) = rest.split_first().ok_or(truncated)?;
            let op = Opcode::from_byte(byte).ok_or(LoadError::UnknownOpcode { at, byte })?;
            let (operand, tail) = tail
                .split_at_checked(op.operand().encoded_len())
                .ok_or(truncated)?;
            rest = tail;
            starts.push(words.len() as u32);
            words.push(u32::from(byte));
            match *operand {
                [] => {}
                [b] => words.push(u32::from(b)),
                _ => words.push(operand.iter().rev().fold(0, |w, &b| w << 8 | u32::from(b))),
            }
        }
        for (at, &start) in starts.iter().enumerate() {
            let [op, operand, ..] = &mut words[start as usize..] else {
                break;
            };
            if Opcode::from_byte(*op as u8).map(Opcode::operand) == Some(OperandKind::Instruction) {
                let target = *operand;
                *operand = *starts.get(target as usize).ok_or(LoadError::BranchTarget {
                    at: at as u32,
                    target,
                })?;
            }
        }
        Ok(Self { words, starts })
    }

    /// The word at a position, or `None` past the end.
    #[inline(always)]
    pub(crate) fn word(&self, position: u32) -> Option<u32> {
        self.words.get(position as usize).copied()
    }

    /// Where an instruction starts, given its index.
    #[inline(always)]
    pub(crate) fn start_of(&self, instruction: u32) -> Option<u32> {
        self.starts.get(instruction as usize).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONST: u8 = Opcode::Const as u8;
    const EQ: u8 = Opcode::Eq as u8;
    const ADD: u8 = Opcode::Add as u8;
    const ARG: u8 = Opcode::Arg as u8;

    #[test]
    fn branch_targets_become_positions() {
        // const 0x04030201; arg 200; add; eq -> 2
        let code = [CONST, 1, 2, 3, 4, ARG, 200, ADD, EQ, 2, 0, 0, 0];
        let p = Program::load(&code, 4).unwrap();
        assert_eq!(p.starts, [0, 2, 4, 5]);
        assert_eq!(p.words[..4], [CONST.into(), 0x0403_0201, ARG.into(), 200]);
        assert_eq!(p.words[4..], [ADD.into(), EQ.into(), 4]);
    }

    #[test]
    fn bad_code_is_refused() {
        let error = |code: &[u8], count| Program::load(code, count).err();
        assert_eq!(
            error(&[ADD, 60], 2),
            Some(LoadError::UnknownOpcode { at: 1, byte: 60 })
        );
        assert_eq!(
            error(&[ADD, CONST, 1, 2, 3], 2),
            Some(LoadError::Truncated { at: 1 })
        );
        assert_eq!(
            error(&[ADD], u32::MAX),
            Some(LoadError::Truncated { at: 1 })
        );
        assert_eq!(
            error(&[EQ, 1, 0, 0, 0], 1),
            Some(LoadError::BranchTarget { at: 0, target: 1 })
        );
        assert_eq!(error(&[ADD, 255, 255], 1), None); // padding
    }
}
