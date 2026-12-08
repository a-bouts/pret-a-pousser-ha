# Task

## Goal
Control the Modulo from Home Assistant over MQTT, and prepare the hardware validation phase.
Design approved; v1 implemented and unit-tested. No writes to the live device or production HA
without the owner's explicit approval.

## Context
- Device confirmed: **Modulo** (Prêt à Pousser), BLE, app `fr.pretapousser.lilo`.
- HA runs on Kubernetes on a Raspberry Pi with Bluetooth; a Mosquitto broker is available.
- Agent environment: **Nix only** — no BLE, no cluster access. Hardware and deployment are owner-side.
- Protocol (HACF forum, working ESPHome setup): service `c9d9bff1-324c-4b79-bbaf-8a473e6540ec`,
  characteristics `…f5` and `…f6` (two LED ramps); `0x64` = on, `0x00` = off; **manual mode ON required**.
- The ESPHome setup keeps the BLE link open and locks the app out; this bridge connects on demand.
- Docs: `RESEARCH.md`, `DESIGN.md`, `README.md`, `docs/DEPLOY.md`.

## Plan
1. [x] Confirm hardware context and constraints with the owner.
2. [x] Approve the architecture: Rust BLE → MQTT bridge, on-demand connection, switch + HA schedule.
3. [x] Implement bridge, MQTT discovery, retries, graceful shutdown.
4. [x] Implement `modulo-probe` (scan / dump / read / write / on / off).
5. [x] Unit tests without hardware; clippy clean; `nix build` passes.
6. [x] Deployment artifacts: OCI image (`nix build .#container`) + Kubernetes manifests.
7. [ ] Owner: run `modulo-probe dump` and record the GATT tree.
8. [ ] Owner: validate on/off and brightness behaviour; record results.
9. [ ] Owner: deploy to the Pi and run the 24 h schedule test.

## Constraints
- Nix-first tooling: tools come from this repo's `flake.nix`.
- No writes to the live device or production HA without explicit approval.
- Do not commit MAC addresses or secrets.
- Keep the vendor app usable: never hold the BLE connection open.

## Definition of done
- [x] Exact model identified: Modulo.
- [x] Architecture decision documented with alternatives.
- [x] Test plan defined.
- [x] Design approved by the user.
- [x] v1 implemented: bridge + probe + tests.
- [ ] GATT layout documented on hardware (needs BLE access).
- [ ] Hardware validation complete (on/off, app coexistence, power cycle).

## Validation
- command: `nix develop -c cargo test`
  => 9 tests pass
- command: `nix develop -c cargo clippy --all-targets -- -D warnings`
  => pass
- command: `nix build .#default`
  => builds both binaries
- hardware: `modulo-probe scan`, `dump`, `on`, `off` (owner-side, later)

## Out of scope
- Hardware modifications.
- Production HA changes.
- TLS, brightness, and true state feedback in v1.
