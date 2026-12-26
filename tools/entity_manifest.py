#!/usr/bin/env python3
"""Entity manifest parser and validator.

A game module declares the map entities it implements in a JSON
manifest beside its crate (guest/template/entities.json is the
example). Map editors such as caulk read the manifest to learn which
classnames exist, whether each owns brushes, and which keys the game
code reads, instead of flagging every invented classname as unknown.
Caulk itself is not in this tree, so this module is the contract:
the format, a validator, and tests. Editor wiring consumes
load_manifest() output; nothing here talks to an editor.

Format (schema 1):

{
  "schema": 1,
  "module": "game",
  "entities": [
    {
      "classname": "func_example",
      "kind": "brush",
      "description": "What the entity does, one sentence.",
      "keys": [
        {"name": "speed", "type": "float", "default": "100",
         "description": "Units per second."}
      ]
    },
    {"classname": "info_example_spawn", "kind": "point", "keys": []}
  ]
}

kind is "brush" (owns map brushes, gets an inline model) or "point"
(origin only). Key types: string, int, float, vector, boolean.
Defaults are strings, exactly as they would appear in a .map file.
Classnames and key names are lowercase snake_case, matching engine
convention. Unknown fields are rejected so typos fail loudly.
"""
import json
import pathlib
import re
import sys

KINDS = ("brush", "point")
KEY_TYPES = ("string", "int", "float", "vector", "boolean")
NAME_RE = re.compile(r"^[a-z][a-z0-9_]*$")


class ManifestError(ValueError):
    pass


def _check_name(value, what):
    if not isinstance(value, str) or not NAME_RE.match(value):
        raise ManifestError(f"{what} must be lowercase snake_case: {value!r}")


def _reject_unknown(obj, allowed, what):
    unknown = sorted(set(obj) - set(allowed))
    if unknown:
        raise ManifestError(f"{what}: unknown fields {unknown}")


def validate(manifest):
    """Validate a parsed manifest dict. Returns it unchanged."""
    if not isinstance(manifest, dict):
        raise ManifestError("manifest must be a JSON object")
    _reject_unknown(manifest, ("schema", "module", "entities"), "manifest")
    if manifest.get("schema") != 1:
        raise ManifestError(f"schema must be 1, got {manifest.get('schema')!r}")
    if manifest.get("module") not in ("game", "cgame", "ui"):
        raise ManifestError(
            f"module must be game, cgame, or ui, got {manifest.get('module')!r}")
    entities = manifest.get("entities")
    if not isinstance(entities, list) or not entities:
        raise ManifestError("entities must be a non-empty list")
    seen = set()
    for entity in entities:
        if not isinstance(entity, dict):
            raise ManifestError(f"entity must be an object: {entity!r}")
        _reject_unknown(
            entity, ("classname", "kind", "description", "keys"), "entity")
        _check_name(entity.get("classname"), "classname")
        if entity["classname"] in seen:
            raise ManifestError(f"duplicate classname {entity['classname']!r}")
        seen.add(entity["classname"])
        if entity.get("kind") not in KINDS:
            raise ManifestError(
                f"{entity['classname']}: kind must be one of {KINDS}, "
                f"got {entity.get('kind')!r}")
        if "description" in entity and not isinstance(
                entity["description"], str):
            raise ManifestError(f"{entity['classname']}: description must be text")
        keys = entity.get("keys", [])
        if not isinstance(keys, list):
            raise ManifestError(f"{entity['classname']}: keys must be a list")
        key_names = set()
        for key in keys:
            if not isinstance(key, dict):
                raise ManifestError(f"{entity['classname']}: key must be an object")
            _reject_unknown(
                key, ("name", "type", "default", "description"), "key")
            _check_name(key.get("name"), "key name")
            if key["name"] in key_names:
                raise ManifestError(
                    f"{entity['classname']}: duplicate key {key['name']!r}")
            key_names.add(key["name"])
            if key.get("type") not in KEY_TYPES:
                raise ManifestError(
                    f"{entity['classname']}.{key['name']}: type must be one "
                    f"of {KEY_TYPES}, got {key.get('type')!r}")
            if "default" in key and not isinstance(key["default"], str):
                raise ManifestError(
                    f"{entity['classname']}.{key['name']}: default must be a "
                    "string, as it would appear in a .map file")
    return manifest


def load_manifest(path):
    """Read and validate a manifest file. Raises ManifestError."""
    path = pathlib.Path(path)
    try:
        manifest = json.loads(path.read_text())
    except (OSError, json.JSONDecodeError) as error:
        raise ManifestError(f"{path}: {error}") from error
    return validate(manifest)


def main(argv):
    if len(argv) != 2:
        print(__doc__)
        return 2
    try:
        manifest = load_manifest(argv[1])
    except ManifestError as error:
        print(f"entity manifest invalid: {error}", file=sys.stderr)
        return 1
    names = ", ".join(
        f"{e['classname']} ({e['kind']})" for e in manifest["entities"])
    print(f"entity manifest ok: module={manifest['module']} entities: {names}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
