//! Drive a .qvm through rust/qvm with a stub trap sink.
//!
//! Usage:
//!   runner <file.qvm> [command arg0 arg1]...   drive and print transcript
//!   runner --bench <file.qvm> <frames> <reps>  time command 106
//!   runner --cgame-move <file.qvm>             cgame movement fixture drive
//!   runner --pushcube <file.qvm> <thinks>      push-cube game sink drive
//!   runner --pushcube-cgame <file.qvm> <frames>  push-cube cgame sink
//!   runner --pushcube-ui <file.qvm>            UI scaffold drive
//!
//! Trap sink: trap_Print (0), trap_Error (1, drops activation),
//! trap_GetUsercmd (36), memset/memcpy (100/101), shared
//! sqrt/floor/ceil (106/110/111), and the
//! probe-only reenter trap (900), answered by running a nested vmMain
//! activation (command 200) on the same module before answering the
//! outer trap. That is the reentrancy test: guest state taken by the
//! outer handler must survive, and the nested handler must not see it.
#![forbid(unsafe_code)]

mod cgame_move;
mod pushcube;
mod pushcube_cgame;

use abi::{Word, VMMAIN_ARGS};
use qvm::{Activation, Exit, GuestMemory, Module};

fn read_cstr(mem: &GuestMemory, addr: u32) -> String {
    let mut s = Vec::new();
    let mut a = addr;
    loop {
        let b = mem.host_byte(a);
        if b == 0 || s.len() > 4096 {
            break;
        }
        s.push(b);
        a += 1;
    }
    String::from_utf8_lossy(&s).into_owned()
}

fn word_at(mem: &GuestMemory, addr: u32) -> i32 {
    let d = mem.host_data();
    let at = (addr as usize) & (d.len() - 1);
    i32::from_le_bytes(d[at..at + 4].try_into().unwrap())
}

/// Drive one activation. `depth` guards the reenter trap recursion.
fn drive(
    module: &mut Module,
    command: i32,
    arg0: i32,
    arg1: i32,
    depth: u32,
) -> (Vec<String>, Option<i32>) {
    let mut log = Vec::new();
    let mut args = [Word::from_i32(0); VMMAIN_ARGS];
    args[0] = Word::from_i32(command);
    args[1] = Word::from_i32(arg0);
    args[2] = Word::from_i32(arg1);
    let size = module.memory_size();
    // The nested activation needs the same program and data. Split the
    // borrows by taking raw pointers is not an option; instead the
    // reenter trap is answered by a second Activation over a second
    // GuestMemory view of the same data, which is exactly how the
    // engine's nested vmMain shares guest memory. rust/qvm's
    // Activation::enter takes &mut GuestMemory; nested enter while the
    // outer activation is suspended at a trap is the supported shape
    // (the outer activation holds no memory borrow between run calls).
    let (program, data) = module.program_and_data_mut();
    let mut mem = GuestMemory::new(data).expect("guest memory");
    let mut act = Activation::enter(&mut mem, size, &args).expect("enter");
    for _ in 0..10_000_000 {
        match act.run(program, &mut mem) {
            Ok(Exit::Return(w)) => {
                log.push(format!("return {}", w.as_i32()));
                return (log, Some(w.as_i32()));
            }
            Ok(Exit::Trap {
                args: trap_args,
                stack_top,
            }) => {
                let number = word_at(&mem, trap_args);
                let a1 = word_at(&mem, trap_args + 4);
                let a2 = word_at(&mem, trap_args + 8);
                let a3 = word_at(&mem, trap_args + 12);
                let result = match number {
                    0 => {
                        log.push(format!("trap_Print {:?}", read_cstr(&mem, a1 as u32)));
                        0
                    }
                    1 => {
                        log.push(format!("trap_Error {:?}", read_cstr(&mem, a1 as u32)));
                        return (log, None);
                    }
                    36 => {
                        log.push(format!("trap_GetUsercmd client={a1} cmd=0x{a2:x}"));
                        let base = a2 as usize;
                        let d = mem.host_data_mut();
                        d[base..base + 4].copy_from_slice(&5000i32.to_le_bytes());
                        d[base + 21] = 127; // forwardmove
                        0
                    }
                    // memset/memcpy traps (100/101 in every family):
                    // the translator outlines memory.fill/copy onto
                    // these, so the generic sink answers them like
                    // the push-cube sinks do. Forward byte copy for
                    // memcpy, matching the engine trap; overlap is
                    // the guest helper's backward loop, not ours.
                    100 => {
                        let base = a1 as usize;
                        let n = a3.max(0) as usize;
                        for b in &mut mem.host_data_mut()[base..base + n] {
                            *b = a2 as u8;
                        }
                        0
                    }
                    101 => {
                        let (dst, src, n) =
                            (a1 as usize, a2 as usize, a3.max(0) as usize);
                        for i in 0..n {
                            let byte = mem.host_data()[src + i];
                            mem.host_data_mut()[dst + i] = byte;
                        }
                        0
                    }
                    106 => f32::from_bits(a1 as u32).sqrt().to_bits() as i32,
                    110 => f32::from_bits(a1 as u32).floor().to_bits() as i32,
                    111 => f32::from_bits(a1 as u32).ceil().to_bits() as i32,
                    900 => {
                        // Probe reenter: nested vmMain(200) on the same
                        // guest memory while this activation is suspended.
                        assert!(depth < 4, "reenter trap recursion");
                        let mut nested_args = [Word::from_i32(0); VMMAIN_ARGS];
                        nested_args[0] = Word::from_i32(200);
                        // The nested program stack must start below
                        // the outer activation's frames: stack_top
                        // from the trap exit, not the memory size.
                        // Starting at the top overwrites the outer
                        // handler's frame slots, which the bigstate
                        // fixture caught (its outer local read back
                        // as the nested result).
                        let mut nested = Activation::enter(&mut mem, stack_top, &nested_args)
                            .expect("nested enter");
                        let mut nested_result = None;
                        for _ in 0..1_000_000 {
                            match nested.run(program, &mut mem) {
                                Ok(Exit::Return(w)) => {
                                    nested_result = Some(w.as_i32());
                                    break;
                                }
                                Ok(Exit::Trap { args: ta, .. }) => {
                                    let n = word_at(&mem, ta);
                                    let x = word_at(&mem, ta + 4);
                                    let r = match n {
                                        0 => {
                                            log.push(format!(
                                                "nested trap_Print {:?}",
                                                read_cstr(&mem, x as u32)
                                            ));
                                            0
                                        }
                                        1 => {
                                            log.push(format!(
                                                "nested trap_Error {:?}",
                                                read_cstr(&mem, x as u32)
                                            ));
                                            return (log, None);
                                        }
                                        _ => 0,
                                    };
                                    nested
                                        .answer(&mem, Word::from_i32(r))
                                        .expect("nested answer");
                                }
                                Err(e) => {
                                    log.push(format!("nested fault {e:?}"));
                                    return (log, None);
                                }
                            }
                        }
                        let value = nested_result.expect("nested activation returned");
                        log.push(format!("trap_ProbeReenter nested vmMain(200) -> {value}"));
                        value
                    }
                    n => {
                        log.push(format!("trap_unknown {n} args {a1} {a2}"));
                        0
                    }
                };
                act.answer(&mem, Word::from_i32(result)).expect("answer");
            }
            Err(e) => {
                log.push(format!("fault {e:?}"));
                return (log, None);
            }
        }
    }
    log.push("trap limit exceeded".into());
    (log, None)
}

/// Drive the UI scaffold through every uiExport_t command plus an
/// unknown one. The UI family swaps the first two trap numbers
/// relative to game/cgame: trap_Error is 0, trap_Print is 1.
fn run_ui(module: &mut Module) {
    println!("memory_size {}", module.memory_size());
    for (cmd, a0, a1) in [
        (0, 0, 0),    // UI_GETAPIVERSION
        (1, 0, 0),    // UI_INIT
        (5, 1000, 0), // UI_REFRESH
        (6, 0, 0),    // UI_IS_FULLSCREEN
        (7, 1, 0),    // UI_SET_ACTIVE_MENU
        (3, 65, 0),   // UI_KEY_EVENT
        (4, 3, -2),   // UI_MOUSE_EVENT
        (8, 1000, 0), // UI_CONSOLE_COMMAND
        (9, 0, 0),    // UI_DRAW_CONNECT_SCREEN
        (10, 0, 0),   // UI_HASUNIQUECDKEY
        (999, 0, 0),  // unknown
        (2, 0, 0),    // UI_SHUTDOWN
        (0, 0, 0),    // UI_GETAPIVERSION again
    ] {
        let mut args = [Word::from_i32(0); VMMAIN_ARGS];
        args[0] = Word::from_i32(cmd);
        args[1] = Word::from_i32(a0);
        args[2] = Word::from_i32(a1);
        let size = module.memory_size();
        let (program, data) = module.program_and_data_mut();
        let mut mem = GuestMemory::new(data).expect("guest memory");
        let mut act = Activation::enter(&mut mem, size, &args).expect("enter");
        let mut ret = None;
        for _ in 0..1_000_000 {
            match act.run(program, &mut mem) {
                Ok(Exit::Return(w)) => {
                    ret = Some(w.as_i32());
                    break;
                }
                Ok(Exit::Trap { args: trap_args, .. }) => {
                    let number = word_at(&mem, trap_args);
                    let x = word_at(&mem, trap_args + 4);
                    let y = word_at(&mem, trap_args + 8);
                    let z = word_at(&mem, trap_args + 12);
                    let result = match number {
                        0 => {
                            println!("  trap_Error {:?}", read_cstr(&mem, x as u32));
                            break;
                        }
                        1 => {
                            println!("  trap_Print {:?}", read_cstr(&mem, x as u32));
                            0
                        }
                        // memset/memcpy, as in the generic sink:
                        // outlined memory.fill/copy land here.
                        100 => {
                            let base = x as usize;
                            let n = z.max(0) as usize;
                            for b in &mut mem.host_data_mut()[base..base + n] {
                                *b = y as u8;
                            }
                            0
                        }
                        101 => {
                            let (dst, src, n) =
                                (x as usize, y as usize, z.max(0) as usize);
                            for i in 0..n {
                                let byte = mem.host_data()[src + i];
                                mem.host_data_mut()[dst + i] = byte;
                            }
                            0
                        }
                        n => {
                            println!("  trap_unknown {n}");
                            0
                        }
                    };
                    act.answer(&mem, Word::from_i32(result)).expect("answer");
                }
                Err(e) => {
                    println!("  fault {e:?}");
                    break;
                }
            }
        }
        println!("vmMain({cmd},{a0},{a1}) -> {ret:?}");
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    if argv.len() > 1 && argv[1] == "--bench" {
        let image = std::fs::read(&argv[2]).expect("read qvm");
        let frames: i32 = argv[3].parse().unwrap();
        let reps: u32 = argv[4].parse().unwrap();
        let mut best = f64::INFINITY;
        let mut checksum = None;
        for _ in 0..reps {
            let mut module = Module::load(&image).expect("Module::load");
            let start = std::time::Instant::now();
            let (_log, ret) = drive(&mut module, 106, frames, 0, 0);
            let elapsed = start.elapsed().as_secs_f64();
            best = best.min(elapsed);
            checksum = ret;
        }
        println!(
            "bench frames={frames} reps={reps} best_s={best:.6} checksum={checksum:?} entity_frames_per_s={:.0}",
            (frames as f64 * 1024.0) / best
        );
        return;
    }
    if argv.len() > 1 && argv[1] == "--cgame-move" {
        let image = std::fs::read(&argv[2]).expect("read qvm");
        let mut module = Module::load(&image).expect("Module::load");
        cgame_move::run(&mut module);
        return;
    }
    if argv.len() > 1 && argv[1] == "--pushcube" {
        let image = std::fs::read(&argv[2]).expect("read qvm");
        let thinks: i32 = argv[3].parse().unwrap();
        let mut module = Module::load(&image).expect("Module::load");
        pushcube::run(&mut module, thinks);
        return;
    }
    if argv.len() > 1 && argv[1] == "--pushcube-cgame" {
        let image = std::fs::read(&argv[2]).expect("read qvm");
        let frames: i32 = argv[3].parse().unwrap();
        let mut module = Module::load(&image).expect("Module::load");
        pushcube_cgame::run(&mut module, frames);
        return;
    }
    if argv.len() > 1 && argv[1] == "--pushcube-ui" {
        let image = std::fs::read(&argv[2]).expect("read qvm");
        let mut module = Module::load(&image).expect("Module::load");
        run_ui(&mut module);
        return;
    }
    let image = std::fs::read(&argv[1]).expect("read qvm");
    let mut module = Module::load(&image).expect("Module::load");
    println!("memory_size {}", module.memory_size());
    for chunk in argv[2..].chunks(3) {
        let cmd: i32 = chunk[0].parse().unwrap();
        let a0: i32 = chunk.get(1).map(|s| s.parse().unwrap()).unwrap_or(0);
        let a1: i32 = chunk.get(2).map(|s| s.parse().unwrap()).unwrap_or(0);
        let (log, ret) = drive(&mut module, cmd, a0, a1, 0);
        println!("vmMain({cmd},{a0},{a1}) -> {ret:?}");
        for line in log {
            println!("  {line}");
        }
    }
}
