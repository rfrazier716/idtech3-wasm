//! Entity-lump walking: the stock tokenizer and `G_ParseSpawnVars`.
//!
//! Oracle: `oracle_parse` in this file, a line-for-line transcription
//! of `COM_ParseExt` (the `#else` branch of
//! `engine/code/qcommon/q_shared.c`, signed-char compares), the
//! `G_GET_ENTITY_TOKEN` return rule in `engine/code/server/sv_game.c`,
//! and `G_ParseSpawnVars` / `G_AddSpawnVarToken` in
//! `engine/code/game/g_spawn.c`, collecting owned pairs or the
//! `G_Error` point. Every case compares the crate's records or fault
//! against it.

mod common;

use world_entities::{LumpFault, LumpLimits, parse_entity_lump, parse_entity_lump_with};

// ---------------------------------------------------------------------
// Oracle, transcribed from the C. `data` is the parse point as an index;
// `None` is the C NULL. Reading at or past the end, or at a NUL byte,
// reads 0, as the C string does.
// ---------------------------------------------------------------------

struct Oracle<'a> {
    lump: &'a [u8],
    data: Option<usize>,
    com_token: Vec<u8>,
    token_offset: usize,
}

impl<'a> Oracle<'a> {
    fn byte(&self, at: usize) -> u8 {
        self.lump.get(at).copied().unwrap_or(0)
    }

    /// SkipWhitespace: NULL at the terminating NUL.
    fn skip_whitespace(&mut self) -> Option<usize> {
        let mut data = self.data?;
        loop {
            let c = self.byte(data) as i8;
            if c > b' ' as i8 {
                return Some(data);
            }
            if c == 0 {
                return None;
            }
            data += 1;
        }
    }

    /// COM_ParseExt with allowLineBreaks true. Returns the token; the
    /// parse point is None exactly when the C sets *data_p = NULL.
    fn com_parse_ext(&mut self) -> &[u8] {
        self.com_token.clear();
        let mut data = match self.data {
            None => return &self.com_token,
            Some(d) => d,
        };
        let c;
        loop {
            self.data = Some(data);
            match self.skip_whitespace() {
                None => {
                    self.data = None;
                    self.token_offset = self.eof_offset(data);
                    return &self.com_token;
                }
                Some(d) => data = d,
            }
            let ch = self.byte(data);
            if ch == b'/' && self.byte(data + 1) == b'/' {
                data += 2;
                while self.byte(data) != 0 && self.byte(data) != b'\n' {
                    data += 1;
                }
            } else if ch == b'/' && self.byte(data + 1) == b'*' {
                data += 2;
                while self.byte(data) != 0
                    && !(self.byte(data) == b'*' && self.byte(data + 1) == b'/')
                {
                    data += 1;
                }
                if self.byte(data) != 0 {
                    data += 2;
                }
            } else {
                c = ch;
                break;
            }
        }
        self.token_offset = data;
        if c == b'"' {
            data += 1;
            loop {
                let ch = self.byte(data);
                data += 1;
                if ch == b'"' || ch == 0 {
                    // The C parse point sits past the closing quote or
                    // past the NUL; the lump ends at the NUL, so hold
                    // it at the NUL (or the end) instead.
                    self.data = Some(if ch == 0 { data - 1 } else { data });
                    return &self.com_token;
                }
                if self.com_token.len() < 1023 {
                    self.com_token.push(ch);
                }
            }
        }
        let mut ch = c;
        loop {
            if self.com_token.len() < 1023 {
                self.com_token.push(ch);
            }
            data += 1;
            ch = self.byte(data);
            if (ch as i8) <= 32 {
                break;
            }
        }
        self.data = Some(data);
        &self.com_token
    }

    fn eof_offset(&self, from: usize) -> usize {
        let mut at = from;
        loop {
            match self.lump.get(at) {
                None => return self.lump.len(),
                Some(0) => return at,
                Some(_) => at += 1,
            }
        }
    }

    /// trap_GetEntityToken: false only when the parse point is NULL
    /// and the token is empty.
    fn get_entity_token(&mut self) -> Option<Vec<u8>> {
        let token = self.com_parse_ext().to_vec();
        if self.data.is_none() && token.is_empty() {
            None
        } else {
            Some(token)
        }
    }
}

type OracleEntity = Result<Vec<(Vec<u8>, Vec<u8>)>, LumpFault>;

/// G_ParseSpawnVars, repeated until it returns false or G_Errors.
fn oracle_parse(lump: &[u8], limits: LumpLimits) -> Vec<OracleEntity> {
    let mut oracle = Oracle {
        lump,
        data: Some(0),
        com_token: Vec::new(),
        token_offset: 0,
    };
    let mut out = Vec::new();
    'entities: loop {
        let com_token = match oracle.get_entity_token() {
            None => break,
            Some(t) => t,
        };
        let open_offset = oracle.token_offset;
        if com_token.first() != Some(&b'{') {
            out.push(Err(LumpFault::ExpectedOpenBrace {
                offset: open_offset,
            }));
            break;
        }
        let mut spawn_vars: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        let mut num_spawn_var_chars = 0usize;
        loop {
            let keyname = match oracle.get_entity_token() {
                None => {
                    out.push(Err(LumpFault::UnterminatedEntity {
                        offset: oracle.token_offset,
                    }));
                    break 'entities;
                }
                Some(t) => t,
            };
            if keyname.first() == Some(&b'}') {
                break;
            }
            let value = match oracle.get_entity_token() {
                None => {
                    out.push(Err(LumpFault::UnterminatedEntity {
                        offset: oracle.token_offset,
                    }));
                    break 'entities;
                }
                Some(t) => t,
            };
            let value_offset = oracle.token_offset;
            if value.first() == Some(&b'}') {
                out.push(Err(LumpFault::MissingValue {
                    offset: value_offset,
                }));
                break 'entities;
            }
            if let Some(max) = limits.max_pairs
                && spawn_vars.len() >= max
            {
                out.push(Err(LumpFault::TooManyPairs {
                    offset: open_offset,
                }));
                break 'entities;
            }
            // G_AddSpawnVarToken(keyname), then (value).
            let mut fault = None;
            for token in [&keyname, &value] {
                if let Some(max) = limits.max_chars
                    && num_spawn_var_chars + token.len() + 1 > max
                {
                    fault = Some(LumpFault::TooManyChars {
                        offset: open_offset,
                    });
                    break;
                }
                num_spawn_var_chars += token.len() + 1;
            }
            if let Some(f) = fault {
                out.push(Err(f));
                break 'entities;
            }
            spawn_vars.push((keyname, value));
        }
        out.push(Ok(spawn_vars));
    }
    out
}

/// The crate's walk, owned, in the oracle's shape.
fn crate_parse(lump: &[u8], limits: LumpLimits) -> Vec<OracleEntity> {
    parse_entity_lump_with(lump, limits)
        .map(|item| {
            item.map(|record| {
                record
                    .pairs()
                    .map(|(k, v)| (k.to_vec(), v.as_bytes().to_vec()))
                    .collect()
            })
        })
        .collect()
}

fn check(lump: &[u8]) {
    assert_eq!(
        crate_parse(lump, LumpLimits::NONE),
        oracle_parse(lump, LumpLimits::NONE),
        "lump: {:?}",
        String::from_utf8_lossy(lump)
    );
    assert_eq!(
        crate_parse(lump, LumpLimits::STOCK),
        oracle_parse(lump, LumpLimits::STOCK),
        "stock limits, lump: {:?}",
        String::from_utf8_lossy(lump)
    );
}

#[test]
fn walks_stock_map_lump() {
    check(common::STOCK_LUMP);
    let records: Vec<_> = parse_entity_lump(common::STOCK_LUMP)
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(records.len(), 15);
    let classnames: Vec<&[u8]> = records
        .iter()
        .map(|r| r.get("classname").unwrap().as_bytes())
        .collect();
    assert_eq!(
        classnames,
        [
            b"worldspawn".as_slice(),
            b"func_door",
            b"func_door",
            b"func_plat",
            b"func_button",
            b"func_train",
            b"path_corner",
            b"path_corner",
            b"path_corner",
            b"func_bobbing",
            b"func_pendulum",
            b"func_rotating",
            b"trigger_push",
            b"target_position",
            b"info_player_deathmatch",
        ]
    );
    for (i, record) in records.iter().enumerate() {
        assert_eq!(record.index(), i);
        assert_eq!(common::STOCK_LUMP[record.byte_offset()], b'{');
    }
    let door = records[1];
    assert_eq!(door.len(), 9);
    assert_eq!(door.get("angle").unwrap().as_bytes(), b"90");
    assert_eq!(door.get("ANGLE").unwrap().as_bytes(), b"90");
    assert!(door.get("missing").is_none());
    let pairs: Vec<(&[u8], &[u8])> = door.pairs().map(|(k, v)| (k, v.as_bytes())).collect();
    assert_eq!(pairs[0], (b"classname".as_slice(), b"func_door".as_slice()));
    assert_eq!(pairs[8], (b"origin".as_slice(), b"0 0 0".as_slice()));
}

#[test]
fn empty_and_whitespace_only_lumps_yield_nothing() {
    for lump in [
        b"".as_slice(),
        b"   \n\t\r".as_slice(),
        b"// only a comment".as_slice(),
        b"/* only */ /* comments */".as_slice(),
        b"\x80\xff\x81".as_slice(),
        b"\0{ \"a\" \"b\" }".as_slice(),
    ] {
        check(lump);
        assert_eq!(parse_entity_lump(lump).count(), 0, "{lump:?}");
    }
}

#[test]
fn comments_are_skipped_between_tokens() {
    check(b"// lead\n{ // after brace\n\"a\" /* mid */ \"b\" // tail\n}");
    check(b"{ /* multi\nline\ncomment */ \"a\" \"b\" }");
    check(b"{ \"a\" \"b\" } /* unterminated");
    check(b"{ \"a\" \"// not a comment\" \"c\" \"/* nor this */\" }");
    check(b"{/\"a\" \"b\"}");
    check(b"{ //comment no newline at end");
    let records: Vec<_> = parse_entity_lump(b"{ \"a\" \"// x\" }")
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(records[0].get("a").unwrap().as_bytes(), b"// x");
}

#[test]
fn quoted_tokens_keep_everything_but_the_quote() {
    check(b"{ \"a b\" \"{ } // \x80\xff\" }");
    check(b"{ \"a\" \"unterminated");
    check(b"{ \"a\\\"b\" \"c\" }");
    let records: Vec<_> = parse_entity_lump(b"{ \"a b\" \"{ }\" }")
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(records[0].get("a b").unwrap().as_bytes(), b"{ }");
}

#[test]
fn unquoted_words_end_at_whitespace_only() {
    check(b"{ key{ a\"b }");
    check(b"{ a\x80b c }");
    check(b"{ a/b c//d }");
    let records: Vec<_> = parse_entity_lump(b"{ key{ a\"b }")
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(records[0].get("key{").unwrap().as_bytes(), b"a\"b");
}

#[test]
fn lump_ends_at_first_nul() {
    check(b"{ \"a\" \"b\" }\0{ \"c\" \"d\" }");
    check(b"{ \"a\" \"b\0c\" }");
    check(b"{\0\"a\" \"b\"}");
    assert_eq!(parse_entity_lump(b"{ \"a\" \"b\" }\0{ }").count(), 1);
}

#[test]
fn tokens_cap_at_1023_bytes() {
    let mut lump = Vec::new();
    lump.extend_from_slice(b"{ \"");
    lump.extend_from_slice(&[b'k'; 5000]);
    lump.extend_from_slice(b"\" \"");
    lump.extend_from_slice(&[b'v'; 5000]);
    lump.extend_from_slice(b"\" \"after\" \"yes\" }");
    check(&lump);
    let records: Vec<_> = parse_entity_lump(&lump).collect::<Result<_, _>>().unwrap();
    let pairs: Vec<_> = records[0].pairs().collect();
    assert_eq!(pairs[0].0.len(), 1023);
    assert_eq!(pairs[0].1.as_bytes().len(), 1023);
    assert_eq!(records[0].get("after").unwrap().as_bytes(), b"yes");
    // Unquoted overlong word caps the same way.
    let mut lump = Vec::from(&b"{ "[..]);
    lump.extend_from_slice(&[b'w'; 5000]);
    lump.extend_from_slice(b" x }");
    check(&lump);
}

#[test]
fn first_byte_brace_rules() {
    check(b"{abc \"a\" \"b\" }");
    check(b"\"{\" \"a\" \"b\" \"}\"");
    check(b"{ \"a\" \"b\" }x");
    check(b"{ \"a\" }x }");
    assert_eq!(
        parse_entity_lump(b"{ \"a\" } }").collect::<Vec<_>>(),
        [Err(LumpFault::MissingValue { offset: 6 })]
    );
    assert_eq!(
        parse_entity_lump(b"x { }").collect::<Vec<_>>(),
        [Err(LumpFault::ExpectedOpenBrace { offset: 0 })]
    );
}

#[test]
fn faults_name_the_offset_and_fuse() {
    check(b"{ \"a\" \"b\" } { \"c\"");
    check(b"{ \"a\" \"b\" } { \"c\" \"d\"");
    check(b"{ \"a\" \"b\" } nope");
    let mut walk = parse_entity_lump(b"{ \"a\" \"b\" } { \"c\"");
    assert!(walk.next().unwrap().is_ok());
    assert!(matches!(
        walk.next(),
        Some(Err(LumpFault::UnterminatedEntity { .. }))
    ));
    assert_eq!(walk.next(), None);
    assert_eq!(walk.next(), None);
}

#[test]
fn empty_quoted_token_is_a_token() {
    check(b"{ \"\" \"\" }");
    check(b"\"\" { }");
    let records: Vec<_> = parse_entity_lump(b"{ \"\" \"v\" }")
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(records[0].get("").unwrap().as_bytes(), b"v");
    assert_eq!(
        parse_entity_lump(b"\"\"").collect::<Vec<_>>(),
        [Err(LumpFault::ExpectedOpenBrace { offset: 0 })]
    );
}

#[test]
fn get_is_first_match_get_last_is_last() {
    check(b"{ \"Angle\" \"1\" \"angle\" \"2\" \"ANGLE\" \"3\" }");
    let records: Vec<_> = parse_entity_lump(b"{ \"Angle\" \"1\" \"angle\" \"2\" \"ANGLE\" \"3\" }")
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(records[0].get("angle").unwrap().as_bytes(), b"1");
    assert_eq!(records[0].get_last("angle").unwrap().as_bytes(), b"3");
    assert_eq!(records[0].len(), 3);
}

#[test]
fn stock_limits_are_opt_in() {
    let mut lump = Vec::from(&b"{ "[..]);
    for i in 0..65 {
        lump.extend_from_slice(format!("\"k{i}\" \"v\" ").as_bytes());
    }
    lump.extend_from_slice(b"}");
    check(&lump);
    assert!(parse_entity_lump(&lump).next().unwrap().is_ok());
    assert_eq!(
        parse_entity_lump_with(&lump, LumpLimits::STOCK).collect::<Vec<_>>(),
        [Err(LumpFault::TooManyPairs { offset: 0 })]
    );
    // Exactly 64 pairs pass.
    let mut lump64 = Vec::from(&b"{ "[..]);
    for i in 0..64 {
        lump64.extend_from_slice(format!("\"k{i}\" \"v\" ").as_bytes());
    }
    lump64.extend_from_slice(b"}");
    check(&lump64);
    assert!(
        parse_entity_lump_with(&lump64, LumpLimits::STOCK)
            .next()
            .unwrap()
            .is_ok()
    );
    // Chars: key+1 + value+1 per pair, tokens capped at 1023 first;
    // three full pairs are 3078, so a fourth value of 1015 lands
    // exactly on 4096 and 1016 faults.
    for (value_len, ok) in [(1015usize, true), (1016, false)] {
        let mut lump = Vec::from(&b"{ "[..]);
        for _ in 0..3 {
            lump.extend_from_slice(b"\"k\" \"");
            lump.extend_from_slice(&vec![b'v'; 1023]);
            lump.extend_from_slice(b"\" ");
        }
        lump.extend_from_slice(b"\"k\" \"");
        lump.extend_from_slice(&vec![b'v'; value_len]);
        lump.extend_from_slice(b"\" }");
        check(&lump);
        let first = parse_entity_lump_with(&lump, LumpLimits::STOCK)
            .next()
            .unwrap();
        assert_eq!(first.is_ok(), ok, "value_len {value_len}");
        if !ok {
            assert_eq!(first, Err(LumpFault::TooManyChars { offset: 0 }));
        }
    }
}

#[test]
fn records_borrow_the_lump() {
    let lump = common::STOCK_LUMP;
    let range = lump.as_ptr_range();
    for record in parse_entity_lump(lump) {
        let record = record.unwrap();
        let copy = record; // Copy, no allocation to walk pairs again.
        for (key, value) in copy.pairs() {
            assert!(range.contains(&key.as_ptr()));
            assert!(range.contains(&value.as_bytes().as_ptr()));
        }
    }
}

#[test]
fn fuzz_never_panics_and_matches_oracle() {
    const ALPHABET: &[u8] = b"{} \n\t\"/\\*abckeyvalue0123\x00\x80\xff\x01";
    let mut state = 0x2095a_u64;
    for case in 0..20_000 {
        let len = (common::lcg(&mut state) % 96) as usize;
        let lump: Vec<u8> = (0..len)
            .map(|_| ALPHABET[(common::lcg(&mut state) as usize) % ALPHABET.len()])
            .collect();
        assert_eq!(
            crate_parse(&lump, LumpLimits::NONE),
            oracle_parse(&lump, LumpLimits::NONE),
            "case {case}: {lump:?}"
        );
        assert_eq!(
            crate_parse(&lump, LumpLimits::STOCK),
            oracle_parse(&lump, LumpLimits::STOCK),
            "stock case {case}: {lump:?}"
        );
    }
}

#[test]
fn fuzz_mutated_stock_lump_matches_oracle() {
    let mut state = 0x5eed_u64;
    for case in 0..4_000 {
        let mut lump = common::STOCK_LUMP.to_vec();
        match common::lcg(&mut state) % 3 {
            0 => {
                for _ in 0..1 + common::lcg(&mut state) % 8 {
                    let at = (common::lcg(&mut state) as usize) % lump.len();
                    lump[at] = (common::lcg(&mut state) % 256) as u8;
                }
            }
            1 => {
                let at = (common::lcg(&mut state) as usize) % (lump.len() + 1);
                lump.truncate(at);
            }
            _ => {
                let at = (common::lcg(&mut state) as usize) % lump.len();
                let chunk: Vec<u8> = lump[at..(at + 40).min(lump.len())].to_vec();
                let into = (common::lcg(&mut state) as usize) % lump.len();
                lump.splice(into..into, chunk);
            }
        }
        assert_eq!(
            crate_parse(&lump, LumpLimits::NONE),
            oracle_parse(&lump, LumpLimits::NONE),
            "case {case}"
        );
        assert_eq!(
            crate_parse(&lump, LumpLimits::STOCK),
            oracle_parse(&lump, LumpLimits::STOCK),
            "stock case {case}"
        );
    }
}
