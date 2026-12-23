//! Download requests: whether a server lets a client fetch a file, and what
//! it tells a client it refuses.
//!
//! A client asks for a file by name. The server serves it only when all of
//! these hold:
//!
//! - the name ends in `.pk3` and, without the extension, is one of the pk3s
//!   the server has told its clients to reference (names compare without
//!   regard to case, and `\` and `:` read as `/`);
//! - it is not one of id's own paks (`base/pak0`..), nor one of the Team
//!   Arena paks;
//! - autodownload is on and not limited to other means (UDP off);
//! - the file can be opened (the caller's last word, see [`Denial::Missing`]).
//!
//! A refusal is answered with block zero of size -1 and a text, and a line
//! on the server console. When several things are wrong, the first of the
//! list above names the refusal.
use alloc::vec::Vec;

/// `sv_allowDownload`: downloads from this server at all.
pub const ENABLE: i32 = 1;
/// `sv_allowDownload`: not over the game's own connection.
pub const NO_UDP: i32 = 4;
/// The most names read from the referenced list.
pub const NAME_LIMIT: usize = 1024;
/// How many paks id shipped for the game and for Team Arena.
pub const ID_PAKS: usize = 9;

/// The id paks of one game directory: `dir/pak0` up to `dir/pak{count - 1}`.
#[derive(Clone, Copy, Debug)]
pub struct Paks<'a> {
    pub dir: &'a [u8],
    pub count: usize,
}

/// What the server decides with.
#[derive(Clone, Copy, Debug)]
pub struct Policy<'a> {
    /// The pk3s clients are told to reference, as text separated by blanks.
    pub referenced: &'a [u8],
    /// `sv_allowDownload`.
    pub allow: i32,
    /// `sv_pure` is on.
    pub pure: bool,
    /// The game's own id paks.
    pub game: Paks<'a>,
    /// The Team Arena paks, when the build knows them.
    pub mission: Option<Paks<'a>>,
}

/// Why a download is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Denial {
    /// Not a pk3 the server told clients to reference.
    Unreferenced,
    /// One of id's paks.
    IdPak,
    /// One of the Team Arena paks.
    MissionPak,
    /// Autodownload is off or not for this connection.
    Disabled,
    /// Allowed in every respect, but the server cannot open the file.
    Missing,
}

/// Judges a request before the file is opened. `Ok` means the caller may try
/// to open it; if that fails the answer is [`Denial::Missing`].
///
/// # Errors
/// The first [`Denial`] that applies, never `Missing`.
pub fn judge(name: &[u8], policy: &Policy) -> Result<(), Denial> {
    let mut denial = Some(Denial::Unreferenced);
    if let Some(stem) = stem(name) {
        let referenced = names(policy.referenced).iter().any(|n| same_file(n, stem));
        if referenced {
            denial = if policy.mission.is_some_and(|m| holds(&m, stem)) {
                Some(Denial::MissionPak)
            } else if holds(&policy.game, stem) {
                Some(Denial::IdPak)
            } else {
                None
            };
        }
    }
    match denial {
        Some(denial) => Err(denial),
        None if policy.allow & ENABLE == 0 || policy.allow & NO_UDP != 0 => Err(Denial::Disabled),
        None => Ok(()),
    }
}

/// What the server says about a refusal: a console line (without the
/// "clientDownload: <seat> : " it starts with) and the text sent to the client.
#[must_use]
pub fn words(denial: Denial, name: &[u8], pure: bool) -> (Vec<u8>, Vec<u8>) {
    let quoted = |before: &[u8], after: &[u8]| {
        let mut s = before.to_vec();
        s.push(b'"');
        s.extend_from_slice(name);
        s.push(b'"');
        s.extend_from_slice(after);
        s
    };
    let (console, message): (&[u8], Vec<u8>) = match denial {
        Denial::Unreferenced => (
            b" is not referenced and cannot be downloaded.\n",
            quoted(b"File ", b" is not referenced and cannot be downloaded."),
        ),
        Denial::IdPak => (
            b" cannot download id pk3 files\n",
            quoted(b"Cannot autodownload id pk3 file ", b""),
        ),
        Denial::MissionPak => (
            b" cannot download id pk3 files\n",
            quoted(
                b"Cannot autodownload Team Arena file ",
                b"\nThe Team Arena mission pack can be found in your local game store.",
            ),
        ),
        Denial::Disabled => (
            b" download disabled\n",
            quoted(
                b"Could not download ",
                if pure {
                    b" because autodownloading is disabled on the server.\n\nYou will need to get this file elsewhere before you can connect to this pure server.\n"
                } else {
                    b" because autodownloading is disabled on the server.\n\nThe server you are connecting to is not a pure server, set autodownload to No in your settings and you might be able to join the game anyway.\n"
                },
            ),
        ),
        Denial::Missing => (
            b" file not found on server\n",
            quoted(b"File ", b" not found on server for autodownloading.\n"),
        ),
    };
    (quoted(b"", console), message)
}

/// The file name without its `.pk3`; `None` for any other extension or none.
fn stem(name: &[u8]) -> Option<&[u8]> {
    let dot = name.iter().rposition(|&c| c == b'.')?;
    name[dot + 1..]
        .eq_ignore_ascii_case(b"pk3")
        .then(|| &name[..dot])
}

/// Blank-separated names of the referenced list, as the console reads a
/// line with quotes left alone: `//` ends the list, `/* */` is skipped, and
/// no more than [`NAME_LIMIT`] are read. Bytes past 0x7f count as blanks.
fn names(list: &[u8]) -> Vec<&[u8]> {
    let blank = |c: u8| c <= b' ' || c >= 0x80;
    let mut found = Vec::new();
    let mut i = 0;
    while found.len() < NAME_LIMIT {
        while i < list.len() && blank(list[i]) {
            i += 1;
        }
        let at = |k: usize| list.get(k).copied().unwrap_or(0);
        if i >= list.len() || (at(i) == b'/' && at(i + 1) == b'/') {
            break;
        }
        if at(i) == b'/' && at(i + 1) == b'*' {
            while i < list.len() && !(at(i) == b'*' && at(i + 1) == b'/') {
                i += 1;
            }
            if i >= list.len() {
                break;
            }
            i += 2;
            continue;
        }
        let start = i;
        while i < list.len()
            && !blank(list[i])
            && !(at(i) == b'/' && matches!(at(i + 1), b'/' | b'*'))
        {
            i += 1;
        }
        found.push(&list[start..i]);
    }
    found
}

/// File names compare without regard to case; `\` and `:` read as `/`.
fn same_file(a: &[u8], b: &[u8]) -> bool {
    let fold = |c: u8| match c {
        b'\\' | b':' => b'/',
        c => c.to_ascii_uppercase(),
    };
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| fold(x) == fold(y))
}

/// Whether `stem` is `dir/pak<n>` for an n below the group's count.
fn holds(paks: &Paks, stem: &[u8]) -> bool {
    (0..ID_PAKS.min(paks.count)).any(|n| {
        let mut want = paks.dir.to_vec();
        want.extend_from_slice(b"/pak");
        want.push(b'0' + u8::try_from(n).unwrap_or(0));
        same_file(stem, &want)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &[u8] = b"baseq3/pak0 baseoa/pak1 baseoa/mapfoo missionpack/pak2 baseoa/ok";

    fn policy(allow: i32) -> Policy<'static> {
        Policy {
            referenced: LIST,
            allow,
            pure: true,
            game: Paks {
                dir: b"baseoa",
                count: ID_PAKS,
            },
            mission: Some(Paks {
                dir: b"missionpack",
                count: 4,
            }),
        }
    }

    #[test]
    fn a_referenced_pk3_is_allowed() {
        assert_eq!(judge(b"baseoa/ok.pk3", &policy(1)), Ok(()));
        assert_eq!(judge(b"BASEOA\\OK.PK3", &policy(1)), Ok(()));
        assert_eq!(judge(b"baseoa:ok.Pk3", &policy(1)), Ok(()));
    }

    #[test]
    fn what_the_list_does_not_name_is_unreferenced_even_when_downloads_are_off() {
        assert_eq!(
            judge(b"baseoa/other.pk3", &policy(0)),
            Err(Denial::Unreferenced)
        );
        assert_eq!(
            judge(b"baseoa/ok.zip", &policy(1)),
            Err(Denial::Unreferenced)
        );
        assert_eq!(judge(b"baseoa/ok", &policy(1)), Err(Denial::Unreferenced));
        assert_eq!(
            judge(b"baseoa/ok.pk3.pk3", &policy(1)),
            Err(Denial::Unreferenced)
        );
    }

    #[test]
    fn id_paks_are_refused_before_the_switch_is_looked_at() {
        assert_eq!(judge(b"baseoa/pak1.pk3", &policy(0)), Err(Denial::IdPak));
        assert_eq!(
            judge(b"missionpack/pak2.pk3", &policy(1)),
            Err(Denial::MissionPak)
        );
        assert_eq!(judge(b"baseq3/pak0.pk3", &policy(1)), Ok(()));
    }

    #[test]
    fn the_switch_has_two_ways_to_say_no() {
        assert_eq!(judge(b"baseoa/ok.pk3", &policy(0)), Err(Denial::Disabled));
        assert_eq!(judge(b"baseoa/ok.pk3", &policy(2)), Err(Denial::Disabled));
        assert_eq!(judge(b"baseoa/ok.pk3", &policy(5)), Err(Denial::Disabled));
        assert_eq!(judge(b"baseoa/ok.pk3", &policy(3)), Ok(()));
    }

    #[test]
    fn the_list_is_read_like_a_console_line() {
        let list = b"a/one /* skip me */ a/two //a/three";
        let read: Vec<&[u8]> = names(list);
        assert_eq!(read, [&b"a/one"[..], b"a/two"]);
        assert_eq!(names(b"x/*c*/y"), [&b"x"[..], b"y"]);
        assert_eq!(names(b"x /* open"), [&b"x"[..]]);
        assert_eq!(names(b"\xe9a b"), [&b"a"[..], b"b"]);
    }

    #[test]
    fn only_the_first_names_count() {
        let mut list = Vec::new();
        for _ in 0..NAME_LIMIT {
            list.extend_from_slice(b"x/y ");
        }
        list.extend_from_slice(b"a/late");
        let mut p = policy(1);
        p.referenced = &list;
        assert_eq!(judge(b"a/late.pk3", &p), Err(Denial::Unreferenced));
        assert_eq!(judge(b"x/y.pk3", &p), Ok(()));
    }

    #[test]
    fn the_words_say_what_went_wrong() {
        let (c, m) = words(Denial::Missing, b"a/b.pk3", true);
        assert_eq!(c, b"\"a/b.pk3\" file not found on server\n");
        assert_eq!(
            m,
            b"File \"a/b.pk3\" not found on server for autodownloading.\n"
        );
        let (_, m) = words(Denial::Disabled, b"n", false);
        assert!(m.ends_with(b"join the game anyway.\n"));
    }
}
