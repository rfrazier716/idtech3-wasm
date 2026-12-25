//! Compiles real botlib, the M3.7 adapter, and the stub
//! engine services (stubs.c) into one static archive for
//! the match-runner binary. Host-only harness tool: nothing
//! here enters the product build. Same source list and flags
//! as harness/bot-dry-run, at -O3 because this tool exists
//! to run many matches; no fast-math, so float behavior is
//! the compiler's strict IEEE lowering.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());

    let mut sources: Vec<PathBuf> = Vec::new();
    let botlib = root.join("engine/code/botlib");
    let mut entries: Vec<_> = std::fs::read_dir(&botlib)
        .expect("engine/code/botlib")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "c"))
        .collect();
    entries.sort();
    sources.extend(entries);
    sources.push(root.join("engine/code/server/sv_bot_rust.c"));
    sources.push(root.join("engine/code/qcommon/q_shared.c"));
    sources.push(root.join("engine/code/qcommon/q_math.c"));
    sources.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stubs.c"));

    let mut objects = Vec::new();
    for source in &sources {
        println!("cargo:rerun-if-changed={}", source.display());
        let object = out.join(format!(
            "{}.o",
            source.file_stem().unwrap().to_string_lossy()
        ));
        let status = Command::new(&cc)
            .args([
                "-c",
                "-std=gnu99",
                "-O3",
                // Host-only tool: native instructions, but
                // no float contraction, so botlib arithmetic
                // stays IEEE-exact per operation.
                "-march=native",
                "-ffp-contract=off",
                "-fno-strict-aliasing",
                "-DBOTLIB",
                "-DFLOATING_POINT",
                "-DUSE_VOIP",
                "-DDEDICATED",
            ])
            .arg(format!("-I{}", root.join("engine/code").display()))
            .arg(source)
            .arg("-o")
            .arg(&object)
            .status()
            .expect("run cc");
        assert!(status.success(), "cc failed on {}", source.display());
        objects.push(object);
    }

    let archive = out.join("libmatchrunner.a");
    let _ = std::fs::remove_file(&archive);
    let status = Command::new("ar")
        .arg("crus")
        .arg(&archive)
        .args(&objects)
        .status()
        .expect("run ar");
    assert!(status.success(), "ar failed");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=matchrunner");
    println!("cargo:rustc-link-lib=m");
}
