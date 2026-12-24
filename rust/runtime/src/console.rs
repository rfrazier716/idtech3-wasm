//! The console: runs a command line against the command list and the
//! cvars, and the console's own commands (`set` and its family, `toggle`,
//! `reset`, `unset`, `print`, the listings, `exec`, `vstr`, `echo`,
//! `wait`).
//!
//! A line runs as: a listed command (moved to the front of the list), else
//! a cvar (shown, or set to the rest of the line), else it is unclaimed and
//! the caller offers it to the guests and the server. Work only engine code
//! outside Rust can do comes back as an [`Outcome`] to carry out.
use crate::buffer::{CommandBuffer, Reading};
use crate::commands::{Builtin, Commands, Handler};
use crate::cvars::{Cvar, Cvars, flag};
use crate::number;
use crate::output::{Fault, Output};
use crate::tokens::Tokens;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// What is left to do after a line ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// Run this engine command; the line's words are current.
    Foreign(usize),
    /// Run this operator command on the server host (M3.9a);
    /// the value indexes `server_host::OPERATOR_COMMANDS` and
    /// the line's words are current in `tokens`.
    Operator(usize),
    /// Nobody here knows the line.
    Unclaimed,
    /// `exec`: read this file and hand it to [`Console::exec_file`].
    ReadScript {
        file: Vec<u8>,
        quiet: bool,
    },
}

#[derive(Default)]
pub struct Console {
    pub cvars: Cvars,
    pub commands: Commands,
    pub buffer: CommandBuffer,
    pub tokens: Tokens,
    pub out: Output,
}

const CVAR_COMMANDS: [(&[u8], Builtin); 11] = [
    (b"print", Builtin::Print),
    (b"toggle", Builtin::Toggle),
    (b"set", Builtin::Set),
    (b"sets", Builtin::Set),
    (b"setu", Builtin::Set),
    (b"seta", Builtin::Set),
    (b"reset", Builtin::Reset),
    (b"unset", Builtin::Unset),
    (b"cvarlist", Builtin::CvarList),
    (b"cvar_modified", Builtin::CvarModified),
    (b"cvar_restart", Builtin::CvarRestart),
];

const SCRIPT_COMMANDS: [(&[u8], Builtin); 6] = [
    (b"cmdlist", Builtin::CmdList),
    (b"exec", Builtin::Exec),
    (b"execq", Builtin::Exec),
    (b"vstr", Builtin::Vstr),
    (b"echo", Builtin::Echo),
    (b"wait", Builtin::Wait),
];

impl Console {
    /// The cvar registry and the output queue borrowed
    /// together: registry writes report through `out`, and
    /// callers holding the console behind an accessor (the
    /// binder's shared console, M3.11) cannot split the
    /// fields themselves.
    pub fn cvars_and_out(&mut self) -> (&mut Cvars, &mut Output) {
        (&mut self.cvars, &mut self.out)
    }

    pub fn new() -> Self {
        Self::default()
    }

    /// `Cvar_Init`: `sv_cheats` and the cvar commands.
    pub fn init_cvars(&mut self) -> Result<(), Fault> {
        self.cvars.init(&mut self.out)?;
        for (name, builtin) in CVAR_COMMANDS {
            self.add_command(name, Handler::Builtin(builtin));
        }
        Ok(())
    }

    /// `Cmd_Init`: the script commands.
    pub fn init_commands(&mut self) {
        for (name, builtin) in SCRIPT_COMMANDS {
            self.add_command(name, Handler::Builtin(builtin));
        }
    }

    /// `Cmd_AddCommand`.
    pub fn add_command(&mut self, name: &[u8], handler: Handler) {
        if !self.commands.add(name, handler) && handler != Handler::Guest {
            self.out
                .print(&[b"Cmd_AddCommand: " as &[u8], name, b" already defined\n"].concat());
        }
    }

    /// `Cmd_RemoveCommandSafe`: guests may remove only their own.
    pub fn remove_guest_command(&mut self, name: &[u8]) -> Result<(), Fault> {
        match self.commands.find(name) {
            None => Ok(()),
            Some(c) if c.handler != Handler::Guest => Err(Fault::Drop(format!(
                "Restricted source tried to remove system command \"{}\"",
                String::from_utf8_lossy(name)
            ))),
            Some(_) => {
                self.commands.remove(name);
                Ok(())
            }
        }
    }

    fn dprint(&mut self, text: &[u8]) {
        if self.cvars.integer(b"developer") != 0 {
            self.out.print(text);
        }
    }

    /// `Cbuf_ExecuteText(EXEC_INSERT/EXEC_APPEND)`.
    pub fn insert_text(&mut self, text: &[u8]) {
        self.buffer.insert(text, &mut self.out);
    }

    pub fn add_text(&mut self, text: &[u8]) {
        self.buffer.add(text, &mut self.out);
    }

    /// The next buffered command, if one may run now.
    pub fn next_command(&mut self, reading: &mut Reading) -> Option<Vec<u8>> {
        self.buffer.next(reading)
    }

    /// Notes an immediate command for developers (`EXEC_NOW`).
    pub fn note_now(&mut self, text: Option<&[u8]>) {
        let shown = match text {
            Some(t) => t.to_vec(),
            None => self.buffer.text().to_vec(),
        };
        self.dprint(&[b"^3EXEC_NOW " as &[u8], &shown, b"\n"].concat());
    }

    /// `Cmd_ExecuteString`: runs one line.
    pub fn execute(&mut self, line: &[u8]) -> Outcome {
        self.tokens.split(line, false);
        if self.tokens.count() == 0 {
            return Outcome::Done;
        }
        let name = self.tokens.arg(0).to_vec();
        match self.commands.take_for_run(&name) {
            Some(Handler::Foreign(f)) => return Outcome::Foreign(f),
            Some(Handler::Operator(op)) => return Outcome::Operator(op),
            Some(Handler::Builtin(b)) => return self.builtin(b),
            Some(Handler::Guest) | None => {}
        }
        if self.cvar_command() {
            return Outcome::Done;
        }
        Outcome::Unclaimed
    }

    /// `Cvar_Command`: a line naming a cvar shows it or sets it.
    fn cvar_command(&mut self) -> bool {
        let Some(handle) = self.cvars.find(self.tokens.arg(0)) else {
            return false;
        };
        if self.tokens.count() == 1 {
            let cvar = self.cvars.slot(handle).expect("found").clone();
            self.show(&cvar);
            return true;
        }
        let name = self.cvars.slot(handle).expect("found").name.clone();
        let value = self.tokens.args();
        self.cvars.set(&name, Some(&value), false, &mut self.out);
        true
    }

    /// `Cvar_Print`.
    fn show(&mut self, v: &Cvar) {
        let out = &mut self.out;
        out.print(&[b"\"" as &[u8], &v.name, b"\" is:\"", &v.string, b"^7\""].concat());
        if v.flags & flag::ROM == 0 {
            if v.string.eq_ignore_ascii_case(&v.reset) {
                out.print(b", the default");
            } else {
                out.print(&[b" default:\"" as &[u8], &v.reset, b"^7\""].concat());
            }
        }
        out.print(b"\n");
        if let Some(latched) = &v.latched {
            out.print(&[b"latched: \"" as &[u8], latched, b"\"\n"].concat());
        }
        if let Some(d) = &v.description {
            out.print(&[d as &[u8], b"\n"].concat());
        }
    }

    fn arg(&self, n: usize) -> Vec<u8> {
        self.tokens.arg(n).to_vec()
    }

    fn builtin(&mut self, b: Builtin) -> Outcome {
        let argc = self.tokens.count();
        match b {
            Builtin::Print => self.print_cvar(),
            Builtin::Toggle => self.toggle(),
            Builtin::Set => {
                let cmd = self.arg(0);
                if argc < 2 {
                    self.out
                        .print(&[b"usage: " as &[u8], &cmd, b" <variable> <value>\n"].concat());
                } else if argc == 2 {
                    self.print_cvar();
                } else {
                    let value = self.tokens.args_from(2);
                    let name = self.arg(1);
                    if let Some(h) = self.cvars.set(&name, Some(&value), false, &mut self.out) {
                        match cmd.get(3) {
                            Some(b'a') => self.cvars.add_flag(h, flag::ARCHIVE),
                            Some(b'u') => self.cvars.add_flag(h, flag::USERINFO),
                            Some(b's') => self.cvars.add_flag(h, flag::SERVERINFO),
                            _ => {}
                        }
                    }
                }
            }
            Builtin::Reset => {
                if argc != 2 {
                    self.out.print(b"usage: reset <variable>\n");
                } else {
                    let name = self.arg(1);
                    self.cvars.set(&name, None, false, &mut self.out);
                }
            }
            Builtin::Unset => {
                if argc != 2 {
                    let cmd = self.arg(0);
                    self.out
                        .print(&[b"Usage: " as &[u8], &cmd, b" <varname>\n"].concat());
                } else {
                    let (name, cmd) = (self.arg(1), self.arg(0));
                    self.cvars.unset_user(&name, &cmd, &mut self.out);
                }
            }
            Builtin::CvarList => self.list_cvars(false),
            Builtin::CvarModified => self.list_cvars(true),
            Builtin::CvarRestart => self.cvars.restart(false, &mut self.out),
            Builtin::CmdList => {
                let pattern = (argc > 1).then(|| self.arg(1));
                let mut shown = 0;
                let mut text = Vec::new();
                for c in self.commands.iter() {
                    if pattern
                        .as_ref()
                        .is_some_and(|p| !vfs::matches_name(p, &c.name))
                    {
                        continue;
                    }
                    text.push([&c.name as &[u8], b"\n"].concat());
                    shown += 1;
                }
                for t in text {
                    self.out.print(&t);
                }
                self.out.print(format!("{shown} commands\n").as_bytes());
            }
            Builtin::Exec => {
                let quiet = self.tokens.arg(0).eq_ignore_ascii_case(b"execq");
                if argc != 2 {
                    let (q, n) = if quiet {
                        ("q", " without notification")
                    } else {
                        ("", "")
                    };
                    self.out.print(
                        format!("exec{q} <filename> : execute a script file{n}\n").as_bytes(),
                    );
                    return Outcome::Done;
                }
                return Outcome::ReadScript {
                    file: script_name(self.tokens.arg(1)),
                    quiet,
                };
            }
            Builtin::Vstr => {
                if argc != 2 {
                    self.out
                        .print(b"vstr <variablename> : execute a variable command\n");
                } else {
                    let text = [self.cvars.string(self.tokens.arg(1)), b"\n"].concat();
                    self.buffer.insert(&text, &mut self.out);
                }
            }
            Builtin::Echo => {
                let text = [&self.tokens.args() as &[u8], b"\n"].concat();
                self.out.print(&text);
            }
            Builtin::Wait => {
                self.buffer.wait = if argc == 2 {
                    let n = number::atoi(self.tokens.arg(1));
                    if n < 0 { 1 } else { n }
                } else {
                    1
                };
            }
        }
        Outcome::Done
    }

    /// The second half of `exec`: the file's text, `None` when it could not
    /// be read.
    pub fn exec_file(&mut self, file: &[u8], quiet: bool, text: Option<&[u8]>) {
        match text {
            None => self
                .out
                .print(&[b"couldn't exec " as &[u8], file, b"\n"].concat()),
            Some(text) => {
                if !quiet {
                    self.out
                        .print(&[b"execing " as &[u8], file, b"\n"].concat());
                }
                let text = &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())];
                self.buffer.insert(text, &mut self.out);
            }
        }
    }

    /// `Cvar_Print_f`.
    fn print_cvar(&mut self) {
        if self.tokens.count() != 2 {
            self.out.print(b"usage: print <variable>\n");
            return;
        }
        let name = self.arg(1);
        match self.cvars.by_name(&name).cloned() {
            Some(v) => self.show(&v),
            None => self
                .out
                .print(&[b"Cvar " as &[u8], &name, b" does not exist.\n"].concat()),
        }
    }

    /// `Cvar_Toggle_f`.
    fn toggle(&mut self) {
        let c = self.tokens.count();
        if c < 2 {
            self.out
                .print(b"usage: toggle <variable> [value1, value2, ...]\n");
            return;
        }
        let name = self.arg(1);
        if c == 2 {
            let off = self.cvars.value(&name) == 0.0;
            let text = if off { b"1" } else { b"0" };
            self.cvars.set(&name, Some(text), false, &mut self.out);
            return;
        }
        if c == 3 {
            self.out.print(b"toggle: nothing to toggle to\n");
            return;
        }
        let current = self.cvars.string(&name).to_vec();
        let mut next = self.arg(2);
        for i in 2..c - 1 {
            if current == self.tokens.arg(i) {
                next = self.arg(i + 1);
                break;
            }
        }
        self.cvars.set(&name, Some(&next), false, &mut self.out);
    }

    /// `cvarlist` and `cvar_modified`.
    fn list_cvars(&mut self, modified_only: bool) {
        let pattern = (self.tokens.count() > 1).then(|| self.arg(1));
        let mut lines = Vec::new();
        let mut counted = 0;
        for (_, v) in self.cvars.newest_first() {
            let value = v.latched.as_ref().unwrap_or(&v.string);
            if modified_only {
                if v.modification_count == 0 || *value == v.reset {
                    continue;
                }
                counted += 1;
            } else {
                counted += 1;
            }
            if pattern
                .as_ref()
                .is_some_and(|p| !vfs::matches_name(p, &v.name))
            {
                continue;
            }
            let mut line: Vec<u8> = [
                (flag::SERVERINFO, b'S'),
                (flag::SYSTEMINFO, b's'),
                (flag::USERINFO, b'U'),
                (flag::ROM, b'R'),
                (flag::INIT, b'I'),
                (flag::ARCHIVE, b'A'),
                (flag::LATCH, b'L'),
                (flag::CHEAT, b'C'),
                (flag::USER_CREATED, b'?'),
            ]
            .iter()
            .map(|&(bit, c)| if v.flags & bit != 0 { c } else { b' ' })
            .collect();
            line.push(b' ');
            line.extend_from_slice(&v.name);
            line.extend_from_slice(b" \"");
            if modified_only {
                line.extend_from_slice(value);
                line.extend_from_slice(b"\", default \"");
                line.extend_from_slice(&v.reset);
            } else {
                line.extend_from_slice(&v.string);
            }
            line.extend_from_slice(b"\"\n");
            lines.push(line);
        }
        for line in lines {
            self.out.print(&line);
        }
        if modified_only {
            self.out
                .print(format!("\n{counted} total modified cvars\n").as_bytes());
        } else {
            self.out
                .print(format!("\n{counted} total cvars\n").as_bytes());
            self.out
                .print(format!("{} cvar indexes\n", self.cvars.slots_used()).as_bytes());
        }
    }
}

/// `exec`'s file name: cut to 63 bytes, `.cfg` added (and cut again) when
/// the last path part has no extension.
pub fn script_name(arg: &[u8]) -> Vec<u8> {
    const MAX_QPATH: usize = 64;
    let mut name = arg[..arg.len().min(MAX_QPATH - 1)].to_vec();
    let dot = name.iter().rposition(|&c| c == b'.');
    let slash = name.iter().rposition(|&c| c == b'/');
    let has_extension = match (dot, slash) {
        (Some(d), Some(s)) => s < d,
        (Some(_), None) => true,
        (None, _) => false,
    };
    if !has_extension {
        name.extend_from_slice(b".cfg");
        name.truncate(MAX_QPATH - 1);
    }
    name
}

#[cfg(test)]
mod tests {

    use super::*;
    use alloc::string::String;

    fn console() -> Console {
        let mut c = Console::new();
        c.init_cvars().unwrap();
        c.init_commands();
        c.out.take();
        c
    }

    fn text(c: &mut Console) -> String {
        c.out
            .take()
            .into_iter()
            .map(|t| String::from_utf8(t).unwrap())
            .collect()
    }

    #[test]
    fn set_family_and_cvar_lines() {
        let mut c = console();
        assert_eq!(c.execute(b"seta name Grunt"), Outcome::Done);
        assert_ne!(c.cvars.flags(b"name").unwrap() & flag::ARCHIVE, 0);
        assert_eq!(c.execute(b"SETA other x"), Outcome::Done);
        assert_eq!(c.cvars.flags(b"other").unwrap() & flag::ARCHIVE, 0);
        c.execute(b"name");
        assert_eq!(text(&mut c), "\"name\" is:\"Grunt^7\", the default\n");
        c.execute(b"name two words");
        assert_eq!(c.cvars.string(b"name"), b"two words");
        assert_eq!(c.execute(b"nosuch thing"), Outcome::Unclaimed);
    }

    #[test]
    fn toggle_cycles() {
        let mut c = console();
        c.execute(b"set x 0");
        c.execute(b"toggle x");
        assert_eq!(c.cvars.string(b"x"), b"1");
        c.execute(b"toggle x a b c");
        assert_eq!(c.cvars.string(b"x"), b"a");
        c.execute(b"toggle x a b c");
        assert_eq!(c.cvars.string(b"x"), b"b");
    }

    #[test]
    fn exec_and_vstr_insert() {
        let mut c = console();
        assert_eq!(
            c.execute(b"exec autoexec"),
            Outcome::ReadScript {
                file: b"autoexec.cfg".to_vec(),
                quiet: false
            }
        );
        c.exec_file(b"autoexec.cfg", false, Some(b"set a 1"));
        assert_eq!(text(&mut c), "execing autoexec.cfg\n");
        c.execute(b"set v \"echo hi\"");
        c.execute(b"vstr v");
        let mut r = Reading::default();
        assert_eq!(c.next_command(&mut r).unwrap(), b"echo hi");
        assert_eq!(c.next_command(&mut r).unwrap(), b"");
        assert_eq!(c.next_command(&mut r).unwrap(), b"set a 1");
    }

    #[test]
    fn cmdlist_shows_recent_first() {
        let mut c = console();
        c.execute(b"echo hi");
        c.out.take();
        c.execute(b"cmdlist e*");
        assert_eq!(text(&mut c), "echo\nexecq\nexec\n3 commands\n");
    }

    #[test]
    fn script_names() {
        assert_eq!(script_name(b"a"), b"a.cfg");
        assert_eq!(script_name(b"a.txt"), b"a.txt");
        assert_eq!(script_name(b"x.d/a"), b"x.d/a.cfg");
    }
}
