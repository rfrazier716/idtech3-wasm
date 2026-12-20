use abi::Word;

/// A QVM instruction. The discriminant is its byte in the bytecode.
///
/// Suffixes: `I` signed, `U` unsigned, `F` float.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Opcode {
    Undef = 0,
    Ignore,
    Break,
    Enter,
    Leave,
    Call,
    Push,
    Pop,
    Const,
    Local,
    Jump,
    Eq,
    Ne,
    LtI,
    LeI,
    GtI,
    GeI,
    LtU,
    LeU,
    GtU,
    GeU,
    EqF,
    NeF,
    LtF,
    LeF,
    GtF,
    GeF,
    Load1,
    Load2,
    Load4,
    Store1,
    Store2,
    Store4,
    Arg,
    BlockCopy,
    Sex8,
    Sex16,
    NegI,
    Add,
    Sub,
    DivI,
    DivU,
    ModI,
    ModU,
    MulI,
    MulU,
    BAnd,
    BOr,
    BXor,
    BCom,
    Lsh,
    RshI,
    RshU,
    NegF,
    AddF,
    SubF,
    DivF,
    MulF,
    CvIF,
    CvFI,
}

/// What follows an opcode byte in the bytecode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OperandKind {
    /// Nothing; any inputs come from the operand stack.
    None,
    /// One unsigned byte.
    Byte,
    /// A little-endian word used as it is.
    Word,
    /// A little-endian word holding the index of an instruction, not a
    /// byte offset. The loader has to resolve it.
    Instruction,
}

impl OperandKind {
    /// Bytes the operand takes in the bytecode.
    pub const fn encoded_len(self) -> usize {
        match self {
            Self::None => 0,
            Self::Byte => 1,
            Self::Word | Self::Instruction => size_of::<Word>(),
        }
    }
}

impl Opcode {
    /// Every instruction, in bytecode order.
    pub const ALL: [Self; 60] = [
        Self::Undef,
        Self::Ignore,
        Self::Break,
        Self::Enter,
        Self::Leave,
        Self::Call,
        Self::Push,
        Self::Pop,
        Self::Const,
        Self::Local,
        Self::Jump,
        Self::Eq,
        Self::Ne,
        Self::LtI,
        Self::LeI,
        Self::GtI,
        Self::GeI,
        Self::LtU,
        Self::LeU,
        Self::GtU,
        Self::GeU,
        Self::EqF,
        Self::NeF,
        Self::LtF,
        Self::LeF,
        Self::GtF,
        Self::GeF,
        Self::Load1,
        Self::Load2,
        Self::Load4,
        Self::Store1,
        Self::Store2,
        Self::Store4,
        Self::Arg,
        Self::BlockCopy,
        Self::Sex8,
        Self::Sex16,
        Self::NegI,
        Self::Add,
        Self::Sub,
        Self::DivI,
        Self::DivU,
        Self::ModI,
        Self::ModU,
        Self::MulI,
        Self::MulU,
        Self::BAnd,
        Self::BOr,
        Self::BXor,
        Self::BCom,
        Self::Lsh,
        Self::RshI,
        Self::RshU,
        Self::NegF,
        Self::AddF,
        Self::SubF,
        Self::DivF,
        Self::MulF,
        Self::CvIF,
        Self::CvFI,
    ];

    /// `None` if the byte is not an instruction.
    pub fn from_byte(byte: u8) -> Option<Self> {
        Self::ALL.get(usize::from(byte)).copied()
    }

    pub const fn operand(self) -> OperandKind {
        match self {
            Self::Enter | Self::Leave | Self::Const | Self::Local | Self::BlockCopy => {
                OperandKind::Word
            }
            Self::Eq
            | Self::Ne
            | Self::LtI
            | Self::LeI
            | Self::GtI
            | Self::GeI
            | Self::LtU
            | Self::LeU
            | Self::GtU
            | Self::GeU
            | Self::EqF
            | Self::NeF
            | Self::LtF
            | Self::LeF
            | Self::GtF
            | Self::GeF => OperandKind::Instruction,
            Self::Arg => OperandKind::Byte,
            _ => OperandKind::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_pinned() {
        assert_eq!(Opcode::ALL.len(), 60);
        for (i, op) in Opcode::ALL.into_iter().enumerate() {
            assert_eq!(op as usize, i);
        }
        for (op, value) in [
            (Opcode::Undef, 0),
            (Opcode::Enter, 3),
            (Opcode::Const, 8),
            (Opcode::Eq, 11),
            (Opcode::GeF, 26),
            (Opcode::Load1, 27),
            (Opcode::Arg, 33),
            (Opcode::BlockCopy, 34),
            (Opcode::NegI, 37),
            (Opcode::Lsh, 50),
            (Opcode::CvFI, 59),
        ] {
            assert_eq!(op as u8, value, "{op:?}");
        }
    }

    #[test]
    fn bytes_outside_the_set_are_rejected() {
        assert_eq!(Opcode::from_byte(59), Some(Opcode::CvFI));
        assert_eq!(Opcode::from_byte(60), None);
        assert_eq!(Opcode::from_byte(255), None);
    }

    #[test]
    fn jumps_and_calls_take_their_target_from_the_stack() {
        assert_eq!(Opcode::Jump.operand(), OperandKind::None);
        assert_eq!(Opcode::Call.operand(), OperandKind::None);
    }
}
