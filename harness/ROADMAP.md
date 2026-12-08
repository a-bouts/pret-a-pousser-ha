# Roadmap

## Phase 0 — Reconnaissance
- Identify model/app, BLE advertisement, pairing.
- Collect reverse engineering sources.

## Phase 1 — Protocol
- Document GATT services/characteristics.
- Map commands: on/off, brightness, schedule, mode.
- Identify state read/notify and authentication.

## Phase 2 — Design
- Compare ESPHome BLE bridge, HA host BLE, custom integration.
- Choose architecture and HA entities.
- Write `DESIGN.md` + test plan.

## Phase 3 — Prototype
- Read-only first.
- Then on/off, then scheduling/brightness.

## Phase 4 — Integration
- Package as ESPHome YAML or HA custom integration.
- Add Nix `flake.nix`, docs, checks.

## Phase 5 — Validation
- Hardware test, HA automation, rollback.
