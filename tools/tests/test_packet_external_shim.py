"""Product-level evidence for packet-external pak facts.

The remote-clients drive models intake facts crates-natively; it does
not execute the C shim. This test observes the shim source that the
product build compiles: SV_PacketEvent must supply BASEGAME/NUM_ID_PAKS
and BASETA/NUM_TA_PAKS (NULL/0 only under STANDALONE), matching
sv_client.c SV_WriteDownloadToClient, and the binder must map those
fields through without substituting the current game directory.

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


def binder_mapping_ok(text: str) -> bool:
    """Binder maps shim pak facts through: counts verbatim, mission
    presence from the pointer, and game-dir identity as itself
    (baseq3/missionpack), never the content pack directory."""
    required = [
        "game_paks: ext.game_paks.max(0) as usize",
        "ext.mission_paks.max(0) as usize",
        "ext.mission_dir.is_null()",
        'b"missionpack" => b"missionpack",',
        '_ => b"baseq3",',
    ]
    if any(item not in text for item in required):
        return False
    return 'b"baseoa"' not in text


class PacketExternalShimTest(unittest.TestCase):
    def test_shim_supplies_base_and_mission_identity(self):
        text = (ROOT / "engine/code/server/sv_rust.c").read_text()
        self.assertTrue(shim_facts_ok(text))

    def test_binder_maps_shim_fields_through(self):
        text = (ROOT / "binder/src/server_host.rs").read_text()
        self.assertTrue(binder_mapping_ok(text))

    def test_binder_game_dir_mutations_are_caught(self):
        text = (ROOT / "binder/src/server_host.rs").read_text()
        for mutated in (
            text.replace('_ => b"baseq3",', '_ => b"baseoa",'),
            text.replace('b"missionpack" => b"missionpack",',
                         'b"missionpack" => b"baseq3",'),
        ):
            self.assertFalse(binder_mapping_ok(mutated))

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
