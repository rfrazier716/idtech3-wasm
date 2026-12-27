//! Rust arm for the material-scripts check (E5 re-root): calls
//! rust/render `ScriptSet` and `MaterialLibrary` natively,
//! never the binder. The scan of `tr_shader_rust.c` (the .mtr
//! preference, the loading lines, the warnings about refused
//! scripts) and the line format of driver.c are mirrored here
//! so both arms print identical lines over the same corpus.
//! Faults 1-15 mirror faults.c at the add/finish/find
//! boundary; fault 16 is the does-nothing library from
//! stub.c.
//!
//! usage: drive FAULT CORPUS [SETS]
//! CORPUS/sets names the directories; in each, `files` is the
//! list the file system reports and `names` has the names to
//! look up.

use std::io::Write;
use std::path::{Path, PathBuf};

use render::{MaterialLibrary, ScriptFault, ScriptSet};

const PRINT_DEVELOPER: i32 = 1;
const PRINT_WARNING: i32 = 2;
const ERR_DROP: i32 = 1;
const MAX_QPATH: usize = 64;
const MAX_TOKEN_CHARS: usize = 1024;
const MAX_PRINT_MSG: usize = 4096;
const MAX_SHADER_FILES: usize = 4096;
const HASH_START: u64 = 14695981039346656037;

fn hash(mut hash: u64, text: &[u8]) -> u64 {
    for &byte in text {
        hash = (hash ^ u64::from(byte)).wrapping_mul(1099511628211);
    }
    hash
}

/// A C string: up to the first NUL.
fn cstr(text: &[u8]) -> &[u8] {
    let end = text
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(text.len());
    &text[..end]
}

/// Lines in driver.c: the lines of a file, stopping where a
/// line starts with a NUL.
fn lines(path: &Path) -> Vec<Vec<u8>> {
    let text = std::fs::read(path).unwrap_or_default();
    let mut lines = Vec::new();
    let mut rest = &text[..];
    while !rest.is_empty() && rest[0] != 0 {
        let end = rest
            .iter()
            .position(|&byte| byte == b'\n')
            .unwrap_or(rest.len());
        lines.push(rest[..end].to_vec());
        if end == rest.len() {
            break;
        }
        rest = &rest[end + 1..];
    }
    lines
}

/// Why a script was refused, owned so faults can spoil it:
/// idt3_script_fault_t in tr_shader_rust.h.
struct Fault {
    not_closed: bool,
    name: Vec<u8>,
    line: u32,
    found: Option<(Vec<u8>, u32)>,
}

impl Fault {
    fn new(fault: ScriptFault) -> Self {
        match fault {
            ScriptFault::NotOpened { name, line, found } => Fault {
                not_closed: false,
                name: name.to_vec(),
                line: line as u32,
                found: found.map(|(text, line)| (text.to_vec(), line as u32)),
            },
            ScriptFault::NotClosed { name, line } => Fault {
                not_closed: true,
                name: name.to_vec(),
                line: line as u32,
                found: None,
            },
        }
    }
}

/// idt3_materials_t as binder/src/legacy/material.rs held it.
#[derive(Default)]
struct Materials {
    added: ScriptSet,
    library: MaterialLibrary,
}

struct Driver {
    fault: i32,
    out: Vec<u8>,
    printed: u64,
    verbose: bool,
    /// Scripts fault 2 holds back, to add in reverse at finish.
    held: Vec<Vec<u8>>,
}

impl Driver {
    /// ri.Printf as driver.c records it: hashed with its level,
    /// cut to MAXPRINTMSG as vsnprintf cut it.
    fn printf(&mut self, level: i32, text: &[u8]) {
        let text = &text[..text.len().min(MAX_PRINT_MSG - 1)];
        if self.verbose {
            self.out
                .extend_from_slice(format!("    | {level} ").as_bytes());
            self.out.extend_from_slice(text);
            self.out.push(b'\n');
        }
        self.printed = hash((self.printed ^ level as u64).wrapping_mul(31), text);
    }

    /// idt3_rs_materials_add with faults.c around it. None is
    /// IDT3_SCRIPT_OK.
    fn add(&mut self, materials: &mut Materials, script: &[u8]) -> Option<Fault> {
        if self.fault == 16 {
            return None; // stub.c: everything is fine, nothing kept
        }
        let script = if self.fault == 1 && !script.is_empty() {
            &script[..script.len() - 1]
        } else {
            script
        };
        if self.fault == 2 {
            // The first script counts, not the last: check it in a
            // scratch set now, add the held scripts in reverse at
            // finish.
            let mut scratch = ScriptSet::default();
            return match scratch.add(script) {
                Ok(()) => {
                    self.held.push(script.to_vec());
                    None
                }
                Err(why) => Some(Fault::new(why)),
            };
        }
        let mut fault = match materials.added.add(script) {
            Ok(()) => return None,
            Err(why) => Fault::new(why),
        };
        match self.fault {
            3 => return None,
            4 => fault.not_closed = true,
            5 => fault.line = fault.line.wrapping_add(1),
            6 => {
                if let Some((_, line)) = &mut fault.found {
                    *line = line.wrapping_add(1);
                }
            }
            7 => fault.found = None,
            8 => {
                fault.name.pop();
            }
            9 => {
                if let Some((text, _)) = &mut fault.found {
                    let _ = text.pop();
                }
            }
            _ => {}
        }
        Some(fault)
    }

    /// idt3_rs_materials_finish with faults.c around it.
    fn finish(&mut self, materials: &mut Materials) {
        while let Some(script) = self.held.pop() {
            let _ = materials.added.add(&script);
        }
        if self.fault != 10 && self.fault != 16 {
            materials.library = std::mem::take(&mut materials.added).into_library();
        }
    }

    /// idt3_rs_materials_find with faults.c around it. The text
    /// is the C string driver.c measured and hashed.
    fn find<'a>(&self, materials: &'a Materials, name: &[u8]) -> Option<Vec<u8>> {
        if self.fault == 16 {
            return None;
        }
        let mut name = name;
        if self.fault == 11 && !name.is_empty() {
            name = &name[..name.len() - 1];
        }
        if self.fault == 12 && name.iter().any(u8::is_ascii_uppercase) {
            return None; // case matters
        }
        if self.fault == 13 {
            if let Some(dot) = name.iter().position(|&byte| byte == b'.') {
                name = &name[..dot];
            }
        }
        let mut text = cstr(materials.library.find(name)?);
        if self.fault == 14 && !text.is_empty() {
            text = &text[1..];
        }
        let mut text = text.to_vec();
        if self.fault == 15 {
            for byte in &mut text {
                if *byte == b'\n' {
                    *byte = b' '; // line breaks lost
                }
            }
        }
        Some(text)
    }

    /// WarnAboutScript in tr_shader_rust.c.
    fn warn(&mut self, filename: &[u8], fault: &Fault) {
        let name = &fault.name[..fault.name.len().min(MAX_QPATH - 1)];
        let mut text = Vec::new();
        if fault.not_closed {
            text.extend_from_slice(b"WARNING: Ignoring shader file ");
            text.extend_from_slice(filename);
            text.extend_from_slice(b". Shader \"");
            text.extend_from_slice(name);
            text.extend_from_slice(
                format!("\" on line {} missing closing brace.\n", fault.line).as_bytes(),
            );
            self.printf(PRINT_WARNING, &text);
            return;
        }
        text.extend_from_slice(b"WARNING: Ignoring shader file ");
        text.extend_from_slice(filename);
        text.extend_from_slice(b". Shader \"");
        text.extend_from_slice(name);
        text.extend_from_slice(
            format!("\" on line {} missing opening brace", fault.line).as_bytes(),
        );
        self.printf(PRINT_WARNING, &text);
        if let Some((found, line)) = &fault.found {
            let found = &found[..found.len().min(MAX_TOKEN_CHARS - 1)];
            let mut text = Vec::new();
            text.extend_from_slice(b" (found \"");
            text.extend_from_slice(found);
            text.extend_from_slice(format!("\" on line {line})").as_bytes());
            self.printf(PRINT_WARNING, &text);
        }
        self.printf(PRINT_WARNING, b".\n");
    }

    /// ScanAndLoadShaderFiles in tr_shader_rust.c, over the
    /// `files` list driver.c reports. Err is the ri.Error that
    /// longjmps out of driver.c: it prints the format itself.
    fn scan(&mut self, directory: &Path) -> Result<Option<Materials>, ()> {
        let files = lines(&directory.join("files"));
        if files.is_empty() {
            self.printf(PRINT_WARNING, b"WARNING: no shader files found\n");
            return Ok(None);
        }
        let mut materials = Materials::default();
        for file in files.iter().take(MAX_SHADER_FILES) {
            // Com_sprintf into filename[MAX_QPATH], then the last
            // extension becomes .mtr: an .mtr file of the same
            // name comes first.
            let mut filename = b"scripts/".to_vec();
            filename.extend_from_slice(cstr(file));
            filename.truncate(MAX_QPATH - 1);
            let shader = filename.clone();
            if let Some(dot) = filename.iter().rposition(|&byte| byte == b'.') {
                filename.truncate(dot);
                filename.extend_from_slice(b".mtr");
            }
            let load = |name: &[u8]| {
                std::fs::read(directory.join(String::from_utf8_lossy(name).as_ref())).ok()
            };
            if load(&filename).is_none_or(|text| text.is_empty()) {
                filename = shader;
            }
            let mut loading = b"...loading '".to_vec();
            loading.extend_from_slice(&filename);
            loading.extend_from_slice(b"'\n");
            self.printf(PRINT_DEVELOPER, &loading);
            let Some(text) = load(&filename) else {
                // ri.Error(ERR_DROP, "Couldn't load %s", filename),
                // printed by driver.c as the format itself.
                self.out
                    .extend_from_slice(format!("error {ERR_DROP} Couldn't load %s\n").as_bytes());
                return Err(());
            };
            if let Some(fault) = self.add(&mut materials, &text) {
                self.warn(&filename, &fault);
            }
        }
        self.finish(&mut materials);
        Ok(Some(materials))
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let corpus = PathBuf::from(args.get(2).expect("usage: drive FAULT CORPUS [SETS]"));
    let sets = lines(&corpus.join("sets"));
    let count = match args.get(3).and_then(|a| a.parse::<usize>().ok()) {
        Some(limit) => sets.len().min(limit),
        None => sets.len(),
    };
    let mut driver = Driver {
        fault,
        out: Vec::new(),
        printed: HASH_START,
        verbose: std::env::var_os("VERBOSE").is_some(),
        held: Vec::new(),
    };
    for set in &sets[..count] {
        let set = cstr(set);
        let directory = corpus.join(String::from_utf8_lossy(set).as_ref());
        let names = lines(&directory.join("names"));
        driver.printed = HASH_START;
        let Ok(materials) = driver.scan(&directory) else {
            continue;
        };
        driver.out.extend_from_slice(set);
        driver
            .out
            .extend_from_slice(format!(" scan printed {:016x}\n", driver.printed).as_bytes());
        for (n, name) in names.iter().enumerate() {
            let found = materials
                .as_ref()
                .and_then(|materials| driver.find(materials, cstr(name)));
            driver.out.extend_from_slice(set);
            match found {
                Some(text) => driver.out.extend_from_slice(
                    format!(
                        " {n} found {} {:016x}\n",
                        text.len(),
                        hash(HASH_START, &text)
                    )
                    .as_bytes(),
                ),
                None => driver
                    .out
                    .extend_from_slice(format!(" {n} unknown\n").as_bytes()),
            }
        }
    }
    driver.out.extend_from_slice(b"done\n");
    std::io::stdout().write_all(&driver.out).unwrap();
}
