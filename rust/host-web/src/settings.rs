//! Settings set by command (`set`, `seta`, `sets`, `setu`).
//!
//! The composition records every set value here, in set order,
//! before guests register their cvars: the userinfo string, the
//! server lifecycle facts (`sv_maxclients`, `sv_pure`,
//! `bot_enable`), `vstr`, and the server console replay all read
//! it. Product state, not instrumentation: the harness reads its
//! own `harness_*` values from here too, but only harness builds
//! act on them.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Default, Debug)]
pub struct Settings {
    values: BTreeMap<String, String>,
    order: Vec<(String, String)>,
}

impl Settings {
    /// Records one set, keeping the latest value and the full
    /// set order.
    pub fn record(&mut self, name: &str, value: &str) {
        self.values.insert(String::from(name), String::from(value));
        self.order.push((String::from(name), String::from(value)));
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    /// The value parsed as `T`, or `None` when unset or
    /// unparsable.
    pub fn parse<T: core::str::FromStr>(&self, name: &str) -> Option<T> {
        self.get(name).and_then(|v| v.trim().parse().ok())
    }

    /// `true` for any set value but `"0"`.
    pub fn flag(&self, name: &str) -> Option<bool> {
        self.get(name).map(|v| v != "0")
    }

    pub fn contains(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    /// Every set, oldest first.
    pub fn order(&self) -> &[(String, String)] {
        &self.order
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_value_wins_and_order_keeps_every_set() {
        let mut s = Settings::default();
        s.record("sv_pure", "1");
        s.record("name", "Ranger");
        s.record("sv_pure", "0");
        assert_eq!(s.get("sv_pure"), Some("0"));
        assert_eq!(s.flag("sv_pure"), Some(false));
        assert_eq!(s.parse::<i32>("sv_pure"), Some(0));
        assert_eq!(s.parse::<i32>("name"), None);
        assert_eq!(s.order().len(), 3);
        assert!(!s.contains("missing"));
    }
}
