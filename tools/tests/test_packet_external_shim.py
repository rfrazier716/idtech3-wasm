"""Product-level evidence for packet-external pak facts.

The remote-clients drive models intake facts crates-natively. This
test observes the sources that supply packet-external pak facts:
the retained C shim (SV_PacketEvent, reference build) and the raw
product composition plus the runtime queued-packet entry. All must
supply BASEGAME/NUM_ID_PAKS and BASETA/NUM_TA_PAKS (NULL/0 only
under STANDALONE in C), matching sv_client.c
SV_WriteDownloadToClient, without substituting the current game
directory.

    python3 -m unittest tools.tests.test_packet_external_shim -v
"""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def packet_event_body(text: str) -> str:
    start = text.index("void SV_PacketEvent")
    end = text.index("\n}\n", start)
    return text[start:end]


def shim_facts_ok(text: str) -> bool:
    body = packet_event_body(text)
    required = [
        r"external\.game_dir\s*=\s*BASEGAME\s*;",
        r"external\.game_paks\s*=\s*NUM_ID_PAKS\s*;",
        r"#ifndef STANDALONE\s+external\.mission_dir\s*=\s*BASETA\s*;\s+"
        r"external\.mission_paks\s*=\s*NUM_TA_PAKS\s*;",
        r"#else\s+external\.mission_dir\s*=\s*NULL\s*;\s+"
        r"external\.mission_paks\s*=\s*0\s*;",
    ]
    if any(not re.search(pattern, body) for pattern in required):
        return False
    # The pre-M6.1 defect shape must not return.
    forbidden = [
        r"external\.game_dir\s*=\s*FS_GetCurrentGameDir",
        r"external\.game_paks\s*=\s*0\s*;",
    ]
    return all(not re.search(pattern, body) for pattern in forbidden)


def raw_facts_ok(text: str) -> bool:
    """Raw composition and runtime queued entry supply pak
    identity as itself (baseq3/missionpack with the id/TA pak
    counts), never the content pack directory."""
    required = [
        'game_dir: b"baseq3",',
        "game_paks: 9,",
        'mission_paks: Some((b"missionpack", 4)),',
    ]
    if any(item not in text for item in required):
        return False
    return '\n            game_dir: b"baseoa"' not in text


class PacketExternalShimTest(unittest.TestCase):
    def test_shim_supplies_base_and_mission_identity(self):
        text = (ROOT / "engine/code/server/sv_rust.c").read_text()
        self.assertTrue(shim_facts_ok(text))

    def test_raw_composition_supplies_pak_identity(self):
        for rel in ("rust/host-web/src/composition.rs",
                    "rust/runtime/src/server_host/mod.rs"):
            text = (ROOT / rel).read_text()
            self.assertTrue(raw_facts_ok(text), rel)

    def test_raw_game_dir_mutations_are_caught(self):
        text = (ROOT / "rust/host-web/src/composition.rs").read_text()
        for mutated in (
            text.replace('game_dir: b"baseq3",', 'game_dir: b"baseoa",'),
            text.replace("game_paks: 9,", "game_paks: 0,"),
            text.replace('mission_paks: Some((b"missionpack", 4)),',
                         "mission_paks: None,"),
        ):
            self.assertFalse(raw_facts_ok(mutated))

    def test_negative_mutations_are_caught(self):
        text = (ROOT / "engine/code/server/sv_rust.c").read_text()
        for mutated in (
            text.replace("external.game_paks = NUM_ID_PAKS;",
                         "external.game_paks = 0;"),
            text.replace("external.game_dir = BASEGAME;",
                         "external.game_dir = FS_GetCurrentGameDir();"),
            text.replace("external.mission_dir = BASETA;",
                         "external.mission_dir = NULL;"),
            text.replace("external.mission_paks = NUM_TA_PAKS;",
                         "external.mission_paks = 0;"),
        ):
            self.assertFalse(shim_facts_ok(mutated))


if __name__ == "__main__":
    unittest.main()
