//! Storage policy values for the host contract (E4.2).
//!
//! Ryan verdict 2026-12-26: OPFS serves both classes on web.
//! The contract interface is permanent surface, not seam
//! debt; a native host implements the same requests over a
//! directory later and the engine does not change. This
//! module owns what the classes mean per path. The host owns
//! where bytes live.

use alloc::{string::String, vec::Vec};

/// Which storage class a path belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageClass {
    /// Large, immutable, checksum-keyed, refetchable.
    /// Eviction is acceptable.
    PackCache,
    /// Small, mutable, irreplaceable. Explicit flush points
    /// and write-temp-rename atomicity.
    UserState,
}

/// How a write to a path must land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteRule {
    /// Whole-blob replace, atomic per path. Config and saves:
    /// a tab close mid-write leaves old or new, never torn.
    AtomicReplace,
    /// Streamed append with an explicit flush point. Logs and
    /// server cache; recording length is not a buffering
    /// decision.
    AppendFlush,
    /// Streamed into a browser download on completion, never
    /// retained in storage. Demos.
    DownloadOnComplete,
}

/// The policy for one game path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathPolicy {
    pub class: StorageClass,
    pub write: WriteRule,
    /// Whether the completion must mean the bytes survive a
    /// tab close (contract `Flush` durability).
    pub flush_on_complete: bool,
}

fn extension(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|&byte| byte == b'.') {
        Some(at) if !path[at..].contains(&b'/') => &path[at + 1..],
        _ => b"",
    }
}

/// Classify a game path. Packs are cache; demos download;
/// everything else the engine writes is user state. Config
/// and saves replace atomically and flush on completion.
pub fn policy_for(path: &[u8]) -> PathPolicy {
    let ext = extension(path);
    if ext.eq_ignore_ascii_case(b"pk3") {
        return PathPolicy {
            class: StorageClass::PackCache,
            write: WriteRule::AtomicReplace,
            flush_on_complete: false,
        };
    }
    if ext.eq_ignore_ascii_case(b"dm_68") || ext.eq_ignore_ascii_case(b"dm_71") {
        return PathPolicy {
            class: StorageClass::UserState,
            write: WriteRule::DownloadOnComplete,
            flush_on_complete: false,
        };
    }
    let atomic = ext.eq_ignore_ascii_case(b"cfg")
        || path
            .windows(6)
            .any(|window| window.eq_ignore_ascii_case(b"saves/"));
    PathPolicy {
        class: StorageClass::UserState,
        write: if atomic {
            WriteRule::AtomicReplace
        } else {
            WriteRule::AppendFlush
        },
        flush_on_complete: atomic,
    }
}

/// The pack cache key: checksum first, so a changed pack
/// never serves stale bytes and pure checks compare the
/// same checksum for cached and fetched bytes.
pub fn pack_cache_key(name: &str, checksum: Option<&str>) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    match checksum {
        Some(sum) => alloc::format!("packs/{sum}/{base}"),
        None => alloc::format!("packs/{base}"),
    }
}

/// Search order for a lookup: user state (home) first, then
/// the game directory in the base, matching the home-path
/// legs `files.c` owned. Pure servers narrow this through
/// the mount rules, not by reordering here.
pub fn search_order(game_dir: &str) -> Vec<String> {
    alloc::vec![
        alloc::format!("user/{game_dir}"),
        alloc::format!("base/{game_dir}"),
    ]
}

/// Listing order: bytewise, exact case. Menus and map lists
/// depended on MEMFS order; the contract states it instead.
pub fn sort_listing(names: &mut [String]) {
    names.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_are_checksum_keyed_cache() {
        let policy = policy_for(b"baseoa/pak0.pk3");
        assert_eq!(policy.class, StorageClass::PackCache);
        assert_eq!(
            pack_cache_key("baseoa/pak0.pk3", Some("abc123")),
            "packs/abc123/pak0.pk3"
        );
        assert_eq!(pack_cache_key("pak0.pk3", None), "packs/pak0.pk3");
    }

    #[test]
    fn config_and_saves_replace_atomically_and_flush() {
        for path in [&b"baseoa/q3config.cfg"[..], b"baseoa/saves/quick.sav"] {
            let policy = policy_for(path);
            assert_eq!(policy.class, StorageClass::UserState);
            assert_eq!(policy.write, WriteRule::AtomicReplace);
            assert!(policy.flush_on_complete);
        }
    }

    #[test]
    fn demos_download_and_are_not_retained() {
        let policy = policy_for(b"baseoa/demos/match.dm_71");
        assert_eq!(policy.write, WriteRule::DownloadOnComplete);
    }

    #[test]
    fn listing_is_bytewise_exact_case() {
        let mut names = alloc::vec![
            String::from("b.pk3"),
            String::from("A.pk3"),
            String::from("a.pk3"),
        ];
        sort_listing(&mut names);
        assert_eq!(names, ["A.pk3", "a.pk3", "b.pk3"]);
    }

    #[test]
    fn home_searches_before_base() {
        assert_eq!(search_order("baseoa"), ["user/baseoa", "base/baseoa"]);
    }
}
