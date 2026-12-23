# Packet routing check (provisional)

Where a datagram arriving at the server goes: connectionless or game traffic, which seat game
traffic belongs to (base address and qport, the translated-port fixup, the bad-address-type
complaint), whether a question is Huffman compressed (the raw, case-sensitive `connect` test that
reads past a short packet) and which question it asks (case-insensitive). The product's
`SV_PacketEvent`/`SV_ConnectionlessPacket` ask rust/server (`server::route`, `server::question`);
the reference bodies stay under `IDT3_C_ROUTE` in `engine/code/server/sv_main.c`.

The corpus reaches only the loopback client's happy path, so this check drives both arms with
generated datagrams and compares the handler reached, console text and seat ports.

    .venv/bin/python harness/checks/packet-routing/check.py --negative-test

Retire into a corpus session (several clients behind one address, a NAT port change) by the
`expires` date in `check.json`.
