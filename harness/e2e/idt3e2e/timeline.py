"""What a demo says happened, in engine terms.

Field offsets are those of playerState_t and entityState_t
(engine/code/qcommon/q_shared.h), the structs the engine puts on
the wire. The values in stats, persistant, events and weapon
belong to the game."""

from __future__ import annotations

from dataclasses import dataclass

# name: first word, or (first word, count) for an array.
PLAYER_FIELDS = {
    "command_time": 0, "pm_type": 1, "pm_flags": 3,
    "origin": (5, 3), "velocity": (8, 3), "ground_entity": 17,
    "event_sequence": 27, "events": (28, 2), "event_parms": (30, 2),
    "external_event": 32, "external_event_parm": 33,
    "client_num": 35, "weapon": 36, "weapon_state": 37,
    "view_angles": (38, 3), "stats": (46, 16),
    "persistant": (62, 16), "powerups": (78, 16), "ammo": (94, 16),
}
FLOATS = {"origin", "velocity", "view_angles"}
MAX_EVENTS = 2  # MAX_PS_EVENTS


def as_float(word: int) -> float:
    import struct
    return struct.unpack("<f", struct.pack("<i", word))[0]


@dataclass(frozen=True)
class Snapshot:
    time: int
    number: int
    words: tuple
    entities: tuple

    def __getattr__(self, name: str):
        spec = PLAYER_FIELDS.get(name)
        if spec is None:
            raise AttributeError(name)
        read = as_float if name in FLOATS else int
        if isinstance(spec, tuple):
            first, count = spec
            return tuple(read(w) for w in self.words[first:first + count])
        return read(self.words[spec])


@dataclass(frozen=True)
class Event:
    time: int
    code: int
    parm: int


class Timeline:
    def __init__(self, snapshots: list[Snapshot],
                 config_strings: dict[int, str] | None = None):
        self.snapshots = snapshots
        self.config_strings = config_strings or {}

    def __len__(self) -> int:
        return len(self.snapshots)

    def between(self, start: int, end: int) -> "Timeline":
        return Timeline([s for s in self.snapshots if start <= s.time <= end],
                        self.config_strings)

    def values(self, read) -> list:
        """read(snapshot) over time, repeats collapsed."""
        out = []
        for snapshot in self.snapshots:
            value = read(snapshot)
            if not out or out[-1] != value:
                out.append(value)
        return out

    @property
    def duration(self) -> int:
        return self.snapshots[-1].time - self.snapshots[0].time

    def changes(self, read) -> list[tuple[int, object, object]]:
        """(time, before, after) wherever read(snapshot) changes."""
        out = []
        for a, b in zip(self.snapshots, self.snapshots[1:]):
            before, after = read(a), read(b)
            if before != after:
                out.append((b.time, before, after))
        return out

    def player_events(self) -> tuple[list[Event], int]:
        """The player's events in order, and how many were lost:
        the struct holds only the last two predictable ones, so
        a busier gap between snapshots drops the earlier ones.
        Events the server raises itself arrive in the external
        event field."""
        events, lost = [], 0
        for a, b in zip(self.snapshots, self.snapshots[1:]):
            if b.external_event and b.external_event != a.external_event:
                events.append(Event(b.time, b.external_event,
                                    b.external_event_parm))
            new = b.event_sequence - a.event_sequence
            if new <= 0:
                continue
            lost += max(0, new - MAX_EVENTS)
            for seq in range(b.event_sequence - min(new, MAX_EVENTS),
                             b.event_sequence):
                slot = seq % MAX_EVENTS
                events.append(Event(b.time, b.events[slot],
                                    b.event_parms[slot]))
        return events, lost
