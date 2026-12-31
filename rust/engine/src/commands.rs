//! The command list: names the console runs, and who answers each.
//!
//! Kept from the reference (`cmd.c`) because players can see it: names
//! match without regard to ASCII case (removal is the exception: exact
//! match), a new command goes to the front, a command that runs moves to
//! the front (so `cmdlist` shows the most recently used first), and adding
//! a name twice keeps the first, with a warning unless the second has no
//! handler.
use alloc::vec::Vec;

/// Who answers a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    /// Engine code outside Rust; the value identifies it to the binder.
    Foreign(usize),
    /// Nobody here: a guest handles it (it is listed for completion).
    Guest,
    /// The server host's operator commands (M3.9a); the value
    /// indexes `server_host::OPERATOR_COMMANDS`.
    Operator(usize),
    /// The console itself.
    Builtin(Builtin),
}

/// The console's own commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Print,
    Toggle,
    /// `set`, `sets`, `setu`, `seta`: told apart by the name typed.
    Set,
    Reset,
    Unset,
    CvarList,
    CvarModified,
    CvarRestart,
    CmdList,
    /// `exec`, `execq`.
    Exec,
    Vstr,
    Echo,
    Wait,
}

#[derive(Clone, Debug)]
pub struct Command {
    pub name: Vec<u8>,
    pub handler: Handler,
    /// Argument completion, outside Rust.
    pub completion: Option<usize>,
}

#[derive(Default)]
pub struct Commands {
    /// Front first.
    list: Vec<Command>,
}

impl Commands {
    pub fn iter(&self) -> impl Iterator<Item = &Command> {
        self.list.iter()
    }

    pub fn find(&self, name: &[u8]) -> Option<&Command> {
        self.list.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Adds a command at the front. `false` when the name is taken; that is
    /// worth a warning when `handler` is not [`Handler::Guest`].
    pub fn add(&mut self, name: &[u8], handler: Handler) -> bool {
        if self.find(name).is_some() {
            return false;
        }
        self.list.insert(
            0,
            Command {
                name: name.to_vec(),
                handler,
                completion: None,
            },
        );
        true
    }

    pub fn set_completion(&mut self, name: &[u8], completion: usize) {
        if let Some(c) = self
            .list
            .iter_mut()
            .find(|c| c.name.eq_ignore_ascii_case(name))
        {
            c.completion = Some(completion);
        }
    }

    /// Removes the command named exactly `name`.
    pub fn remove(&mut self, name: &[u8]) {
        if let Some(at) = self.list.iter().position(|c| c.name == name) {
            self.list.remove(at);
        }
    }

    /// Finds the command for a line about to run and moves it to the front.
    pub fn take_for_run(&mut self, name: &[u8]) -> Option<Handler> {
        let at = self
            .list
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(name))?;
        let command = self.list.remove(at);
        let handler = command.handler;
        self.list.insert(0, command);
        Some(handler)
    }
}

#[cfg(test)]
mod tests {

    use alloc::vec::Vec;

    use super::*;

    #[test]
    fn newest_and_most_recently_run_first() {
        let mut c = Commands::default();
        assert!(c.add(b"a", Handler::Guest));
        assert!(c.add(b"b", Handler::Foreign(7)));
        assert!(!c.add(b"A", Handler::Foreign(1)));
        let names = |c: &Commands| c.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&c), [b"b".to_vec(), b"a".to_vec()]);
        assert_eq!(c.take_for_run(b"A"), Some(Handler::Guest));
        assert_eq!(names(&c), [b"a".to_vec(), b"b".to_vec()]);
        c.remove(b"B");
        assert_eq!(c.iter().count(), 2);
        c.remove(b"b");
        assert_eq!(c.iter().count(), 1);
    }
}
