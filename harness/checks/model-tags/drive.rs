//! Rust arm for the model-tags check (E5 re-root): calls
//! rust/render `Rig` (with `formats::model::Model` to open the
//! file) natively. Case
//! generation mirrors driver.c exactly (same xorshift, same
//! generated MD3/MDR files, same evaluation order), and the
//! registry, loaders and shim glue around the crate
//! (RE_RegisterModel, R_RegisterMD3/MDR, R_PlaceOfTag,
//! R_SizeOfModel in tr_model.c / tr_model_rust.c) are made
//! here as the C glue made them, warnings included. Faults
//! 1-17 mirror faults.c at the entry point each sat in;
//! fault 18 is the does-nothing library from stub.c.
//!
//! usage: drive FAULT QUERIES DIRECTORY MODEL...

use std::io::Write;

use formats::model::Model;
use render::Rig;

const MAX_QPATH: usize = 64;
const MAX_MOD_KNOWN: usize = 1024;
const MD3_IDENT: u32 = u32::from_le_bytes(*b"IDP3");
const MDR_IDENT: u32 = u32::from_le_bytes(*b"RDM5");
const NAMES: usize = 64;
const GROUPS: i32 = 40;
const GROUP: i32 = 12;
const STUB: i32 = 18;

fn out(bytes: &[u8]) {
    let mut stdout = std::io::stdout().lock();
    let _ = stdout.write_all(bytes);
    let _ = stdout.write_all(b"\n");
}

fn out_string(text: String) {
    out(text.as_bytes());
}

/// The name as C prints it: up to the first zero byte.
fn cstr(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    &bytes[..end]
}

fn i32_at(file: &[u8], offset: i64) -> i32 {
    let mut bytes = [0u8; 4];
    for (i, byte) in bytes.iter_mut().enumerate() {
        if let Some(&b) = usize::try_from(offset + i as i64).ok().and_then(|at| file.get(at)) {
            *byte = b;
        }
    }
    i32::from_le_bytes(bytes)
}

fn u32_at(file: &[u8], offset: i64) -> u32 {
    i32_at(file, offset) as u32
}

/// C `printf("%g")` for the parts this check asks with.
fn percent_g(value: f64) -> String {
    if value.is_nan() {
        return "nan".into();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-inf" } else { "inf" }.into();
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.into();
    }
    // Six significant digits, then fixed or scientific as %g chooses.
    let scientific = format!("{value:.5e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap();
    let exponent: i32 = exponent.parse().unwrap();
    let sign = if mantissa.starts_with('-') { "-" } else { "" };
    let digits: String = mantissa
        .trim_start_matches('-')
        .chars()
        .filter(|c| *c != '.')
        .collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    if !(-4..6).contains(&exponent) {
        let mut text = format!("{sign}{}", &digits[..1]);
        if digits.len() > 1 {
            text += &format!(".{}", &digits[1..]);
        }
        return format!("{text}e{exponent:+03}");
    }
    let mut text = sign.to_string();
    if exponent >= 0 {
        let whole = exponent as usize + 1;
        if digits.len() <= whole {
            text += digits;
            text += &"0".repeat(whole - digits.len());
        } else {
            text += &digits[..whole];
            text += &format!(".{}", &digits[whole..]);
        }
    } else {
        text += "0.";
        text += &"0".repeat((-exponent - 1) as usize);
        text += digits;
    }
    text
}

fn next_after(value: f32, toward: f32) -> f32 {
    if value == toward || value.is_nan() {
        return toward;
    }
    let bits = value.to_bits();
    let moved = if (value < toward) == (value >= 0.0) {
        bits + 1
    } else {
        bits - 1
    };
    f32::from_bits(moved)
}

#[derive(Clone, PartialEq)]
enum Kind {
    Bad,
    Brush { bounds: [f32; 6] },
    Mesh,
    Mdr,
    Iqm { bounds: Option<[f32; 6]> },
}

struct Entry {
    name: Vec<u8>,
    kind: Kind,
    /// Rig number of each level of detail, where one was allocated.
    mdv: [Option<u32>; 3],
    rig: u32,
}

impl Entry {
    fn new(name: Vec<u8>) -> Self {
        Entry {
            name,
            kind: Kind::Bad,
            mdv: [None; 3],
            rig: 0,
        }
    }
}

struct Drive {
    fault: i32,
    state: u32,
    directory: String,
    made: Vec<(Vec<u8>, Vec<u8>)>,
    names: Vec<Vec<u8>>,
    num_names: usize,
    models: Vec<Entry>,
    rigs: Vec<Rig>,
    /// driver.c's tag name buffer, residue and all: flipping the
    /// first byte of an empty name prints what the last name left.
    name_buffer: [u8; MAX_QPATH + 1],
    /// The hand-built IQM joints, shared by both IQM models.
    joints: [f32; 24],
}

impl Drive {
    fn random(&mut self, below: u32) -> u32 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 17;
        self.state ^= self.state << 5;
        (self.state >> 4) % below
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * (self.random(1 << 20) as f32 / 1048576.0)
    }

    // ------------------------------------------------ files

    fn see_name(&mut self, name: &[u8], size: usize) {
        let slot = if self.num_names < NAMES {
            let slot = self.num_names;
            self.num_names += 1;
            slot
        } else {
            self.random(NAMES as u32) as usize
        };
        let mut seen = vec![0u8; size + 1];
        seen[..size].copy_from_slice(&name[..size.min(name.len())]);
        if self.names.len() <= slot {
            self.names.resize(slot + 1, Vec::new());
        }
        self.names[slot] = seen;
    }

    fn see_tags(&mut self, file: &[u8]) {
        if u32_at(file, 0) == MD3_IDENT {
            let num_tags = i32_at(file, 80);
            let ofs_tags = i32_at(file, 96) as i64;
            for i in 0..num_tags {
                let at = ofs_tags + i as i64 * 112;
                let name: Vec<u8> = (0..MAX_QPATH)
                    .map(|j| file.get((at + j as i64) as usize).copied().unwrap_or(0))
                    .collect();
                self.see_name(&name, MAX_QPATH);
            }
        } else if u32_at(file, 0) == MDR_IDENT {
            let num_tags = i32_at(file, 92);
            let ofs_tags = i32_at(file, 96) as i64;
            for i in 0..num_tags {
                let at = ofs_tags + i as i64 * 36 + 4;
                let name: Vec<u8> = (0..32)
                    .map(|j| file.get((at + j as i64) as usize).copied().unwrap_or(0))
                    .collect();
                self.see_name(&name, 32);
            }
        }
    }

    fn read_file(&mut self, name: &[u8]) -> Option<Vec<u8>> {
        for (made_name, data) in &self.made {
            if made_name == name {
                let data = data.clone();
                self.see_tags(&data);
                return Some(data);
            }
        }
        let path = format!("{}/{}", self.directory, String::from_utf8_lossy(name));
        let data = std::fs::read(path).ok()?;
        self.see_tags(&data);
        Some(data)
    }

    // ------------------------------------------------ the crate, with faults

    /// `idt3_rs_rigs_add`, faults 1-3 and the stub, and the
    /// warning the shim prints when it answers 0.
    fn add_rig(&mut self, file: &[u8], name: &[u8]) -> u32 {
        if self.fault == STUB {
            return 1;
        }
        let number = match Model::open(file) {
            Ok(model) => {
                self.rigs.push(Rig::new(&model));
                self.rigs.len() as u32
            }
            Err(_) => 0,
        };
        let mdr = file.starts_with(b"RDM5");
        let number = if self.fault == 1 && number > 1 {
            number - 1
        } else if self.fault == 2 && mdr {
            0
        } else if self.fault == 3 && mdr && i32_at(file, 80) < 0 {
            0
        } else {
            number
        };
        if number == 0 {
            let mut line = b"WARNING: the frames or tags of ".to_vec();
            line.extend_from_slice(cstr(name));
            line.extend_from_slice(b" are damaged, nothing can be attached to it");
            out(&line);
        }
        number
    }

    fn rig(&self, number: u32) -> Option<&Rig> {
        self.rigs.get((number as usize).checked_sub(1)?)
    }

    /// `idt3_rs_rig_bounds`, faults 4-6 and the stub. Writes
    /// into the first six words whether it answers or not, as
    /// the faults did.
    fn rig_bounds(&self, number: u32, words: &mut [u32; 9]) -> bool {
        if self.fault == STUB {
            return true;
        }
        let found = self.rig(number).map(Rig::bounds);
        if let Some([mins, maxs]) = found {
            for i in 0..3 {
                words[i] = mins[i].to_bits();
                words[3 + i] = maxs[i].to_bits();
            }
        }
        if self.fault == 4 {
            words[5] = next_after(f32::from_bits(words[5]), 1e9).to_bits();
        }
        if self.fault == 5 {
            words.copy_within(3..6, 0);
        }
        if self.fault == 6 {
            return false;
        }
        found.is_some()
    }

    /// `idt3_rs_rig_place`, faults 7-17 and the stub.
    fn rig_place(
        &self,
        number: u32,
        tag: &[u8],
        mut from: i32,
        mut to: i32,
        mut part: f32,
        words: &mut [u32; 24],
    ) -> bool {
        if self.fault == STUB {
            return true;
        }
        let mut name = tag[..tag.len().min(MAX_QPATH)].to_vec();
        if self.fault == 7 {
            name.make_ascii_lowercase();
        }
        if self.fault == 8 && name.len() > 8 {
            name.truncate(8);
        }
        if self.fault == 9 {
            to = from;
        }
        if self.fault == 10 {
            part = if part < 0.0 {
                0.0
            } else if part > 1.0 {
                1.0
            } else {
                part
            };
        }
        if self.fault == 11 {
            part = 1.0 - part;
        }
        if self.fault == 12 && from > 0 {
            from -= 1;
        }
        if self.fault == 13 && to >= 50 {
            to = 0;
        }
        let found = self
            .rig(number)
            .and_then(|rig| rig.place(&name, [from, to], part));
        let Some(place) = found else {
            return self.fault == 14;
        };
        let mut origin = place.origin;
        let mut axes = place.axes;
        if self.fault == 15 {
            origin[1] = next_after(origin[1], 1e9);
        }
        if self.fault == 16 {
            axes = [
                [axes[0][0], axes[1][0], axes[2][0]],
                [axes[0][1], axes[1][1], axes[2][1]],
                [axes[0][2], axes[1][2], axes[2][2]],
            ];
        }
        if self.fault == 17 {
            for value in &mut axes[2] {
                *value *= 1.0001;
            }
        }
        for i in 0..3 {
            words[i] = origin[i].to_bits();
            for j in 0..3 {
                words[3 + i * 3 + j] = axes[i][j].to_bits();
            }
        }
        true
    }

    // ------------------------------------------------ loaders, as tr_model.c

    fn load_md3(&mut self, index: usize, lod: usize, file: &[u8], name: &[u8]) -> bool {
        let version = i32_at(file, 4);
        if version != 15 {
            let mut line = b"R_LoadMD3: ".to_vec();
            line.extend_from_slice(cstr(name));
            line.extend_from_slice(format!(" has wrong version ({version} should be 15)").as_bytes());
            out(&line);
            return false;
        }
        self.models[index].kind = Kind::Mesh;
        self.models[index].mdv[lod] = Some(0);
        if i32_at(file, 76) < 1 {
            let mut line = b"R_LoadMD3: ".to_vec();
            line.extend_from_slice(cstr(name));
            line.extend_from_slice(b" has no frames");
            out(&line);
            return false;
        }
        let rig = self.add_rig(file, name);
        self.models[index].mdv[lod] = Some(rig);
        let num_surfaces = i32_at(file, 84);
        let mut surf = i32_at(file, 100) as i64;
        for _ in 0..num_surfaces {
            let num_verts = i32_at(file, surf + 80);
            let num_triangles = i32_at(file, surf + 84);
            let surf_name: Vec<u8> = (0..MAX_QPATH)
                .map(|j| file.get((surf + 4 + j as i64) as usize).copied().unwrap_or(0))
                .collect();
            let surf_name = cstr(&surf_name);
            let shown: &[u8] = if surf_name.is_empty() { b"a surface" } else { surf_name };
            if num_verts >= 1000 {
                let mut line = b"R_LoadMD3: ".to_vec();
                line.extend_from_slice(cstr(name));
                line.extend_from_slice(b" has more than 999 verts on ");
                line.extend_from_slice(shown);
                line.extend_from_slice(format!(" ({num_verts}).").as_bytes());
                out(&line);
                return false;
            }
            if num_triangles.wrapping_mul(3) >= 6000 {
                let mut line = b"R_LoadMD3: ".to_vec();
                line.extend_from_slice(cstr(name));
                line.extend_from_slice(b" has more than 1999 triangles on ");
                line.extend_from_slice(shown);
                line.extend_from_slice(format!(" ({num_triangles}).").as_bytes());
                out(&line);
                return false;
            }
            surf += i32_at(file, surf + 104) as i64;
        }
        true
    }

    fn register_md3(&mut self, name: &[u8], index: usize) -> i32 {
        let (filename, fext): (&[u8], &[u8]) = match name.iter().position(|&b| b == b'.') {
            Some(dot) => (&name[..dot], &name[dot + 1..]),
            None => (name, b"md3"),
        };
        let filename = filename.to_vec();
        let fext = fext.to_vec();
        let mut loaded = false;
        let mut num_loaded = 0;
        let mut lod = 2i32;
        while lod >= 0 {
            let mut namebuf = filename.clone();
            if lod != 0 {
                namebuf.extend_from_slice(format!("_{lod}").as_bytes());
            }
            namebuf.push(b'.');
            namebuf.extend_from_slice(&fext);
            namebuf.truncate(MAX_QPATH + 19);
            let Some(file) = self.read_file(&namebuf) else {
                lod -= 1;
                continue;
            };
            if u32_at(&file, 0) == MD3_IDENT {
                loaded = self.load_md3(index, lod as usize, &file, name);
            } else {
                let mut line = b"R_RegisterMD3: unknown fileid for ".to_vec();
                line.extend_from_slice(cstr(name));
                out(&line);
            }
            if loaded {
                num_loaded += 1;
            } else {
                break;
            }
            lod -= 1;
        }
        if num_loaded > 0 {
            let mut lod = lod - 1;
            while lod >= 0 {
                self.models[index].mdv[lod as usize] = self.models[index].mdv[lod as usize + 1];
                lod -= 1;
            }
            return index as i32;
        }
        self.models[index].kind = Kind::Bad;
        0
    }

    fn load_mdr(&mut self, index: usize, file: &[u8], name: &[u8]) -> bool {
        let broken = |drive: &Self| {
            let _ = drive;
            let mut line = b"R_LoadMDR: ".to_vec();
            line.extend_from_slice(cstr(name));
            line.extend_from_slice(b" has broken structure.");
            out(&line);
            false
        };
        let version = i32_at(file, 4);
        if version != 2 {
            let mut line = b"R_LoadMDR: ".to_vec();
            line.extend_from_slice(cstr(name));
            line.extend_from_slice(format!(" has wrong version ({version} should be 2)").as_bytes());
            out(&line);
            return false;
        }
        let mut size = i32_at(file, 100) as i64;
        if size > file.len() as i64 {
            let mut line = b"R_LoadMDR: Header of ".to_vec();
            line.extend_from_slice(cstr(name));
            line.extend_from_slice(b" is broken. Wrong filesize declared!");
            out(&line);
            return false;
        }
        self.models[index].kind = Kind::Mdr;
        let num_frames = i32_at(file, 72) as i64;
        let num_bones = i32_at(file, 76) as i64;
        let ofs_frames = i32_at(file, 80);
        if ofs_frames < 0 {
            size += num_frames * 16 + num_frames * num_bones * 24;
        }
        if num_bones < 0 || 104 + num_frames * (104 + (num_bones - 1) * 48) > size {
            return broken(self);
        }
        let num_lods = i32_at(file, 84);
        let num_tags = i32_at(file, 92) as i64;
        if num_frames < 1 {
            let mut line = b"R_LoadMDR: ".to_vec();
            line.extend_from_slice(cstr(name));
            line.extend_from_slice(b" has no frames");
            out(&line);
            return false;
        }
        // Where the copy being built has got to, as offsets.
        let mut lod_at = 104 + num_frames * (56 + num_bones * 48);
        let mut curlod = i32_at(file, 88) as i64;
        for _ in 0..num_lods {
            if lod_at + 12 > size {
                return broken(self);
            }
            let num_surfaces = i32_at(file, curlod);
            let mut surf_at = lod_at + 12;
            let mut cursurf = curlod + i32_at(file, curlod + 4) as i64;
            for _ in 0..num_surfaces {
                if surf_at + 168 > size {
                    return broken(self);
                }
                let surf_name: Vec<u8> = (0..MAX_QPATH)
                    .map(|j| file.get((cursurf + 4 + j as i64) as usize).copied().unwrap_or(0))
                    .collect();
                let surf_name = cstr(&surf_name);
                let shown: &[u8] = if surf_name.is_empty() { b"a surface" } else { surf_name };
                let num_verts = i32_at(file, cursurf + 140);
                let num_triangles = i32_at(file, cursurf + 148);
                if num_verts >= 1000 {
                    let mut line = b"R_LoadMDR: ".to_vec();
                    line.extend_from_slice(cstr(name));
                    line.extend_from_slice(b" has more than 999 verts on ");
                    line.extend_from_slice(shown);
                    line.extend_from_slice(format!(" ({num_verts}).").as_bytes());
                    out(&line);
                    return false;
                }
                if num_triangles.wrapping_mul(3) >= 6000 {
                    let mut line = b"R_LoadMDR: ".to_vec();
                    line.extend_from_slice(cstr(name));
                    line.extend_from_slice(b" has more than 1999 triangles on ");
                    line.extend_from_slice(shown);
                    line.extend_from_slice(format!(" ({num_triangles}).").as_bytes());
                    out(&line);
                    return false;
                }
                let mut vert_at = surf_at + 168;
                let mut curvert = cursurf + i32_at(file, cursurf + 144) as i64;
                for _ in 0..num_verts {
                    let num_weights = i32_at(file, curvert + 20) as i64;
                    if num_weights < 0 || vert_at + 24 + num_weights * 20 > size {
                        return broken(self);
                    }
                    vert_at += 24 + num_weights * 20;
                    curvert += 24 + num_weights * 20;
                }
                if num_triangles < 0 || vert_at + num_triangles as i64 * 12 > size {
                    return broken(self);
                }
                surf_at = vert_at + num_triangles as i64 * 12;
                cursurf += i32_at(file, cursurf + 164) as i64;
            }
            lod_at = surf_at;
            curlod += i32_at(file, curlod + 8) as i64;
        }
        if num_tags < 0 || lod_at + num_tags * 36 > size {
            return broken(self);
        }
        let rig = self.add_rig(file, name);
        self.models[index].rig = rig;
        true
    }

    fn register_mdr(&mut self, name: &[u8], index: usize) -> i32 {
        let Some(file) = self.read_file(name) else {
            self.models[index].kind = Kind::Bad;
            return 0;
        };
        let loaded = u32_at(&file, 0) == MDR_IDENT && self.load_mdr(index, &file, name);
        if !loaded {
            let mut line = b"R_RegisterMDR: couldn't load mdr file ".to_vec();
            line.extend_from_slice(cstr(name));
            out(&line);
            self.models[index].kind = Kind::Bad;
            return 0;
        }
        index as i32
    }

    fn register_iqm(&mut self, name: &[u8], index: usize) -> i32 {
        // No IQM file is ever there to load: the check extracts
        // MD3 and MDR models, and generates those. The hand-built
        // IQM models are answered in place_of_tag and size.
        if self.read_file(name).is_some() {
            panic!("an IQM file to load: not a case this check makes");
        }
        self.models[index].kind = Kind::Bad;
        0
    }

    fn register_model(&mut self, name: &[u8]) -> i32 {
        if name.is_empty() {
            out(b"RE_RegisterModel: NULL name");
            return 0;
        }
        if name.len() >= MAX_QPATH {
            out(b"Model name exceeds MAX_QPATH");
            return 0;
        }
        for handle in 1..self.models.len() {
            if self.models[handle].name == name {
                return if self.models[handle].kind == Kind::Bad {
                    0
                } else {
                    handle as i32
                };
            }
        }
        if self.models.len() == MAX_MOD_KNOWN {
            let mut line = b"RE_RegisterModel: R_AllocModel() failed for '".to_vec();
            line.extend_from_slice(name);
            line.push(b'\'');
            out(&line);
            return 0;
        }
        let index = self.models.len();
        self.models.push(Entry::new(name.to_vec()));

        let loaders: [&[u8]; 3] = [b"iqm", b"mdr", b"md3"];
        let mut local_name = name.to_vec();
        let extension: Vec<u8> = {
            let dot = name.iter().rposition(|&b| b == b'.');
            let slash = name.iter().rposition(|&b| b == b'/');
            match dot {
                Some(dot) if slash.is_none_or(|slash| slash < dot) => name[dot + 1..].to_vec(),
                _ => Vec::new(),
            }
        };
        let mut org_name_failed = false;
        let mut org_loader: Option<usize> = None;
        if !extension.is_empty() {
            for (i, loader) in loaders.iter().enumerate() {
                if extension.eq_ignore_ascii_case(loader) {
                    let handle = self.load_with(i, name, index);
                    if handle == 0 {
                        org_name_failed = true;
                        org_loader = Some(i);
                        let dot = name.iter().rposition(|&b| b == b'.').unwrap();
                        local_name = name[..dot].to_vec();
                    } else {
                        return index as i32;
                    }
                    break;
                }
            }
        }
        let mut handle = 0;
        for (i, loader) in loaders.iter().enumerate() {
            if org_loader == Some(i) {
                continue;
            }
            let mut alt_name = local_name.clone();
            alt_name.push(b'.');
            alt_name.extend_from_slice(loader);
            alt_name.truncate(MAX_QPATH - 1);
            handle = self.load_with(i, &alt_name, index);
            if handle != 0 {
                if org_name_failed {
                    let mut line = b"WARNING: ".to_vec();
                    line.extend_from_slice(name);
                    line.extend_from_slice(b" not present, using ");
                    line.extend_from_slice(&alt_name);
                    line.extend_from_slice(b" instead");
                    out(&line);
                }
                break;
            }
        }
        handle
    }

    fn load_with(&mut self, loader: usize, name: &[u8], index: usize) -> i32 {
        match loader {
            0 => self.register_iqm(name, index),
            1 => self.register_mdr(name, index),
            _ => self.register_md3(name, index),
        }
    }

    fn model(&self, handle: i32) -> &Entry {
        if handle < 1 || handle as usize >= self.models.len() {
            &self.models[0]
        } else {
            &self.models[handle as usize]
        }
    }

    // ------------------------------------------------ questions, as the shim

    fn size_of_model(&self, handle: i32, words: &mut [u32; 9]) {
        let model = self.model(handle);
        let bounds: Option<[f32; 6]> = match &model.kind {
            Kind::Brush { bounds } => Some(*bounds),
            Kind::Iqm { bounds } => *bounds,
            Kind::Bad => None,
            Kind::Mesh | Kind::Mdr => {
                let number = if model.kind == Kind::Mdr {
                    model.rig
                } else {
                    model.mdv[0].unwrap_or(0)
                };
                if self.rig_bounds(number, words) {
                    return;
                }
                None
            }
        };
        match bounds {
            Some(bounds) => {
                for i in 0..6 {
                    words[i] = bounds[i].to_bits();
                }
            }
            None => words[..6].fill(0),
        }
    }

    fn place_of_tag(
        &self,
        handle: i32,
        from: i32,
        to: i32,
        part: f32,
        name: &[u8],
        words: &mut [u32; 24],
    ) -> bool {
        let model = self.model(handle);
        if model.mdv[0].is_none() && matches!(model.kind, Kind::Iqm { .. }) {
            // R_IQMLerpTag on the hand-built model: no poses, so
            // the bind joints are the answer.
            let joint = match name {
                b"tag_head" => Some(0),
                b"tag_torso" => Some(1),
                _ => None,
            };
            let Some(joint) = joint else {
                clear_place(words);
                return false;
            };
            let mat = &self.joints[joint * 12..joint * 12 + 12];
            let origin = [mat[3], mat[7], mat[11]];
            let axes = [
                [mat[0], mat[4], mat[8]],
                [mat[1], mat[5], mat[9]],
                [mat[2], mat[6], mat[10]],
            ];
            for i in 0..3 {
                words[i] = origin[i].to_bits();
                for j in 0..3 {
                    words[3 + i * 3 + j] = axes[i][j].to_bits();
                }
            }
            return true;
        }
        let number = match model.mdv[0] {
            Some(rig) => rig,
            None if model.kind == Kind::Mdr => model.rig,
            None => 0,
        };
        if !self.rig_place(number, name, from, to, part, words) {
            clear_place(words);
            return false;
        }
        true
    }

    fn hash(words: &[u32]) -> u64 {
        let mut hash = 14695981039346656037u64;
        for &word in words {
            let word = if word & 0x7fffffff > 0x7f800000 {
                12345
            } else {
                word
            };
            hash = (hash ^ word as u64) * 1099511628211;
        }
        hash
    }

    fn size(&self, kind: &str, handle: i32) {
        let mut words = [0x55555555u32; 9];
        self.size_of_model(handle, &mut words);
        out_string(format!("{kind} size {handle} {:016x}", Self::hash(&words)));
    }

    fn frame(&mut self) -> i32 {
        match self.random(10) {
            0 => [1024, 65536, 0x7fffffff][self.random(3) as usize],
            1 | 2 => self.random(300) as i32,
            _ => self.random(8) as i32,
        }
    }

    fn tag(&mut self, kind: &str, handle: i32) {
        let parts = [0.0f32, 1.0, 0.5, -0.5, 3.0, f32::NAN, f32::INFINITY, 1e-40];
        let from = self.frame();
        let to = if self.random(4) != 0 { self.frame() } else { from };
        let part = if self.random(4) != 0 {
            self.between(0.0, 1.0)
        } else {
            parts[self.random(8) as usize]
        };
        let chosen: Vec<u8> = if self.num_names > 0 && self.random(8) != 0 {
            let at = self.random(self.num_names as u32) as usize;
            cstr(&self.names[at]).to_vec()
        } else {
            b"tag_nowhere".to_vec()
        };
        // strcpy into the reused buffer.
        self.name_buffer[..chosen.len()].copy_from_slice(&chosen);
        self.name_buffer[chosen.len()] = 0;
        if self.random(12) == 0 {
            self.name_buffer[0] ^= 32;
        }
        if self.random(12) == 0 {
            let at = self.random(MAX_QPATH as u32) as usize;
            self.name_buffer[at] = 0;
        }
        let name = cstr(&self.name_buffer).to_vec();
        let mut words = [0x55555555u32; 24];
        let found = self.place_of_tag(handle, from, to, part, &name, &mut words);
        let mut line = format!("{kind} tag {handle} ").into_bytes();
        line.extend_from_slice(&name);
        line.extend_from_slice(
            format!(
                " {from} {to} {} {} {:016x}",
                percent_g(part as f64),
                if found { "found" } else { "none" },
                Self::hash(&words)
            )
            .as_bytes(),
        );
        out(&line);
    }

    // ------------------------------------------------ generated models

    fn random_bounds(&mut self) -> [f32; 6] {
        let mut bounds = [0.0; 6];
        for bound in &mut bounds {
            *bound = self.between(-100.0, 100.0);
        }
        bounds
    }

    fn tag_name(&mut self, size: usize) -> Vec<u8> {
        const COMMON: [&[u8]; 7] = [
            b"tag_head",
            b"tag_torso",
            b"tag_weapon",
            b"tag_flash",
            b"TAG_HEAD",
            b"",
            b"tag_barrel",
        ];
        let mut name = vec![0u8; size];
        let kind = self.random(8);
        if kind == 0 {
            let count = size - self.random(3) as usize;
            name[..count].fill(b'x');
        } else {
            let common = COMMON[kind as usize - 1];
            name[..common.len()].copy_from_slice(common);
        }
        name
    }

    fn axis(&mut self) -> f32 {
        if self.random(20) != 0 {
            self.between(-1.0, 1.0)
        } else {
            0.0
        }
    }

    fn make_md3(&mut self, frames: i32) -> Vec<u8> {
        let version = if self.random(15) != 0 { 15 } else { 14 };
        let num_tags = self.random(6) as i32;
        let mut file = vec![0u8; 108];
        put_i32(&mut file, 0, MD3_IDENT as i32);
        put_i32(&mut file, 4, version);
        put_i32(&mut file, 76, frames);
        put_i32(&mut file, 80, num_tags);
        put_i32(&mut file, 92, 108);
        put_i32(&mut file, 96, if num_tags != 0 { 108 + frames * 56 } else { 0 });
        for _ in 0..frames {
            let bounds = self.random_bounds();
            let mut frame = vec![0u8; 56];
            for i in 0..6 {
                put_f32(&mut frame, i * 4, bounds[i]);
            }
            file.extend_from_slice(&frame);
        }
        for _ in 0..frames * num_tags {
            let name = self.tag_name(MAX_QPATH);
            let mut tag = vec![0u8; 112];
            tag[..MAX_QPATH].copy_from_slice(&name);
            for j in 0..3 {
                let value = self.between(-50.0, 50.0);
                put_f32(&mut tag, 64 + j * 4, value);
            }
            for j in 0..9 {
                let value = self.axis();
                put_f32(&mut tag, 76 + j * 4, value);
            }
            if self.random(20) == 0 {
                // VectorClear(axis[Random(3)]) in driver.c: the
                // macro writes the argument three times, and the
                // assignment chain asks for the rows in the order
                // component 2, then 1, then 0.
                for component in [2usize, 1, 0] {
                    let row = self.random(3) as usize;
                    put_f32(&mut tag, 76 + (row * 3 + component) * 4, 0.0);
                }
            }
            file.extend_from_slice(&tag);
        }
        let end = file.len() as i32;
        put_i32(&mut file, 100, end);
        put_i32(&mut file, 104, end);
        file
    }

    fn make_mdr(&mut self, frames: i32) -> Vec<u8> {
        let packed = self.random(2) != 0;
        let version = if self.random(15) != 0 { 2 } else { 3 };
        let num_bones = 1 + self.random(20) as i32;
        let mut file = vec![0u8; 104];
        put_i32(&mut file, 0, MDR_IDENT as i32);
        put_i32(&mut file, 4, version);
        put_i32(&mut file, 72, frames);
        put_i32(&mut file, 76, num_bones);
        put_i32(&mut file, 80, if packed { -104 } else { 104 });
        for _ in 0..frames {
            let bounds = self.random_bounds();
            let mut frame = vec![0u8; if packed { 40 } else { 56 }];
            for i in 0..6 {
                put_f32(&mut frame, i * 4, bounds[i]);
            }
            file.extend_from_slice(&frame);
            for j in 0..num_bones * 12 {
                if packed {
                    let value = self.random(65536) as u16;
                    file.extend_from_slice(&value.to_le_bytes());
                } else {
                    let value = if j % 4 == 3 {
                        self.between(-50.0, 50.0)
                    } else {
                        self.axis()
                    };
                    file.extend_from_slice(&value.to_le_bytes());
                }
            }
        }
        let after_frames = file.len() as i32;
        put_i32(&mut file, 88, after_frames);
        put_i32(&mut file, 96, after_frames);
        let num_tags = self.random(6) as i32;
        put_i32(&mut file, 92, num_tags);
        for _ in 0..num_tags {
            let bone = self.random(num_bones as u32) as i32;
            let name = self.tag_name(32);
            let mut tag = vec![0u8; 36];
            put_i32(&mut tag, 0, bone);
            tag[4..36].copy_from_slice(&name);
            file.extend_from_slice(&tag);
        }
        let end = file.len() as i32;
        put_i32(&mut file, 100, end);
        file
    }

    fn restart(&mut self) {
        self.models = vec![Entry::new(Vec::new())];
        self.rigs.clear();
        self.num_names = 0;
    }

    fn files(&mut self, paths: &[String], queries: i32) {
        for path in paths {
            self.num_names = 0;
            let handle = self.register_model(path.as_bytes());
            out_string(format!("file {path} {handle}"));
            self.size("file", handle);
            for _ in 0..queries {
                self.tag("file", handle);
            }
        }
        for handle in 0..self.models.len() as i32 {
            self.size("file", handle);
        }
    }

    fn built_by_hand(&mut self) {
        let bounds = self.random_bounds();
        let mut brush = Entry::new(Vec::new());
        brush.kind = Kind::Brush { bounds };
        self.models.push(brush);
        for i in 0..self.joints.len() {
            self.joints[i] = self.between(-2.0, 2.0);
        }
        let mut bounds = [0.0; 6];
        for bound in &mut bounds {
            *bound = self.between(-90.0, 90.0);
        }
        for i in 0..2 {
            let mut entry = Entry::new(Vec::new());
            entry.kind = Kind::Iqm {
                bounds: if i != 0 { Some(bounds) } else { None },
            };
            self.models.push(entry);
        }
    }

    fn generated(&mut self, group: i32, queries: i32) {
        self.made.clear();
        self.restart();
        for i in 0..GROUP {
            let frames = if self.random(4) != 0 {
                1 + self.random(8) as i32
            } else {
                100 + self.random(100) as i32
            };
            let name = if i % 2 != 0 {
                let name = format!("g{group}/m{i}.mdr");
                let file = self.make_mdr(frames);
                self.made.push((name.clone().into_bytes(), file));
                name
            } else {
                let details = self.random(3) as i32;
                for lod in 0..=details {
                    let name = if lod != 0 {
                        format!("g{group}/m{i}_{lod}.md3")
                    } else {
                        format!("g{group}/m{i}.md3")
                    };
                    let file = self.make_md3(frames);
                    self.made.push((name.into_bytes(), file));
                }
                format!("g{group}/m{i}.md3")
            };
            let handle = self.register_model(name.as_bytes());
            out_string(format!("made {name} {handle}"));
        }
        self.built_by_hand();
        for handle in -2..self.models.len() as i32 + 3 {
            self.size("made", handle);
        }
        for _ in 0..queries {
            let handle = self.random(self.models.len() as u32 + 4) as i32 - 2;
            let kind = match self.model(handle).kind {
                Kind::Mdr => "mdr",
                Kind::Iqm { .. } => "iqm",
                _ => "made",
            };
            self.tag(kind, handle);
        }
    }
}

fn clear_place(words: &mut [u32; 24]) {
    words[..12].fill(0);
    words[3] = 1.0f32.to_bits();
    words[7] = 1.0f32.to_bits();
    words[11] = 1.0f32.to_bits();
}

fn put_i32(file: &mut [u8], offset: usize, value: i32) {
    file[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_f32(file: &mut [u8], offset: usize, value: f32) {
    file[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let queries: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(0);
    let directory = args.get(3).cloned().unwrap_or_default();
    let paths: Vec<String> = args.iter().skip(4).cloned().collect();
    let mut drive = Drive {
        fault,
        state: 2463534242,
        directory,
        made: Vec::new(),
        names: Vec::new(),
        num_names: 0,
        models: Vec::new(),
        rigs: Vec::new(),
        name_buffer: [0; MAX_QPATH + 1],
        joints: [0.0; 24],
    };
    drive.restart();
    drive.files(&paths, queries);
    for group in 0..GROUPS {
        drive.generated(group, queries * 10);
    }
    println!("done");
}
