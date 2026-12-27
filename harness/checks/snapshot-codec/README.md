# Snapshot codec check (fix-plan 4.2)

Compares the Rust message codec (`rust/netcode`) with the C it replaced.
`engine/code/qcommon/msg.c` and `huffman.c` are no longer in the product; this
check compiles them from the tree, so expected results always come from the
C code. `driver.c` is linked once with them and once with `msg_rust.c`
(reference) over the check-local shim in `shim/`, which calls the
rust/netcode API directly. This check is already binder-free (the
`idt3_rs_msg_*` crossings left the product at M7.3); E5 changed no code
here, only this claim. Both run under Node on Wasm, and print one hash
per case. The outputs must be equal.

1. **Demos**: every message of every demo in the build's packs is decoded, and
   each snapshot is encoded again as a server would. Compared: all values,
   texts, entity and player states, the read position, `cl_shownet 4` output,
   and the encoded bytes.
2. **Generated** values, texts, commands, entity states, player states and
   connect packets, at the edges of the format: buffers that overflow, values
   of every size, NaN, -0.0, floats around the 13-bit limit, impossible entity
   numbers, texts of maximum length. Each is written, compared byte for byte,
   and read back, also after it was cut off or damaged. Plain garbage is read
   too. Errors must have the same text.

Equal bytes from both encoders, and equal results from both decoders for the
same bytes, is the cross-check in both directions.

The demo gate runs no server, so it never encodes a snapshot, reads a command,
or sees a damaged message.

**Negative test** (`--negative-test`): a codec that does nothing (`stub.c`)
must differ in every section, and one flipped bit must be caught in each
word of a decoded entity state, player state and command, in encoded bytes, in
a value, in a text and in a packet.

```bash
.venv/bin/python harness/checks/snapshot-codec/check.py --negative-test
```

Two things are left out on purpose. C sends bytes of its stack that it never
wrote (the byte after a message or packet that ends on a byte boundary); both
sides are compiled to start with zeros there. And signed values are only tested
at the sizes the engine uses, 8 and 16 bits.

Needs emsdk and cargo, like the build. No game data is stored here.
