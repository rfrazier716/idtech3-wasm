# Botlib M2 exact layer

Plan approved by Ryan 2026-12-25. Whole milestone, one PR.

## Scope
`rust/bots` (guardrails deps abi/formats/script): AAS `.aas` parse
(EAAS v5, BSP checksum), area/point/trace queries, routing
travel-time fixed caches, movement prediction, EA, character
interpolation, fuzzy weights, weapon choice, config file parse via
the script crate.

## Decisions
- Trust precompiled `.aas` reachability. Forced derivation is a
  named divergence, not ported.
- Differential exact tests vs compiled C reference; real maps
  aggressor/oa_shouse/oa_ctf2 from harness pack, never committed.
- Coupling inventory is named contract (travel types, phys_*
  libvars, rs_* costs, rocket-jump splash, Q3 item/weapon indices,
  gametype/grapple libvars), preserved faithfully, not genericized.

## Acceptance
Exact differential equality on synthetic fixtures + real maps;
sanity/guardrails/clippy clean; no product wiring (M3), no flip.
