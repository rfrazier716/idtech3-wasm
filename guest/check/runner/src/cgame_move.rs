//! Cgame movement fixture trap sink: just enough CM traps to drive
//! guest/movement-cgame-fixture through rust/qvm. The world is the
//! same AABB set as the qvm-movement host parity test (push-cube
//! room, platform, cube brush model 1), swept with the slab method,
//! so the fixture checksum must match the host parity checksum bit
//! for bit. Trap numbers are the cgame family: print 0, error 1,
//! CM_InlineModel 20, CM_PointContents 23,
//! CM_TransformedPointContents 24, CM_BoxTrace 25,
//! CM_TransformedBoxTrace 26, SnapVector 71, sqrt 106, floor 107,
//! ceil 108.

use crate::{read_cstr, word_at};
use abi::{Word, VMMAIN_ARGS};
use qvm::{Activation, Exit, GuestMemory, Module};

const CONTENTS_SOLID: i32 = 1;
const CUBE_MODEL: i32 = 1;
const CUBE_HALF: f32 = 32.0;

#[derive(Clone, Copy)]
struct Box3 {
    contents: i32,
    mins: [f32; 3],
    maxs: [f32; 3],
}

fn world_boxes() -> Vec<Box3> {
    let s = CONTENTS_SOLID;
    vec![
        Box3 {
            contents: s,
            mins: [-272.0, -272.0, -16.0],
            maxs: [272.0, 272.0, 0.0],
        },
        Box3 {
            contents: s,
            mins: [-272.0, -272.0, 256.0],
            maxs: [272.0, 272.0, 272.0],
        },
        Box3 {
            contents: s,
            mins: [256.0, -272.0, -16.0],
            maxs: [272.0, 272.0, 272.0],
        },
        Box3 {
            contents: s,
            mins: [-272.0, -272.0, -16.0],
            maxs: [-256.0, 272.0, 272.0],
        },
        Box3 {
            contents: s,
            mins: [-272.0, 256.0, -16.0],
            maxs: [272.0, 272.0, 272.0],
        },
        Box3 {
            contents: s,
            mins: [-272.0, -272.0, -16.0],
            maxs: [272.0, -256.0, 272.0],
        },
        Box3 {
            contents: s,
            mins: [80.0, -64.0, 0.0],
            maxs: [160.0, 64.0, 24.0],
        },
    ]
}

fn cube_box(origin: [f32; 3]) -> Box3 {
    Box3 {
        contents: -1,
        mins: [
            origin[0] - CUBE_HALF,
            origin[1] - CUBE_HALF,
            origin[2] - CUBE_HALF,
        ],
        maxs: [
            origin[0] + CUBE_HALF,
            origin[1] + CUBE_HALF,
            origin[2] + CUBE_HALF,
        ],
    }
}

struct Hit {
    allsolid: i32,
    startsolid: i32,
    fraction: f32,
    endpos: [f32; 3],
    normal: [f32; 3],
    contents: i32,
}

fn sweep(
    boxes: &[Box3],
    start: [f32; 3],
    mins: [f32; 3],
    maxs: [f32; 3],
    end: [f32; 3],
    mask: i32,
) -> Hit {
    let mut best = Hit {
        allsolid: 0,
        startsolid: 0,
        fraction: 1.0,
        endpos: end,
        normal: [0.0; 3],
        contents: 0,
    };
    for b in boxes {
        if b.contents & mask == 0 {
            continue;
        }
        let lo = [
            b.mins[0] - maxs[0],
            b.mins[1] - maxs[1],
            b.mins[2] - maxs[2],
        ];
        let hi = [
            b.maxs[0] - mins[0],
            b.maxs[1] - mins[1],
            b.maxs[2] - mins[2],
        ];
        if (0..3).all(|i| start[i] > lo[i] && start[i] < hi[i]) {
            if best.startsolid == 0 {
                best.startsolid = 1;
                best.allsolid = 1;
                best.fraction = 0.0;
                best.endpos = start;
                best.contents = b.contents;
            }
            continue;
        }
        if best.startsolid != 0 {
            continue;
        }
        let mut tmin = f32::NEG_INFINITY;
        let mut tmax = 1.0f32;
        let mut axis = usize::MAX;
        let mut sign = 0.0f32;
        let mut hit = true;
        for i in 0..3 {
            let d = end[i] - start[i];
            if d.abs() < 1e-9 {
                if start[i] < lo[i] || start[i] > hi[i] {
                    hit = false;
                    break;
                }
            } else {
                let inv = 1.0 / d;
                let mut t0 = (lo[i] - start[i]) * inv;
                let mut t1 = (hi[i] - start[i]) * inv;
                let mut s = -1.0f32;
                if t0 > t1 {
                    core::mem::swap(&mut t0, &mut t1);
                    s = 1.0;
                }
                if t0 >= tmin {
                    tmin = t0;
                    axis = i;
                    sign = s;
                }
                tmax = tmax.min(t1);
                if tmin > tmax {
                    hit = false;
                    break;
                }
            }
        }
        if hit && axis != usize::MAX && tmin >= 0.0 && tmin < best.fraction {
            best.fraction = tmin;
            best.contents = b.contents;
            best.normal = [0.0; 3];
            best.normal[axis] = sign;
            best.endpos = [
                start[0] + tmin * (end[0] - start[0]),
                start[1] + tmin * (end[1] - start[1]),
                start[2] + tmin * (end[2] - start[2]),
            ];
        }
    }
    best
}

fn point_contents(boxes: &[Box3], point: [f32; 3]) -> i32 {
    let mut contents = 0;
    for b in boxes {
        if (0..3).all(|i| point[i] >= b.mins[i] && point[i] <= b.maxs[i]) {
            contents |= b.contents;
        }
    }
    contents
}

fn read_vec3(mem: &GuestMemory, addr: u32) -> [f32; 3] {
    let base = addr as usize;
    let d = mem.host_data();
    let mut out = [0.0; 3];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = f32::from_le_bytes(d[base + 4 * i..base + 4 * i + 4].try_into().unwrap());
    }
    out
}

fn write_i32(mem: &mut GuestMemory, addr: usize, v: i32) {
    mem.host_data_mut()[addr..addr + 4].copy_from_slice(&v.to_le_bytes());
}

fn write_f32(mem: &mut GuestMemory, addr: usize, v: f32) {
    write_i32(mem, addr, v.to_bits() as i32);
}

fn write_trace(mem: &mut GuestMemory, results: usize, hit: &Hit) {
    write_i32(mem, results, hit.allsolid);
    write_i32(mem, results + 4, hit.startsolid);
    write_f32(mem, results + 8, hit.fraction);
    for i in 0..3 {
        write_f32(mem, results + 12 + 4 * i, hit.endpos[i]);
        write_f32(mem, results + 24 + 4 * i, hit.normal[i]);
    }
    write_f32(mem, results + 36, 0.0); // plane dist
    write_i32(mem, results + 44, 0); // surfaceFlags
    write_i32(mem, results + 48, hit.contents);
    write_i32(mem, results + 52, 0); // entityNum: composer assigns
}

/// Drive vmMain(0) once and print the transcript plus return value.
pub fn run(module: &mut Module) {
    println!("memory_size {}", module.memory_size());
    let size = module.memory_size();
    let (program, data) = module.program_and_data_mut();
    let mut mem = GuestMemory::new(data).expect("guest memory");
    let mut args = [Word::from_i32(0); VMMAIN_ARGS];
    args[0] = Word::from_i32(0);
    let mut act = Activation::enter(&mut mem, size, &args).expect("enter");
    for _ in 0..10_000_000 {
        match act.run(program, &mut mem) {
            Ok(Exit::Return(w)) => {
                println!("vmMain(0,0,0) -> Some({})", w.as_i32());
                return;
            }
            Ok(Exit::Trap {
                args: trap_args, ..
            }) => {
                let number = word_at(&mem, trap_args);
                let argv: Vec<i32> = (0..10).map(|n| word_at(&mem, trap_args + 4 * n)).collect();
                let a = |n: usize| argv[n];
                let result = match number {
                    0 => {
                        println!("  trap_Print {:?}", read_cstr(&mem, a(1) as u32));
                        0
                    }
                    1 => {
                        println!("  trap_Error {:?}", read_cstr(&mem, a(1) as u32));
                        println!("vmMain(0,0,0) -> None");
                        return;
                    }
                    20 => CUBE_MODEL, // trap_CM_InlineModel: handle is the index here
                    23 => point_contents(&world_boxes(), read_vec3(&mem, a(1) as u32)),
                    24 => {
                        let origin = read_vec3(&mem, a(3) as u32);
                        if a(2) == CUBE_MODEL {
                            point_contents(&[cube_box(origin)], read_vec3(&mem, a(1) as u32))
                        } else {
                            0
                        }
                    }
                    25 => {
                        // trap_CM_BoxTrace(results, start, end, mins, maxs, model, mask)
                        let boxes = if a(6) == 0 {
                            world_boxes()
                        } else if a(6) == CUBE_MODEL {
                            vec![cube_box([0.0; 3])]
                        } else {
                            Vec::new()
                        };
                        let hit = sweep(
                            &boxes,
                            read_vec3(&mem, a(2) as u32),
                            read_vec3(&mem, a(4) as u32),
                            read_vec3(&mem, a(5) as u32),
                            read_vec3(&mem, a(3) as u32),
                            a(7),
                        );
                        write_trace(&mut mem, a(1) as usize, &hit);
                        0
                    }
                    26 => {
                        // trap_CM_TransformedBoxTrace(results, start, end,
                        // mins, maxs, model, mask, origin, angles)
                        let origin = read_vec3(&mem, a(8) as u32);
                        let boxes = if a(6) == CUBE_MODEL {
                            vec![cube_box(origin)]
                        } else {
                            Vec::new()
                        };
                        let hit = sweep(
                            &boxes,
                            read_vec3(&mem, a(2) as u32),
                            read_vec3(&mem, a(4) as u32),
                            read_vec3(&mem, a(5) as u32),
                            read_vec3(&mem, a(3) as u32),
                            a(7),
                        );
                        write_trace(&mut mem, a(1) as usize, &hit);
                        0
                    }
                    71 => {
                        // trap_SnapVector
                        let base = a(1) as usize;
                        for i in 0..3 {
                            let v = read_vec3(&mem, (base + 4 * i) as u32)[0];
                            write_f32(&mut mem, base + 4 * i, v.round());
                        }
                        0
                    }
                    // memset/memcpy: outlined memory.fill/copy.
                    100 => {
                        let base = a(1) as usize;
                        let n = a(3).max(0) as usize;
                        for b in &mut mem.host_data_mut()[base..base + n] {
                            *b = a(2) as u8;
                        }
                        0
                    }
                    101 => {
                        let (dst, src, n) =
                            (a(1) as usize, a(2) as usize, a(3).max(0) as usize);
                        for i in 0..n {
                            let byte = mem.host_data()[src + i];
                            mem.host_data_mut()[dst + i] = byte;
                        }
                        0
                    }
                    106 => f32::from_bits(a(1) as u32).sqrt().to_bits() as i32,
                    107 => f32::from_bits(a(1) as u32).floor().to_bits() as i32,
                    108 => f32::from_bits(a(1) as u32).ceil().to_bits() as i32,
                    n => {
                        println!("  trap_unknown {n}");
                        0
                    }
                };
                act.answer(&mem, Word::from_i32(result)).expect("answer");
            }
            Err(e) => {
                println!("  fault {e:?}");
                println!("vmMain(0,0,0) -> None");
                return;
            }
        }
    }
    println!("trap limit exceeded");
}
