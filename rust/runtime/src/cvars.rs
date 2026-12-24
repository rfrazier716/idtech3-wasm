//! Console variables: named text values that the engine, the operator and
//! the guests read and set, each also read as a float and an integer.
//!
//! What players and guests can observe, and so what this keeps from the
//! reference (`engine/code/qcommon/cvar.c`):
//!
//! - names match without regard to ASCII case;
//! - a guest's handle is a slot number, and a slot freed by `unset` or
//!   `cvar_restart` is the first one a new variable takes;
//! - listings (`cvarlist`, info strings, the archive) run newest first;
//! - the creator flags (user, guest, server) and the protections (read
//!   only, init, cheat, latch, protected) decide what a set does, and what
//!   it prints when it refuses;
//! - a range check rewrites a value before it is stored, with a warning;
//! - every change counts, so guests and engine code see that it changed.
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::number;
use crate::output::{Fault, Output};

/// Slots there are (`MAX_CVARS`).
pub const CAPACITY: usize = 2048;
/// Longest text a guest's copy holds, terminator included.
pub const GUEST_TEXT: usize = 256;

pub mod flag {
    pub const ARCHIVE: u32 = 0x0001;
    pub const USERINFO: u32 = 0x0002;
    pub const SERVERINFO: u32 = 0x0004;
    pub const SYSTEMINFO: u32 = 0x0008;
    pub const INIT: u32 = 0x0010;
    pub const LATCH: u32 = 0x0020;
    pub const ROM: u32 = 0x0040;
    pub const USER_CREATED: u32 = 0x0080;
    pub const TEMP: u32 = 0x0100;
    pub const CHEAT: u32 = 0x0200;
    pub const NORESTART: u32 = 0x0400;
    pub const SERVER_CREATED: u32 = 0x0800;
    pub const VM_CREATED: u32 = 0x1000;
    pub const PROTECTED: u32 = 0x2000;
    pub const MODIFIED: u32 = 0x4000_0000;
    pub const NONEXISTENT: u32 = 0x8000_0000;
}

/// A guest's handle on a variable: its slot.
pub type Handle = usize;

/// Limits a value is held to, and whether it must be whole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub min: f32,
    pub max: f32,
    pub integral: bool,
}

#[derive(Clone, Debug)]
pub struct Cvar {
    pub name: Vec<u8>,
    pub string: Vec<u8>,
    /// The default, which `reset` and `cvar_restart` go back to.
    pub reset: Vec<u8>,
    /// What a latched variable becomes at the next restart.
    pub latched: Option<Vec<u8>>,
    pub flags: u32,
    pub modification_count: i32,
    pub value: f32,
    pub integer: i32,
    pub range: Option<Range>,
    pub description: Option<Vec<u8>>,
}

impl Cvar {
    fn store(&mut self, text: Vec<u8>) {
        self.value = number::atof(&text) as f32;
        self.integer = number::atoi(&text);
        self.string = text;
    }
}

/// A guest's copy of a variable (`vmCvar_t`), as plain values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GuestCopy {
    pub handle: i32,
    pub modification_count: i32,
    pub value: f32,
    pub integer: i32,
    pub string: Vec<u8>,
}

#[derive(Default)]
pub struct Cvars {
    /// As many as were ever in use at once; a slot is never given back.
    slots: Vec<Option<Cvar>>,
    /// Oldest first; every listing runs the other way.
    order: Vec<Handle>,
    names: BTreeMap<Vec<u8>, Handle>,
    /// What kinds of variables changed since someone last looked.
    pub modified_flags: u32,
    cheats: Option<Handle>,
    /// Slots whose contents changed, for whoever mirrors them.
    touched: Vec<Handle>,
}

/// Names and values may not hold these (`Cvar_ValidateString`).
fn valid_name(name: &[u8]) -> bool {
    !name.iter().any(|c| matches!(c, b'\\' | b'"' | b';'))
}

fn key(name: &[u8]) -> Vec<u8> {
    name.to_ascii_lowercase()
}

impl Cvars {
    pub fn new() -> Self {
        Self::default()
    }

    /// Slots ever used (`cvar_numIndexes`).
    pub fn slots_used(&self) -> usize {
        self.slots.len()
    }

    pub fn find(&self, name: &[u8]) -> Option<Handle> {
        self.names.get(&key(name)).copied()
    }

    pub fn slot(&self, handle: Handle) -> Option<&Cvar> {
        self.slots.get(handle).and_then(Option::as_ref)
    }

    pub fn by_name(&self, name: &[u8]) -> Option<&Cvar> {
        self.find(name).and_then(|h| self.slot(h))
    }

    fn slot_mut(&mut self, handle: Handle) -> &mut Cvar {
        self.touched.push(handle);
        self.slots[handle].as_mut().expect("live slot")
    }

    /// Newest first, as every listing runs.
    pub fn newest_first(&self) -> impl Iterator<Item = (Handle, &Cvar)> {
        self.order
            .iter()
            .rev()
            .filter_map(|&h| self.slot(h).map(|c| (h, c)))
    }

    /// Slots changed since the last call.
    pub fn take_touched(&mut self) -> Vec<Handle> {
        let mut touched = core::mem::take(&mut self.touched);
        touched.sort_unstable();
        touched.dedup();
        touched
    }

    pub fn value(&self, name: &[u8]) -> f32 {
        self.by_name(name).map_or(0.0, |c| c.value)
    }

    pub fn integer(&self, name: &[u8]) -> i32 {
        self.by_name(name).map_or(0, |c| c.integer)
    }

    pub fn string(&self, name: &[u8]) -> &[u8] {
        self.by_name(name).map_or(&[], |c| &c.string)
    }

    /// `Cvar_Flags`, without the modified bit, which the mirror keeps.
    pub fn flags(&self, name: &[u8]) -> Option<u32> {
        self.by_name(name).map(|c| c.flags)
    }

    /// What a range check makes of `value` (`Cvar_Validate`); warns when
    /// `warn`.
    fn validated(cvar: &Cvar, value: &[u8], warn: bool, out: &mut Output) -> Vec<u8> {
        let Some(range) = cvar.range else {
            return value.to_vec();
        };
        let name = String::from_utf8_lossy(&cvar.name);
        let mut text = String::new();
        let mut changed = false;
        let mut f;
        if number::is_number(value) {
            f = number::atof(value) as f32;
            if range.integral && !number::is_integral(f) {
                text += &format!("WARNING: cvar '{name}' must be integral");
                f = number::truncate(f) as f32;
                changed = true;
            }
        } else {
            text += &format!("WARNING: cvar '{name}' must be numeric");
            f = number::atof(&cvar.reset) as f32;
            changed = true;
        }
        let bound = |which: &str, limit: f32| {
            if number::is_integral(limit) {
                format!(" out of range ({which} {})", number::truncate(limit))
            } else {
                format!(
                    " out of range ({which} {})",
                    number::fixed(f64::from(limit))
                )
            }
        };
        let mut over = None;
        if f < range.min {
            over = Some(("min", range.min));
        } else if f > range.max {
            over = Some(("max", range.max));
        }
        if let Some((which, limit)) = over {
            if changed {
                text += " and is";
            } else {
                text += &format!("WARNING: cvar '{name}'");
            }
            text += &bound(which, limit);
            f = limit;
            changed = true;
        }
        if !changed {
            return value.to_vec();
        }
        let fixed = if number::is_integral(f) {
            format!("{}", number::truncate(f))
        } else {
            number::fixed(f64::from(f))
        };
        if warn {
            text += &format!(", setting to {fixed}\n");
            out.print(text.as_bytes());
        }
        fixed.into_bytes()
    }

    /// `Cvar_Get`: the variable, created with `value` if it is new. An
    /// existing one keeps its value; the flags are added and the defaults
    /// settled.
    pub fn get(
        &mut self,
        name: &[u8],
        value: &[u8],
        flags: u32,
        out: &mut Output,
    ) -> Result<Handle, Fault> {
        let mut name = name;
        if !valid_name(name) {
            out.print(&[b"invalid cvar name string: ", name, b"\n"].concat());
            name = b"BADNAME";
        }
        let mut flags = flags;
        if let Some(handle) = self.find(name) {
            let developer = self.integer(b"developer") != 0;
            let cvar = self.slot_mut(handle);
            let value = Self::validated(cvar, value, false, out);

            // Guests may not claim engine variables, nor servers.
            if cvar.flags & flag::VM_CREATED != 0 {
                if flags & flag::VM_CREATED == 0 {
                    cvar.flags &= !flag::VM_CREATED;
                }
            } else if cvar.flags & flag::USER_CREATED == 0 {
                flags &= !flag::VM_CREATED;
            }
            // Set by the user first: the code's value becomes the default.
            if cvar.flags & flag::USER_CREATED != 0 {
                cvar.flags &= !flag::USER_CREATED;
                cvar.reset = value.clone();
                if flags & flag::ROM != 0 {
                    cvar.latched = Some(value.clone());
                }
            }
            if cvar.flags & flag::SERVER_CREATED != 0 {
                if flags & flag::SERVER_CREATED == 0 {
                    cvar.flags &= !flag::SERVER_CREATED;
                }
            } else {
                flags &= !flag::SERVER_CREATED;
            }
            cvar.flags |= flags;

            if cvar.reset.is_empty() {
                cvar.reset = value.clone();
            } else if !value.is_empty() && cvar.reset != value && developer {
                out.print(
                    &[
                        b"Warning: cvar \"" as &[u8],
                        name,
                        b"\" given initial values: \"",
                        &cvar.reset,
                        b"\" and \"",
                        &value,
                        b"\"\n",
                    ]
                    .concat(),
                );
            }
            if let Some(latched) = cvar.latched.take() {
                self.set(name, Some(&latched), true, out);
            }
            self.modified_flags |= flags;
            return Ok(handle);
        }

        let handle = match self.slots.iter().position(Option::is_none) {
            Some(free) => free,
            None if self.slots.len() < CAPACITY => {
                self.slots.push(None);
                self.slots.len() - 1
            }
            None => {
                return Err(Fault::Fatal(String::from(
                    "Error: Too many cvars, cannot create a new one!",
                )));
            }
        };
        let mut cvar = Cvar {
            name: name.to_vec(),
            string: Vec::new(),
            reset: value.to_vec(),
            latched: None,
            flags,
            modification_count: 1,
            value: 0.0,
            integer: 0,
            range: None,
            description: None,
        };
        cvar.store(value.to_vec());
        self.slots[handle] = Some(cvar);
        self.touched.push(handle);
        self.order.push(handle);
        self.names.insert(key(name), handle);
        self.modified_flags |= flags;
        Ok(handle)
    }

    fn cheats_allowed(&self) -> bool {
        self.cheats
            .and_then(|h| self.slot(h))
            .is_some_and(|c| c.integer != 0)
    }

    /// `Cvar_Set2`: sets `name` to `value`, or to its default for `None`.
    /// Unless `force`, the protections hold, and a latched variable only
    /// notes the value for the next restart. A missing variable is created,
    /// marked as made by the user unless forced.
    pub fn set(
        &mut self,
        name: &[u8],
        value: Option<&[u8]>,
        force: bool,
        out: &mut Output,
    ) -> Option<Handle> {
        let mut name = name;
        if !valid_name(name) {
            out.print(&[b"invalid cvar name string: ", name, b"\n"].concat());
            name = b"BADNAME";
        }
        let Some(handle) = self.find(name) else {
            let value = value?;
            let flags = if force { 0 } else { flag::USER_CREATED };
            return self.get(name, value, flags, out).ok();
        };
        let cheats = self.cheats_allowed();
        let cvar = self.slot(handle).expect("found").clone();
        let value = value.map_or_else(|| cvar.reset.clone(), <[u8]>::to_vec);
        let value = Self::validated(&cvar, &value, true, out);

        if cvar.flags & flag::LATCH != 0 && cvar.latched.is_some() {
            if value == cvar.string {
                self.slot_mut(handle).latched = None;
                return Some(handle);
            }
            if Some(&value) == cvar.latched.as_ref() {
                return Some(handle);
            }
        } else if value == cvar.string {
            return Some(handle);
        }

        self.modified_flags |= cvar.flags;
        let shown = String::from_utf8_lossy(name).into_owned();
        if !force {
            let refusal = if cvar.flags & flag::ROM != 0 {
                Some("is read only")
            } else if cvar.flags & flag::INIT != 0 {
                Some("is write protected")
            } else if cvar.flags & flag::CHEAT != 0 && !cheats {
                Some("is cheat protected")
            } else {
                None
            };
            if let Some(why) = refusal {
                out.print(format!("{shown} {why}.\n").as_bytes());
                return Some(handle);
            }
            if cvar.flags & flag::LATCH != 0 {
                let pending = cvar.latched.as_ref().unwrap_or(&cvar.string);
                if value == *pending {
                    return Some(handle);
                }
                out.print(format!("{shown} will be changed upon restarting.\n").as_bytes());
                let cvar = self.slot_mut(handle);
                cvar.latched = Some(value);
                cvar.modification_count = cvar.modification_count.wrapping_add(1);
                return Some(handle);
            }
        } else if cvar.latched.is_some() {
            self.slot_mut(handle).latched = None;
        }

        let cvar = self.slot_mut(handle);
        if value == cvar.string {
            return Some(handle);
        }
        cvar.modification_count = cvar.modification_count.wrapping_add(1);
        cvar.store(value);
        Some(handle)
    }

    /// `Cvar_SetSafe`: refuses protected variables, which is an error for
    /// whoever asked.
    pub fn set_safe(
        &mut self,
        name: &[u8],
        value: Option<&[u8]>,
        out: &mut Output,
    ) -> Result<(), Fault> {
        if self.flags(name).is_some_and(|f| f & flag::PROTECTED != 0) {
            let name = String::from_utf8_lossy(name);
            return Err(Fault::Drop(match value {
                Some(v) => format!(
                    "Restricted source tried to set \"{name}\" to \"{}\"",
                    String::from_utf8_lossy(v)
                ),
                None => format!("Restricted source tried to modify \"{name}\""),
            }));
        }
        self.set(name, value, true, out);
        Ok(())
    }

    /// `Cvar_SetCheatState`: cheat variables back to their defaults.
    pub fn reset_cheats(&mut self, out: &mut Output) {
        let cheats: Vec<Handle> = self
            .newest_first()
            .filter(|(_, c)| c.flags & flag::CHEAT != 0)
            .map(|(h, _)| h)
            .collect();
        for handle in cheats {
            let cvar = self.slot_mut(handle);
            cvar.latched = None;
            if cvar.reset != cvar.string {
                let (name, reset) = (cvar.name.clone(), cvar.reset.clone());
                self.set(&name, Some(&reset), true, out);
            }
        }
    }

    /// `Cvar_CheckRange`: holds the variable to a range from now on, and
    /// checks the value it has.
    pub fn check_range(&mut self, handle: Handle, range: Range, out: &mut Output) {
        let cvar = self.slot_mut(handle);
        cvar.range = Some(range);
        let (name, string) = (cvar.name.clone(), cvar.string.clone());
        self.set(&name, Some(&string), true, out);
    }

    pub fn describe(&mut self, handle: Handle, description: &[u8]) {
        if !description.is_empty() {
            self.slot_mut(handle).description = Some(description.to_vec());
        }
    }

    /// Frees a slot (`Cvar_Unset`).
    fn unset(&mut self, handle: Handle) {
        if let Some(cvar) = self.slots[handle].take() {
            self.modified_flags |= cvar.flags;
            self.names.remove(&key(&cvar.name));
            self.order.retain(|&h| h != handle);
            self.touched.push(handle);
        }
    }

    /// `cvar_restart`: variables made by the user (and by guests, if
    /// `unset_guests`) go, the rest return to their defaults.
    pub fn restart(&mut self, unset_guests: bool, out: &mut Output) {
        let listed: Vec<Handle> = self.newest_first().map(|(h, _)| h).collect();
        for handle in listed {
            let Some(cvar) = self.slot(handle) else {
                continue;
            };
            let made = flag::USER_CREATED | if unset_guests { flag::VM_CREATED } else { 0 };
            if cvar.flags & made != 0 {
                self.unset(handle);
                continue;
            }
            if cvar.flags & (flag::ROM | flag::INIT | flag::NORESTART) == 0 {
                let (name, reset) = (cvar.name.clone(), cvar.reset.clone());
                self.set(&name, Some(&reset), false, out);
            }
        }
    }

    /// `Cvar_Register`: a guest's variable, and its first copy.
    pub fn register(
        &mut self,
        name: &[u8],
        value: &[u8],
        flags: u32,
        out: &mut Output,
    ) -> Result<Handle, Fault> {
        let mut flags = flags;
        let developer = self.integer(b"developer") != 0;
        let warn = |out: &mut Output, text: String| {
            if developer {
                out.print(format!("^3{text}").as_bytes());
            }
        };
        let shown = String::from_utf8_lossy(name).into_owned();
        if flags & (flag::ARCHIVE | flag::ROM) == flag::ARCHIVE | flag::ROM {
            warn(
                out,
                format!(
                    "WARNING: Unsetting CVAR_ROM from cvar '{shown}', since it is also CVAR_ARCHIVE\n"
                ),
            );
            flags &= !flag::ROM;
        }
        for (bit, label) in [
            (flag::USER_CREATED, "CVAR_USER_CREATED"),
            (flag::SERVER_CREATED, "CVAR_SERVER_CREATED"),
            (flag::PROTECTED, "CVAR_PROTECTED"),
            (flag::MODIFIED, "CVAR_MODIFIED"),
            (flag::NONEXISTENT, "CVAR_NONEXISTENT"),
        ] {
            if flags & bit != 0 {
                warn(
                    out,
                    format!("WARNING: VM tried to set {label} on cvar '{shown}'\n"),
                );
                flags &= !bit;
            }
        }
        match self.find(name) {
            Some(h) if self.slot(h).is_some_and(|c| c.flags & flag::PROTECTED != 0) => {
                let old = self.slot(h).map_or(0, |c| c.flags);
                warn(
                    out,
                    format!(
                        "WARNING: VM tried to register protected cvar '{shown}' with value '{}'{}\n",
                        String::from_utf8_lossy(value),
                        if flags & !old != 0 {
                            " and new flags"
                        } else {
                            ""
                        }
                    ),
                );
                Ok(h)
            }
            _ => self.get(name, value, flags | flag::VM_CREATED, out),
        }
    }

    /// `Cvar_Update`: refreshes a guest's copy when the variable changed.
    /// The numbers come from `current`, which may differ from the text when
    /// engine code wrote them directly.
    pub fn update(&self, copy: &mut GuestCopy, current: Option<(f32, i32)>) -> Result<bool, Fault> {
        let handle = usize::try_from(copy.handle)
            .ok()
            .filter(|&h| h < self.slots.len())
            .ok_or_else(|| {
                Fault::Drop(alloc::format!(
                    "Cvar_Update: handle {} out of range",
                    copy.handle
                ))
            })?;
        let Some(cvar) = self.slot(handle) else {
            return Ok(false); // cleared by a cvar_restart
        };
        if cvar.modification_count == copy.modification_count {
            return Ok(false);
        }
        if cvar.string.len() + 1 > GUEST_TEXT {
            return Err(Fault::Drop(format!(
                "Cvar_Update: src {} length {} exceeds MAX_CVAR_VALUE_STRING",
                String::from_utf8_lossy(&cvar.string),
                cvar.string.len()
            )));
        }
        let (value, integer) = current.unwrap_or((cvar.value, cvar.integer));
        copy.modification_count = cvar.modification_count;
        copy.string = cvar.string.clone();
        copy.value = value;
        copy.integer = integer;
        Ok(true)
    }

    /// `Cvar_InfoString` / `Cvar_InfoString_Big`: the variables with `bit`
    /// as an info string. `big` keeps empty values and allows 8192 bytes.
    pub fn info_string(&self, bit: u32, big: bool, out: &mut Output) -> Vec<u8> {
        let mut info = Vec::new();
        for (_, cvar) in self.newest_first().filter(|(_, c)| c.flags & bit != 0) {
            info_set(&mut info, &cvar.name, &cvar.string, big, out);
        }
        info
    }

    /// The archive lines (`Cvar_WriteVariables`).
    pub fn archive(&self, out: &mut Output) -> Vec<u8> {
        let mut text = Vec::new();
        for (_, cvar) in self.newest_first() {
            if cvar.name.eq_ignore_ascii_case(b"cl_cdkey") || cvar.flags & flag::ARCHIVE == 0 {
                continue;
            }
            let value = cvar.latched.as_ref().unwrap_or(&cvar.string);
            if cvar.name.len() + value.len() + 10 > 1024 {
                out.print(
                    format!(
                        "^3WARNING: value of variable \"{}\" too long to write to file\n",
                        String::from_utf8_lossy(&cvar.name)
                    )
                    .as_bytes(),
                );
                continue;
            }
            text.extend_from_slice(b"seta ");
            text.extend_from_slice(&cvar.name);
            text.extend_from_slice(b" \"");
            text.extend_from_slice(value);
            text.extend_from_slice(b"\"\n");
        }
        text
    }
}

/// `Info_SetValueForKey` and its `_Big` variant, with their warnings.
pub fn info_set(info: &mut Vec<u8>, key: &[u8], value: &[u8], big: bool, out: &mut Output) {
    use netcode::info::{FORBIDDEN, Refused};
    if !big {
        match netcode::info::set(info, key, value) {
            Ok(()) => {}
            Err(Refused::Forbidden(c)) => forbidden(c, key, value, out),
            Err(Refused::TooLong) => out.print(b"Info string length exceeded\n"),
        }
        return;
    }
    if let Some(&c) = FORBIDDEN
        .iter()
        .find(|c| key.contains(c) || value.contains(c))
    {
        forbidden(c, key, value, out);
        return;
    }
    netcode::info::remove(info, key);
    let pair_len = 2 + key.len() + value.len();
    if pair_len + info.len() >= 8192 {
        out.print(b"BIG Info string length exceeded\n");
        return;
    }
    // Unlike the small form, the big one appends.
    info.push(b'\\');
    info.extend_from_slice(key);
    info.push(b'\\');
    info.extend_from_slice(value);
}

fn forbidden(c: u8, key: &[u8], value: &[u8], out: &mut Output) {
    out.print(
        &[
            b"^3Can't use keys or values with a '" as &[u8],
            &[c],
            b"': ",
            key,
            b" = ",
            value,
            b"\n",
        ]
        .concat(),
    );
}

impl Cvars {
    /// Creates `sv_cheats`, which the cheat protection reads.
    pub fn init(&mut self, out: &mut Output) -> Result<(), Fault> {
        self.cheats = Some(self.get(b"sv_cheats", b"1", flag::ROM | flag::SYSTEMINFO, out)?);
        Ok(())
    }

    /// For `unset`: only variables the user made may go.
    pub fn unset_user(&mut self, name: &[u8], command: &[u8], out: &mut Output) {
        let Some(handle) = self.find(name) else {
            return;
        };
        let cvar = self.slot(handle).expect("found");
        if cvar.flags & flag::USER_CREATED != 0 {
            self.unset(handle);
        } else {
            out.print(
                &[
                    b"Error: " as &[u8],
                    command,
                    b": Variable ",
                    &cvar.name,
                    b" is not user created.\n",
                ]
                .concat(),
            );
        }
    }

    /// Marks a variable with an extra flag (`seta`, `setu`, `sets`).
    pub fn add_flag(&mut self, handle: Handle, bit: u32) {
        let cvar = self.slot_mut(handle);
        if cvar.flags & bit == 0 {
            cvar.flags |= bit;
            self.modified_flags |= bit;
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use alloc::vec::Vec;

    use super::*;

    fn fresh() -> (Cvars, Output) {
        let mut out = Output::default();
        let mut c = Cvars::new();
        c.init(&mut out).unwrap();
        (c, out)
    }

    #[test]
    fn get_keeps_an_existing_value_and_adds_flags() {
        let (mut c, mut out) = fresh();
        let h = c.get(b"r_mode", b"3", flag::ARCHIVE, &mut out).unwrap();
        assert_eq!(c.get(b"R_MODE", b"4", flag::LATCH, &mut out).unwrap(), h);
        let v = c.slot(h).unwrap();
        assert_eq!(v.string, b"3");
        assert_eq!(v.flags, flag::ARCHIVE | flag::LATCH);
        assert_eq!(v.integer, 3);
    }

    #[test]
    fn user_value_survives_and_code_value_becomes_default() {
        let (mut c, mut out) = fresh();
        c.set(b"name", Some(b"Grunt"), false, &mut out);
        let h = c.find(b"name").unwrap();
        assert_ne!(c.slot(h).unwrap().flags & flag::USER_CREATED, 0);
        c.get(b"name", b"Player", flag::USERINFO, &mut out).unwrap();
        let v = c.slot(h).unwrap();
        assert_eq!(v.string, b"Grunt");
        assert_eq!(v.reset, b"Player");
        assert_eq!(v.flags, flag::USERINFO);
    }

    #[test]
    fn protections_print_and_refuse() {
        let (mut c, mut out) = fresh();
        c.get(b"version", b"1", flag::ROM, &mut out).unwrap();
        c.set(b"version", Some(b"2"), false, &mut out);
        assert_eq!(c.string(b"version"), b"1");
        assert_eq!(out.take(), vec![b"version is read only.\n".to_vec()]);
        c.get(b"cheaty", b"0", flag::CHEAT, &mut out).unwrap();
        c.set(b"sv_cheats", Some(b"0"), true, &mut out);
        c.set(b"cheaty", Some(b"1"), false, &mut out);
        assert_eq!(out.take(), vec![b"cheaty is cheat protected.\n".to_vec()]);
    }

    #[test]
    fn latch_notes_the_value_until_restart() {
        let (mut c, mut out) = fresh();
        let h = c
            .get(b"sv_maxclients", b"8", flag::LATCH, &mut out)
            .unwrap();
        c.set(b"sv_maxclients", Some(b"12"), false, &mut out);
        assert_eq!(c.slot(h).unwrap().string, b"8");
        assert_eq!(c.slot(h).unwrap().latched.as_deref(), Some(&b"12"[..]));
        assert_eq!(c.slot(h).unwrap().modification_count, 2);
        c.get(b"sv_maxclients", b"8", 0, &mut out).unwrap();
        assert_eq!(c.slot(h).unwrap().string, b"12");
        assert_eq!(c.slot(h).unwrap().latched, None);
    }

    #[test]
    fn range_check_rewrites_with_warning() {
        let (mut c, mut out) = fresh();
        let h = c.get(b"com_maxfps", b"85", 0, &mut out).unwrap();
        out.take();
        c.check_range(
            h,
            Range {
                min: 0.0,
                max: 1000.0,
                integral: true,
            },
            &mut out,
        );
        c.set(b"com_maxfps", Some(b"2.5"), true, &mut out);
        assert_eq!(c.string(b"com_maxfps"), b"2");
        assert_eq!(
            out.take(),
            vec![b"WARNING: cvar 'com_maxfps' must be integral, setting to 2\n".to_vec()]
        );
        c.set(b"com_maxfps", Some(b"x"), true, &mut out);
        assert_eq!(c.string(b"com_maxfps"), b"85");
        c.set(b"com_maxfps", Some(b"5000"), true, &mut out);
        assert_eq!(
            out.take().pop().unwrap(),
            b"WARNING: cvar 'com_maxfps' out of range (max 1000), setting to 1000\n".to_vec()
        );
    }

    #[test]
    fn freed_slots_are_reused_first() {
        let (mut c, mut out) = fresh();
        let a = c.set(b"a", Some(b"1"), false, &mut out).unwrap();
        let b = c.set(b"b", Some(b"1"), false, &mut out).unwrap();
        c.unset_user(b"a", b"unset", &mut out);
        let d = c.get(b"d", b"1", 0, &mut out).unwrap();
        assert_eq!(d, a);
        assert!(b > a);
        let names: Vec<_> = c.newest_first().map(|(_, v)| v.name.clone()).collect();
        assert_eq!(
            names,
            vec![b"d".to_vec(), b"b".to_vec(), b"sv_cheats".to_vec()]
        );
    }

    #[test]
    fn info_string_oldest_pair_first() {
        let (mut c, mut out) = fresh();
        c.get(b"one", b"1", flag::SERVERINFO, &mut out).unwrap();
        c.get(b"two", b"2", flag::SERVERINFO, &mut out).unwrap();
        assert_eq!(
            c.info_string(flag::SERVERINFO, false, &mut out),
            b"\\one\\1\\two\\2"
        );
    }

    #[test]
    fn guest_copy_follows_changes() {
        let (mut c, mut out) = fresh();
        let h = c
            .register(b"g_gametype", b"0", flag::SERVERINFO, &mut out)
            .unwrap();
        let mut copy = GuestCopy {
            handle: h as i32,
            modification_count: -1,
            ..Default::default()
        };
        assert!(c.update(&mut copy, None).unwrap());
        assert_eq!(copy.string, b"0");
        assert!(!c.update(&mut copy, None).unwrap());
        c.set(b"g_gametype", Some(b"4"), true, &mut out);
        assert!(c.update(&mut copy, None).unwrap());
        assert_eq!(copy.integer, 4);
        copy.handle = 5000;
        assert!(c.update(&mut copy, None).is_err());
    }
}
