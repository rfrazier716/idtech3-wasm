# Flood book

Checks which leaky bucket an address asking a connectionless question (getinfo, getstatus,
getchallenge, rcon) is held to, and so whether it is answered: `SVC_RateLimitAddress`. The
rules are `server::FloodBook` (`rust/server/src/flood.rs`) through `idt3_rs_sv_flood_address`
(`binder/src/flood.rs`); C reads the clock and the address. The C book (bucket array, hash
chains, `SVC_HashForAddress`, `SVC_BucketForAddress`) stays under `IDT3_C_FLOOD`.

`check.py` extracts the region from `sv_main.c`, builds `driver.c` around it with and without
`-DIDT3_C_FLOOD` and runs one long generated request stream through both: addresses sharing
hash chains, IPv4 and IPv6 askers whose other-family bytes collide (an IPv4 bucket answers
an IPv6 asker with the same IPv4 bytes on its chain), loopback and bot askers (a fresh place
per request), a clock that starts at 0 (such buckets never expire), jumps and runs
backwards, a second clock read per request that may be later, and floods of distinct
addresses that fill all 16384 places. Every verdict is compared. `--negative-test` also runs
a library that does nothing and the faults in `faults.c`: all must be caught.

Not covered: an `NA_BAD` asker. The stock book links its bucket into chain 0 while leaving it
free, so the next newcomer re-links it onto itself and a later chain-0 lookup never ends;
the product lets such a request through and keeps nothing. Network packets always carry an
IPv4 or IPv6 address, so the case is not reachable from a peer.
