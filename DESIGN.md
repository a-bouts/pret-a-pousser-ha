# Design — Modulo → Home Assistant

## Confirmed context
- HA runs on Kubernetes, on a Raspberry Pi that has Bluetooth.
- A Mosquitto MQTT broker is available in the target infra.
- No ESP32 (no extra hardware).
- Needed: **on/off + schedule**; no brightness or state feedback requirement.
- The vendor app must remain usable occasionally.
- **Build environment: Nix only.** No BLE, no cluster access, no HA access from the agent.
  Hardware validation and deployment happen later, by the owner.

## Architecture

**On-demand BLE → MQTT bridge, running where BlueZ lives (the Pi host).**

```
HA (k8s) --MQTT--> bridge (Pi host, BlueZ) --BLE, on demand--> Modulo
```

- The bridge connects to the Modulo only when a command arrives, writes, disconnects.
- HA gets an MQTT `switch` through MQTT discovery and runs the schedule.
- Because the bridge does not hold the connection, the vendor app can connect between commands.
  (The HACF ESPHome setup keeps the connection permanently open, which blocks the app — this is the main reason not to copy it.)

### Why this and not something else
| Option | Verdict |
|---|---|
| A. On-demand BLE → MQTT bridge on the Pi host | **Chosen** |
| B. ESPHome BLE bridge (ESP32) | Rejected: extra hardware; also blocks the app (persistent connection) |
| C. HA custom integration + HA-pod Bluetooth | Rejected for v1: HA pod BLE access unproven, more coupling, needs a custom integration |
| D. k8s pod with host D-Bus | Fallback for deployment; code is identical, only packaging changes |

## Components (repo layout, to be created)

```
flake.nix                  # Rust toolchain, dbus/pkg-config, buildRustPackage
Cargo.toml / Cargo.lock
src/
  lib.rs                   # modules, no unsafe
  protocol.rs              # UUIDs, ON/OFF values, payload builders
  ble.rs                   # btleplug client, connect-on-demand, timeouts, retries
  bridge.rs                # MQTT loop, discovery, availability, command handling
  config.rs                # MQTT settings, env parsing
  bin/modulo-bridge.rs     # bridge entry point (CLI + env)
  bin/modulo-probe.rs      # scan / GATT dump / read / write CLI for hardware sessions
tests/
  protocol.rs              # payload/UUID assertions (no hardware)
  bridge.rs                # fake BLE transport + fake publisher, discovery/state logic
docs/
  DEPLOY.md                # systemd / container packaging (validated later)
```

- Stack: **Rust** (btleplug 0.13 + rumqttc 0.25 + tokio), chosen over Go because the Go BLE
  ecosystem relies on unmaintained libraries (`muka/go-bluetooth` archived, `go-ble` stale).
- Python rejected: heavier runtime, weaker failure typing, user preference.
- No device I/O in unit tests: the BLE client sits behind a `LightTransport` trait, so the bridge
  is tested with a fake; MQTT publication sits behind a `StatePublisher` trait.

## Protocol

- Service `c9d9bff1-324c-4b79-bbaf-8a473e6540ec`
- Characteristics `c9d9bff5-…` and `c9d9bff6-…` (two LED ramps).
- ON = `0x64` to both, OFF = `0x00` to both, in that order.
- Requirement: Modulo in **manual mode**.
- Connection sequence: connect (timeout 10 s) → write A → write B → disconnect.
- On partial failure: disconnect, report error, no silent state change.
- Retry: 2 attempts with short backoff; then publish `error` and keep previous state.
- Never hold the connection > ~15 s.
- Optional later: brightness (`0x00`-`0x64`) if hardware tests confirm it.

## MQTT contract

- `modulo/switch/set` — `ON` / `OFF` (subscribed)
- `modulo/switch/state` — `ON` / `OFF` (retained, optimistic: published after a successful write)
- `modulo/bridge/status` — `online` / `offline` (retained, MQTT LWT = `offline`)
- `homeassistant/switch/modulo/config` — retained discovery payload
- Discovery payload: name `Modulo`, `state_topic`, `command_topic`, `availability_topic`,
  `payload_on/off`, `unique_id`, `device` block (manufacturer `Prêt à Pousser`, model `Modulo`).
- No MAC address in topics or discovery payloads (device name/ID only).

## Configuration (env vars, no secrets in repo)

| Variable | Default | Purpose |
|---|---|---|
| `MODULO_ADDRESS` | – | BLE address (required unless name is set) |
| `MODULO_NAME` | – | advertised name filter, if address is not used |
| `MQTT_HOST` | `localhost` | broker |
| `MQTT_PORT` | `1883` | broker port |
| `MQTT_USERNAME` / `MQTT_PASSWORD` | – | optional auth |
| `LOG_LEVEL` | `INFO` | logging (`RUST_LOG` actually) |

TLS is not supported in v1: the broker is plain MQTT on the internal cluster network.
Adding TLS later means enabling `rumqttc`'s rustls feature and a CA path.

A real `MODULO_ADDRESS` and credentials live in the deployment environment only,
never committed (`.gitignore` + docs).

## HA entities

- `switch.modulo` — on/off (optimistic).
- Schedule: HA automation (fixed times or sunrise/sunset offset), not on the device.
- No brightness, no true state feedback in v1.
- Optional later: `binary_sensor.modulo_reachable` from bridge status.

## App coexistence

- Bridge connects only for a command (a few seconds).
- The app connects freely between commands.
- If the app is connected when a command arrives, the write fails; the bridge retries once,
  then publishes `error` (visible in HA) and keeps the last state.
- Documented behavior: "close the app, then retry from HA".

## Failure model

| Failure | Behavior |
|---|---|
| Modulo out of range / off | 2 failed attempts → `error`, previous state kept |
| App currently connected | same as above |
| MQTT down | bridge retries connection, BLE idle |
| Bridge restart | LWT marks `offline`; on start publishes `online` + discovery |
| Not in manual mode | write may succeed without effect → probe tool reports; doc warns |
| Power cut | manual mode may reset; doc + startup check command in probe |

## Test plan

1. **Unit / Nix (agent, now):** `nix develop -c pytest`, `ruff check`.
   Protocol payloads, discovery payload, command handling with a fake BLE client,
   error paths (BLE failure, partial write, MQTT reconnect).
2. **Probe (owner, on the Pi):** `modulo-probe scan`, `dump`, `read`, `on`, `off`.
3. **Manual write test:** confirm both ramps react; confirm app blocked during the write only.
4. **Bridge → MQTT:** run locally against the broker, toggle from `mosquitto_pub`.
5. **HA:** discovery creates `switch.modulo`; toggle from UI.
6. **Schedule:** 24 h automation run.
7. **Coexistence:** open app between commands, then command from HA.
8. **Resilience:** bridge restart, Pi reboot, broker restart, Modulo power cycle.

## Deployment (deferred, owner-side)

- **A. systemd on the Pi host** — direct BlueZ access; recommended.
- **B. k8s pod** — mount host `/run/dbus`, ensure BlueZ access; same image/code.
- NixOS module / OCI image produced from the same derivation if the host is NixOS.
- Packaging decision deferred until infra access is available.

## Decisions still needed
- Approve this design (MQTT on-demand bridge, switch only, schedule in HA).
- Nothing else blocks implementation; deployment details can wait.
