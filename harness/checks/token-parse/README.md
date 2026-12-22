# Text tokenizer check

`formats::tokens::next` (`rust/formats/src/tokens.rs`) against `COM_ParseExt`
of `qcommon/q_shared.c`: the one-token-at-a-time reader used for shader and
menu scripts, map entities, cvar and command text.

`check.py` extracts the real C body (kept under `#else`, the reference when
`IDT3_RUST_PARSE` is not defined) with `SkipWhitespace` and builds it natively with
unsigned chars, as on Wasm. `driver.c` tokenizes seeded texts built from words,
quotes, `//` and `/* */` comments, control and high bytes, overlong words and
strings, and strings cut off by the end, with line-break permission chosen
per call and random starting line counts. Token, next offset, `com_lines` and
`com_tokenline` after every call are compared (about 420,000 calls over three
seeds). `--negative-test`: six faults and a tokenizer that does nothing, all
caught.

Quirks kept: bytes from 0x80 are word characters (Wasm chars are unsigned);
words and strings are cut at 1023 bytes and the rest skipped; a string cut
off by the end of the text returns a position one byte past the NUL; without
line-break permission a break before the token returns an empty token with
`com_tokenline` 0, positioned at the next token; `com_lines` counts breaks in
skipped space, `/* */` comments and quoted strings (not `//` comment ends).
The buffer and the counters stay C statics.
