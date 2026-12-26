//! Console tab completion dispatch, from `Field_AutoComplete`
//! and friends in `common.c` (Emscripten removal E4.3, beside
//! the product).
//!
//! C shape: completion state lived in file statics
//! (`completionString`, `shortestMatch`, `matchCount`,
//! `completionField`), candidate sources were callback
//! function pointers registered per command, and the field was
//! mutated in place while matches printed through `Com_Printf`.
//! The console presentation slice (E2.3) deliberately left tab
//! doing nothing because this engine straddled the E2/E4
//! boundary.
//!
//! Rust shape: [`complete`] is a pure function over the field
//! text, the console's command and cvar registries, registered
//! argument-completion kinds, and candidate lists the caller
//! supplies for file, key, and player names. It answers the
//! new field, cursor, printed lines, and any dispatch the
//! wiring slice still owes a foreign callback. Behavior
//! preserved from C, because players can observe it:
//! case-insensitive prefix matching, completion to the
//! shortest common prefix, a trailing space on a unique
//! match, the `]field` echo plus match list when ambiguous,
//! cvar matches printed with values, compound commands after
//! `;`, autochat backslash insertion, and player-name cycling
//! on repeated tab.

use alloc::string::String;
use alloc::vec::Vec;

use crate::console::Console;

/// Edit field capacity (`MAX_EDIT_LINE`, qcommon.h:750),
/// terminator included, so text caps at 255 bytes.
pub const MAX_FIELD_BYTES: usize = 255;

/// What completes a command's argument. The named kinds are
/// the registrations C made; `Foreign` is a callback outside
/// Rust, identified the way [`crate::commands::Handler`] does,
/// and comes back as a dispatch value instead of running.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompletionKind {
    /// `Cmd_CompleteCfgName`: `.cfg` files in the root.
    ConfigFile,
    /// `Cvar_CompleteCvarName`.
    CvarName,
    /// `Field_CompleteKeyname` (bind/unbind arguments).
    KeyName,
    /// `Field_CompleteFilename` with its directory, extension,
    /// and purity facts.
    FileName {
        dir: String,
        ext: String,
        strip_ext: bool,
        allow_non_pure: bool,
    },
    /// `Field_CompletePlayerName` (sayto and friends).
    PlayerName,
    /// A completion callback outside Rust.
    Foreign(usize),
}

/// Argument-completion registrations by command name,
/// case-insensitive like command lookup. Defaults are the
/// registrations `cmd.c`, `cvar.c`, and `common.c` made.
#[derive(Clone, Debug, Default)]
pub struct CompletionRegistry {
    entries: Vec<(String, CompletionKind)>,
}

impl CompletionRegistry {
    pub fn new() -> Self {
        let mut registry = CompletionRegistry::default();
        for name in ["exec", "execq", "writeconfig"] {
            registry.register(name, CompletionKind::ConfigFile);
        }
        for name in [
            "vstr", "toggle", "set", "sets", "setu", "seta", "reset", "unset",
        ] {
            registry.register(name, CompletionKind::CvarName);
        }
        registry
    }

    pub fn register(&mut self, command: &str, kind: CompletionKind) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|(name, _)| name.eq_ignore_ascii_case(command))
        {
            entry.1 = kind;
        } else {
            self.entries.push((String::from(command), kind));
        }
    }

    pub fn kind(&self, command: &str) -> Option<&CompletionKind> {
        self.entries
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(command))
            .map(|(_, kind)| kind)
    }
}

/// Candidate names the caller supplies for kinds whose source
/// is outside the console registries. File names arrive
/// already filtered by directory and extension (the E4.2
/// storage leg owns listing); key names from the key table;
/// player names from client or server state.
#[derive(Clone, Debug, Default)]
pub struct CompletionCandidates {
    pub files: Vec<String>,
    pub keys: Vec<String>,
    pub players: Vec<String>,
}

/// A dispatch the wiring slice owes: run this foreign
/// completion callback for the named command and argument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionDispatch {
    pub command: String,
    pub args: String,
    pub arg_num: usize,
    pub foreign: usize,
}

/// The result of one tab press.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionOutcome {
    pub field: String,
    pub cursor: usize,
    /// Lines C printed through `Com_Printf`, without the
    /// trailing newline each carried.
    pub printed: Vec<String>,
    pub dispatch: Option<CompletionDispatch>,
    /// How many candidates matched the completed prefix.
    pub match_count: usize,
}

/// Complete the field at tab. `autochat` is `con_autochat`;
/// when on, a field that does not start with a slash gains a
/// backslash so completion cannot turn chat into a command
/// silently, exactly as C inserted it.
pub fn complete(
    field: &str,
    console: &Console,
    registry: &CompletionRegistry,
    candidates: &CompletionCandidates,
    autochat: bool,
) -> CompletionOutcome {
    let mut field = String::from(field);
    field.truncate(MAX_FIELD_BYTES);
    complete_command(
        &mut field, console, registry, candidates, autochat, true, true,
    )
}

fn outcome(field: &str, printed: Vec<String>, match_count: usize) -> CompletionOutcome {
    CompletionOutcome {
        cursor: field.len(),
        field: String::from(field),
        printed,
        dispatch: None,
        match_count,
    }
}

/// Split like `Cmd_TokenizeStringIgnoreQuotes` for completion
/// purposes: whitespace separates, quotes are ordinary.
fn words(text: &str) -> Vec<&str> {
    text.split(|c: char| c.is_ascii_whitespace() || (c as u32) < 32)
        .filter(|word| !word.is_empty())
        .collect()
}

fn complete_command(
    field: &mut String,
    console: &Console,
    registry: &CompletionRegistry,
    candidates: &CompletionCandidates,
    autochat: bool,
    do_commands: bool,
    do_cvars: bool,
) -> CompletionOutcome {
    // Skip leading whitespace and quotes (Com_SkipCharset).
    let skipped = field.len() - field.trim_start_matches([' ', '"']).len();
    let cmd = String::from(&field[skipped..]);
    let tokens: Vec<String> = words(&cmd).iter().map(|word| String::from(*word)).collect();
    let mut completion_argument = tokens.len();
    let trailing_space = cmd.ends_with(' ');
    let mut completion_string: String = if trailing_space {
        completion_argument += 1;
        String::new()
    } else {
        tokens.last().cloned().unwrap_or_default()
    };

    if autochat && !field.is_empty() && !field.starts_with('\\') {
        if !field.starts_with('/') {
            if field.len() >= MAX_FIELD_BYTES {
                return outcome(field, Vec::new(), 0);
            }
            field.insert(0, '\\');
        } else {
            field.replace_range(0..1, "\\");
        }
    }

    if completion_argument > 1 {
        let base = String::from(tokens[0].trim_start_matches(['\\', '/']));
        // Compound command: complete after the first separator.
        if let Some(at) = cmd.find(';') {
            let head = String::from(&field[..skipped + at + 1]);
            let mut tail = String::from(&field[skipped + at + 1..]);
            let inner =
                complete_command(&mut tail, console, registry, candidates, false, true, true);
            let mut printed = inner.printed;
            let dispatch = inner.dispatch;
            let completed = alloc::format!("{head}{}", inner.field);
            *field = completed;
            if printed.is_empty() && dispatch.is_none() {
                printed = Vec::new();
            }
            return CompletionOutcome {
                cursor: field.len(),
                field: field.clone(),
                printed,
                dispatch,
                match_count: inner.match_count,
            };
        }
        return complete_argument(
            field,
            &base,
            &cmd,
            completion_argument,
            &completion_string,
            &ArgumentSources {
                console,
                registry,
                candidates,
            },
        );
    }

    completion_string = String::from(completion_string.trim_start_matches(['\\', '/']));
    if completion_string.is_empty() {
        return outcome(field, Vec::new(), 0);
    }
    let mut matches: Vec<(String, Option<String>)> = Vec::new();
    if do_commands {
        for command in console.commands.iter() {
            let name = String::from_utf8_lossy(&command.name).into_owned();
            if starts_with_ignore_case(&name, &completion_string) {
                matches.push((name, None));
            }
        }
    }
    if do_cvars {
        for (_, cvar) in console.cvars.newest_first() {
            let name = String::from_utf8_lossy(&cvar.name).into_owned();
            if starts_with_ignore_case(&name, &completion_string) {
                let value = String::from_utf8_lossy(console.cvars.string(&cvar.name)).into_owned();
                matches.push((name, Some(truncate_value(&value))));
            }
        }
    }
    finish(field, &completion_string, &matches)
}

struct ArgumentSources<'a> {
    console: &'a Console,
    registry: &'a CompletionRegistry,
    candidates: &'a CompletionCandidates,
}

fn complete_argument(
    field: &mut String,
    base: &str,
    cmd: &str,
    arg_num: usize,
    completion_string: &str,
    sources: &ArgumentSources<'_>,
) -> CompletionOutcome {
    let console = sources.console;
    let registry = sources.registry;
    let candidates = sources.candidates;
    let kind = registry.kind(base).cloned().or_else(|| {
        console
            .commands
            .find(base.as_bytes())
            .and_then(|command| command.completion)
            .map(CompletionKind::Foreign)
    });
    let Some(kind) = kind else {
        return outcome(field, Vec::new(), 0);
    };
    match kind {
        CompletionKind::Foreign(foreign) => CompletionOutcome {
            cursor: field.len(),
            field: field.clone(),
            printed: Vec::new(),
            dispatch: Some(CompletionDispatch {
                command: String::from(base),
                args: String::from(cmd),
                arg_num,
                foreign,
            }),
            match_count: 0,
        },
        CompletionKind::CvarName => {
            let matches: Vec<(String, Option<String>)> = console
                .cvars
                .newest_first()
                .map(|(_, cvar)| String::from_utf8_lossy(&cvar.name).into_owned())
                .filter(|name| starts_with_ignore_case(name, completion_string))
                .map(|name| (name, None))
                .collect();
            finish(field, completion_string, &matches)
        }
        CompletionKind::ConfigFile | CompletionKind::FileName { .. } => {
            let matches = plain_matches(&candidates.files, completion_string);
            finish(field, completion_string, &matches)
        }
        CompletionKind::KeyName => {
            let matches = plain_matches(&candidates.keys, completion_string);
            finish(field, completion_string, &matches)
        }
        CompletionKind::PlayerName => {
            complete_player_name(field, completion_string, &candidates.players)
        }
    }
}

fn plain_matches(names: &[String], prefix: &str) -> Vec<(String, Option<String>)> {
    names
        .iter()
        .filter(|name| starts_with_ignore_case(name, prefix))
        .map(|name| (name.clone(), None))
        .collect()
}

/// `Field_Complete` plus the match printing that follows a
/// non-unique completion.
fn finish(
    field: &mut String,
    completion_string: &str,
    matches: &[(String, Option<String>)],
) -> CompletionOutcome {
    if matches.is_empty() {
        return outcome(field, Vec::new(), 0);
    }
    let shortest = shortest_common_prefix(matches.iter().map(|(name, _)| name.as_str()));
    let offset = field.len().saturating_sub(completion_string.len());
    field.truncate(offset);
    field.push_str(&shortest);
    field.truncate(MAX_FIELD_BYTES);
    if matches.len() == 1 {
        if field.len() < MAX_FIELD_BYTES {
            field.push(' ');
        }
        return outcome(field, Vec::new(), 1);
    }
    let mut printed = alloc::vec![alloc::format!("]{field}")];
    for (name, value) in matches {
        if starts_with_ignore_case(name, &shortest) {
            match value {
                Some(value) => printed.push(alloc::format!("    {name} = \"{value}\"")),
                None => printed.push(alloc::format!("    {name}")),
            }
        }
    }
    outcome(field, printed, matches.len())
}

/// `Field_CompletePlayerName`, including tab cycling: when
/// the field already holds a full player name, the next tab
/// advances to the next player.
fn complete_player_name(
    field: &mut String,
    completion_string: &str,
    names: &[String],
) -> CompletionOutcome {
    if names.is_empty() {
        return outcome(field, Vec::new(), 0);
    }
    let matches = plain_matches(names, completion_string);
    let mut shortest = if matches.is_empty() {
        String::new()
    } else {
        shortest_common_prefix(matches.iter().map(|(name, _)| name.as_str()))
    };
    if completion_string.is_empty() {
        shortest = field_string(&names[0]);
    }
    if !completion_string.is_empty()
        && shortest.eq_ignore_ascii_case(completion_string)
        && names.len() > 1
        && let Some(at) = names
            .iter()
            .position(|name| name.eq_ignore_ascii_case(completion_string))
    {
        shortest = field_string(&names[(at + 1) % names.len()]);
    }
    if matches.is_empty() && completion_string.is_empty() {
        // Unreachable given names non-empty, kept for shape.
        return outcome(field, Vec::new(), 0);
    }
    let mut printed = Vec::new();
    if matches.len() > 1 {
        printed.push(alloc::format!("]{field}"));
        for (name, _) in &matches {
            if starts_with_ignore_case(name, &shortest) {
                printed.push(alloc::format!("    {name}"));
            }
        }
    }
    let offset = field.len().saturating_sub(completion_string.len());
    field.truncate(offset);
    field.push_str(&shortest);
    field.truncate(MAX_FIELD_BYTES);
    if names.len() == 1 && field.len() < MAX_FIELD_BYTES {
        field.push(' ');
    }
    outcome(field, printed, matches.len())
}

/// `Com_PlayerNameToFieldString`: bytes at or below space
/// become `\0xXX` escapes so the name survives tokenizing.
fn field_string(name: &str) -> String {
    let mut out = String::new();
    for byte in name.bytes() {
        if byte <= b' ' {
            out.push_str(&alloc::format!("\\0x{byte:02x}"));
        } else {
            out.push(byte as char);
        }
    }
    out
}

fn starts_with_ignore_case(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len()
        && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// `FindMatches` shortest-match accumulation: common prefix,
/// compared without regard to case, spelling from the first
/// match.
fn shortest_common_prefix<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let mut shortest: Option<String> = None;
    for name in names {
        match &mut shortest {
            None => shortest = Some(String::from(name)),
            Some(current) => {
                let mut keep = 0;
                for (a, b) in current.bytes().zip(name.bytes()) {
                    if a.eq_ignore_ascii_case(&b) {
                        keep += 1;
                    } else {
                        break;
                    }
                }
                current.truncate(keep);
            }
        }
    }
    shortest.unwrap_or_default()
}

/// `Com_TruncateLongString` at `TRUNCATE_LENGTH` 64.
fn truncate_value(value: &str) -> String {
    if value.len() < 64 {
        return String::from(value);
    }
    let mut out = String::from(&value[..60]);
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::Handler;

    fn console() -> Console {
        let mut console = Console::new();
        console.init_cvars().unwrap();
        console.init_commands();
        console.add_command(b"map", Handler::Foreign(1));
        console.add_command(b"maps", Handler::Foreign(2));
        console.add_command(b"sayto", Handler::Foreign(3));
        let mut out = crate::output::Output::default();
        console
            .cvars
            .get(b"sv_hostname", b"test", 0, &mut out)
            .unwrap();
        console
            .cvars
            .get(b"sv_maxclients", b"8", 0, &mut out)
            .unwrap();
        console
    }

    #[test]
    fn unique_command_completes_with_space() {
        let console = console();
        let registry = CompletionRegistry::new();
        let result = complete(
            "\\ma",
            &console,
            &registry,
            &CompletionCandidates::default(),
            false,
        );
        // map and maps share "map": ambiguous, prints both.
        assert_eq!(result.field, "\\map");
        assert_eq!(result.match_count, 2);
        assert!(result.printed.iter().any(|line| line.contains("maps")));

        let unique = complete(
            "\\sayt",
            &console,
            &registry,
            &CompletionCandidates::default(),
            false,
        );
        assert_eq!(unique.field, "\\sayto ");
        assert_eq!(unique.match_count, 1);
        assert!(unique.printed.is_empty());
    }

    #[test]
    fn cvar_matches_print_values_and_autochat_inserts_backslash() {
        let console = console();
        let registry = CompletionRegistry::new();
        let result = complete(
            "sv_",
            &console,
            &registry,
            &CompletionCandidates::default(),
            true,
        );
        assert!(result.field.starts_with('\\'));
        assert!(
            result
                .printed
                .iter()
                .any(|line| line.contains("sv_hostname = \"test\""))
        );
    }

    #[test]
    fn argument_completion_dispatches_by_kind() {
        let console = console();
        let mut registry = CompletionRegistry::new();
        registry.register("sayto", CompletionKind::PlayerName);
        let candidates = CompletionCandidates {
            files: alloc::vec![String::from("autoexec.cfg"), String::from("q3config.cfg")],
            keys: alloc::vec![String::from("MOUSE1")],
            players: alloc::vec![String::from("Alice"), String::from("Bob")],
        };
        let cfg = complete("\\exec aut", &console, &registry, &candidates, false);
        assert_eq!(cfg.field, "\\exec autoexec.cfg ");
        let player = complete("\\sayto Al", &console, &registry, &candidates, false);
        assert_eq!(player.field, "\\sayto Alice");
        // Tab again on a full name cycles to the next player.
        let cycled = complete("\\sayto Alice", &console, &registry, &candidates, false);
        assert_eq!(cycled.field, "\\sayto Bob");
        let cvar = complete("\\set sv_h", &console, &registry, &candidates, false);
        assert_eq!(cvar.field, "\\set sv_hostname ");
    }

    #[test]
    fn foreign_completion_is_a_dispatch_value() {
        let mut console = console();
        console.commands.set_completion(b"map", 42);
        let registry = CompletionRegistry::new();
        let result = complete(
            "\\map q3dm",
            &console,
            &registry,
            &CompletionCandidates::default(),
            false,
        );
        let dispatch = result.dispatch.expect("dispatch");
        assert_eq!(dispatch.command, "map");
        assert_eq!(dispatch.arg_num, 2);
        assert_eq!(dispatch.foreign, 42);
    }

    #[test]
    fn compound_command_completes_after_separator() {
        let console = console();
        let registry = CompletionRegistry::new();
        let result = complete(
            "\\echo hi; sayt",
            &console,
            &registry,
            &CompletionCandidates::default(),
            false,
        );
        assert_eq!(result.field, "\\echo hi; sayto ");
    }
}
