# PROJECT.md (project-specific)

## Overview
- Name: pret-a-pousser-ha
- Purpose: control a Prêt à Pousser **Modulo** indoor garden over BLE from Home Assistant.
- Stack / runtime: Rust (btleplug + rumqttc + tokio), on-demand BLE → MQTT bridge; Nix flake for tooling.

## Quick map
- `src/` — Rust crate (`ble.rs`, `bridge.rs`, `protocol.rs`, `config.rs`, two binaries).
- `tests/` — unit tests, no hardware.
- `README.md` — usage; `DESIGN.md` / `RESEARCH.md` — rationale and protocol notes.
- `docs/DEPLOY.md` — systemd / Kubernetes notes.
- Where NOT to touch: the live device and the production Home Assistant until the owner approves.

## Useful commands
- Shell: `nix develop`
- Build: `nix build .#`
- Test: `nix develop -c cargo test`
- Lint: `nix develop -c cargo clippy --all-targets -- -D warnings`
- Format: `nix develop -c cargo fmt`
- Probe (hardware): `nix develop -c cargo run --bin modulo-probe -- scan`

## Conventions
- Research and design before implementation.
- Nix-first: declare tools in this repo's `flake.nix`; no ad-hoc installs.
- No MAC addresses, keys, or secrets in the repo.

## Agent execution context
- Agent working directory: `/home/droid/source/workstation/projects/pret-a-pousser-ha`
- Known limitation: the agent has no direct BLE access; hardware tests require the user.
- User access: owns the garden and the Home Assistant instance.

## Deployment context (confirmed)
- HA runs on Kubernetes, on a Raspberry Pi with Bluetooth.
- A Mosquitto MQTT broker is available in the target infra.
- No ESP32; avoid extra hardware.
- Needed from HA: on/off + schedule. No brightness or state feedback requirement.
- The vendor app must remain usable occasionally.

## Build environment (confirmed)
- The agent has **Nix only**: no Bluetooth, no kubectl, no access to HA or the Pi.
- Deliverable from the agent: repo + flake + tests; hardware validation and deployment are owner-side.

## Notes / pitfalls
- Device confirmed: **Modulo** (BLE, app `fr.pretapousser.lilo`).
- Modes: automatic, manual (intensity + duration), ON/OFF, photo. **Manual mode ON is required** for external control.
- Only one BLE connection at a time; the phone app and the bridge cannot connect simultaneously.
  → Connect on demand and disconnect immediately after the write (don't copy the HACF ESPHome setup, which holds the link open and locks the app out).
- Protocol: service `c9d9bff1-324c-4b79-bbaf-8a473e6540ec`, characteristics `...f5` and `...f6` (two LED ramps);
  write `0x64` to both = on, `0x00` to both = off. `0x64` = 100 → brightness range maybe 0-100, unconfirmed.
- Lilo sources are not applicable; use them only as BLE background.
