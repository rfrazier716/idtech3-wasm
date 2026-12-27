//! Calls into a guest as the host makes them: traps, nested calls, calls
//! that are dropped, and faults. Comparison with the C interpreter is the job
//! of `harness/checks/qvm-runtime`.
use abi::{VMMAIN_ARGS, Word};
use qvm::{Activation, Exit, Fault, GuestMemory, Opcode, Program};

const SIZE: u32 = 1 << 16;
const FRAME: i32 = 32;

fn program(code: &[(Opcode, i32)]) -> Program {
    let mut bytes = Vec::new();
    for &(op, operand) in code {
        bytes.push(op as u8);
        bytes.extend(&operand.to_le_bytes()[..op.operand().encoded_len()]);
    }
    Program::load(&bytes, code.len() as u32).unwrap()
}

/// `vmMain(n)`: 10 * trap6(n) + n
fn asks_host() -> Program {
    program(&[
        (Opcode::Enter, FRAME),
        (Opcode::Local, FRAME + 8),
        (Opcode::Load4, 0),
        (Opcode::Arg, 8),
        (Opcode::Const, -7),
        (Opcode::Call, 0),
        (Opcode::Const, 10),
        (Opcode::MulI, 0),
        (Opcode::Local, FRAME + 8),
        (Opcode::Load4, 0),
        (Opcode::Add, 0),
        (Opcode::Leave, FRAME),
    ])
}

struct Guest {
    program: Program,
    data: Vec<u8>,
}

impl Guest {
    fn new(program: Program) -> Self {
        Self {
            program,
            data: vec![0; GuestMemory::allocation(SIZE)],
        }
    }

    fn enter(&mut self, stack_top: u32, n: i32) -> Activation {
        let mut args = [Word::default(); VMMAIN_ARGS];
        args[0] = Word::from_i32(n);
        Activation::enter(
            &mut GuestMemory::new(&mut self.data).unwrap(),
            stack_top,
            &args,
        )
        .unwrap()
    }

    fn run(&mut self, call: &mut Activation) -> Result<Exit, Fault> {
        call.run(
            &self.program,
            &mut GuestMemory::new(&mut self.data).unwrap(),
        )
    }

    fn answer(&mut self, call: &mut Activation, result: i32) -> Result<Exit, Fault> {
        let memory = GuestMemory::new(&mut self.data).unwrap();
        call.answer(&memory, Word::from_i32(result))?;
        self.run(call)
    }

    fn word(&self, address: u32) -> i32 {
        let at = address as usize;
        i32::from_le_bytes(self.data[at..at + 4].try_into().unwrap())
    }
}

fn trap(exit: Result<Exit, Fault>) -> (u32, u32) {
    match exit {
        Ok(Exit::Trap { args, stack_top }) => (args, stack_top),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_trap_suspends_and_its_result_resumes() {
    let mut guest = Guest::new(asks_host());
    let mut call = guest.enter(SIZE, 3);
    let (args, _) = trap(guest.run(&mut call));
    assert_eq!((guest.word(args), guest.word(args + 4)), (6, 3));
    assert_eq!(
        guest.answer(&mut call, 5),
        Ok(Exit::Return(Word::from_i32(53)))
    );
}

#[test]
fn counted_run_counts_instructions_and_traps() {
    let mut guest = Guest::new(asks_host());
    let mut call = guest.enter(SIZE, 3);
    // Uncounted first: counters stay zero.
    let mut plain = guest.enter(SIZE, 3);
    trap(guest.run(&mut plain));
    assert_eq!(plain.counters(), (0, 0));

    let exit = call.run_counted(
        &guest.program,
        &mut GuestMemory::new(&mut guest.data).unwrap(),
    );
    trap(exit);
    // Enter, Local, Load4, Arg, Const, Call: six dispatched.
    assert_eq!(call.counters(), (6, 1));
    let memory = GuestMemory::new(&mut guest.data).unwrap();
    call.answer(&memory, Word::from_i32(5)).unwrap();
    let exit = call.run_counted(
        &guest.program,
        &mut GuestMemory::new(&mut guest.data).unwrap(),
    );
    assert_eq!(exit, Ok(Exit::Return(Word::from_i32(53))));
    // The remaining six instructions, no further traps.
    assert_eq!(call.counters(), (12, 1));
}

#[test]
fn nested_calls_do_not_disturb_the_outer_one() {
    let mut guest = Guest::new(asks_host());
    let mut outer = guest.enter(SIZE, 1);
    let (_, stack_top) = trap(guest.run(&mut outer));
    let mut inner = guest.enter(stack_top, 2);
    trap(guest.run(&mut inner));
    assert_eq!(
        guest.answer(&mut inner, 7),
        Ok(Exit::Return(Word::from_i32(72)))
    );
    assert_eq!(
        guest.answer(&mut outer, 72),
        Ok(Exit::Return(Word::from_i32(721)))
    );
}

#[test]
fn dropped_calls_leave_the_guest_usable() {
    let mut guest = Guest::new(asks_host());
    let mut outer = guest.enter(SIZE, 1);
    let (_, stack_top) = trap(guest.run(&mut outer));
    let mut inner = guest.enter(stack_top, 2);
    trap(guest.run(&mut inner));
    let _ = (inner, outer); // dropped calls: moved out, guest stays usable
    let mut call = guest.enter(SIZE, 4);
    trap(guest.run(&mut call));
    assert_eq!(
        guest.answer(&mut call, 1),
        Ok(Exit::Return(Word::from_i32(14)))
    );
}

#[test]
fn faults_are_values() {
    use Opcode::*;
    let fault = |body: &[(Opcode, i32)]| {
        let code = [&[(Enter, FRAME)], body, &[(Leave, FRAME)]].concat();
        let mut guest = Guest::new(program(&code));
        let mut call = guest.enter(SIZE, 0);
        guest.run(&mut call).unwrap_err()
    };
    for op in [DivI, DivU, ModI, ModU] {
        assert_eq!(
            fault(&[(Const, 1), (Const, 0), (op, 0)]),
            Fault::DivideByZero(op)
        );
    }
    assert_eq!(fault(&[(Const, 99), (Call, 0)]), Fault::Target(Call));
    assert_eq!(fault(&[(Const, -1), (Jump, 0)]), Fault::Target(Jump));
    assert_eq!(
        fault(&[(Const, 0), (Const, 0), (BlockCopy, SIZE as i32)]),
        Fault::BlockCopy
    );
    assert_eq!(
        fault(&[]),
        Fault::Unbalanced {
            bottom: 0xDEAD_BEEF,
            height: 0
        }
    );
    assert_eq!(
        fault(&[(Enter, 1 << 20), (Const, 0), (Call, 0)]),
        Fault::ProgramStack
    );
    let mut endless = Guest::new(program(&[(Enter, FRAME)]));
    let mut call = endless.enter(SIZE, 0);
    assert_eq!(endless.run(&mut call), Err(Fault::NotAnInstruction));
}

/// Desktop Quake 3 truncates; the Wasm build of the C engine rounds.
#[test]
fn float_to_int_rounds_ties_to_even_and_saturates() {
    let mut guest = Guest::new(program(&[
        (Opcode::Enter, FRAME),
        (Opcode::Local, FRAME + 8),
        (Opcode::Load4, 0),
        (Opcode::CvFI, 0),
        (Opcode::Leave, FRAME),
    ]));
    let mut convert = |x: f32| {
        let mut call = guest.enter(SIZE, x.to_bits() as i32);
        match guest.run(&mut call) {
            Ok(Exit::Return(word)) => word.as_i32(),
            other => panic!("{other:?}"),
        }
    };
    for x in [
        0.5,
        1.5,
        2.5,
        -0.5,
        -1.5,
        0.499_999_97,
        8_388_607.5,
        1e20,
        -1e20,
        f32::NAN,
    ] {
        assert_eq!(convert(x), x.round_ties_even() as i32, "{x}");
    }
    // Every 4099th bit pattern.
    for bits in (0..=u32::MAX).step_by(4099) {
        let x = f32::from_bits(bits);
        assert_eq!(convert(x), x.round_ties_even() as i32, "{bits:#x}");
    }
}
