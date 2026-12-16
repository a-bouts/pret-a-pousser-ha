# Modulo → Home Assistant

Control a **Prêt à Pousser Modulo** indoor garden from Home Assistant over Bluetooth LE,
through a small MQTT bridge written in Rust.

```
Home Assistant (MQTT)  ──►  modulo-bridge (Linux + BlueZ)  ──BLE, on demand──►  Modulo
```

By default the bridge connects on demand for a command/refresh, then disconnects, so the vendor
app remains usable between actions. An optional idle window (`MODULO_SESSION_IDLE_SECONDS`) keeps
the BLE link open briefly to batch actions (the app cannot connect during that window).

## Status

- Protocol confirmed on hardware (Modulo2): service `c9d9bff1-…`.
  - `…f5` / `…f6` (R/W): left/right ramp intensity, 0–100 (`0x00` off, `0x64` on). Same value = linked; different values = dissociated.
  - `…f2` (R/W): device clock (seconds since midnight, uint32 LE); writable, resynced by the vendor app on connect.
  - `…f7`/`…f9` (R/W): left ramp schedule start/end; `…f8`/`…fa` (R/W): right ramp schedule start/end (seconds since midnight, uint32 LE).
  - `…f3`/`…f4`/`…ffc` (R/W) and `…ffb` (R): roles unknown (`0xC3`, `0xC3`, `0x00000000`, `0x06` observed).
- Vendor app bug (observed): each app connection shifts stored schedule values by +9 minutes.
- The bridge, MQTT discovery (intensity + schedule + refresh + BLE connection state), CLI probe and unit tests are implemented.
- **Still to validate**: clock sync/schedule writes on real hardware, remaining unknown characteristics, manual-mode persistence after a power cut, on-demand reconnect reliability over time, and deployment on the Pi.

## Requirements

- Linux host with BlueZ and a working D-Bus system bus, close enough to the Modulo.
- The Modulo in **manual mode ON** (otherwise writes are ignored).
- An MQTT broker reachable by both the bridge and Home Assistant.
- Nix for building (the flake provides the Rust toolchain and `libdbus`).

## Build and test

```sh
nix develop -c cargo test
nix develop -c cargo clippy --all-targets -- -D warnings
nix build .#            # ./result/bin/{modulo-bridge,modulo-probe}
nix build .#container   # ./result = OCI image tarball for the host architecture
```

Deployment (Kubernetes pod on the Pi, or systemd fallback): see
[`docs/DEPLOY.md`](docs/DEPLOY.md) and [`deploy/k8s/`](deploy/k8s).

## Run the bridge

```sh
MODULO_ADDRESS=AA:BB:CC:DD:EE:FF \
MQTT_HOST=mosquitto.internal \
./result/bin/modulo-bridge
```

All settings are flags or environment variables:

| Variable | Default | Purpose |
|---|---|---|
| `MODULO_ADDRESS` | – | BLE address (preferred) |
| `MODULO_NAME` | – | BLE name substring, if no address |
| `MODULO_SESSION_IDLE_SECONDS` | `0` | keep BLE connection alive for N seconds of inactivity (`0` = disconnect after each action) |
| `MQTT_HOST` | `localhost` | broker host |
| `MQTT_PORT` | `1883` | broker port |
| `MQTT_USERNAME` / `MQTT_PASSWORD` | – | optional credentials |
| `MQTT_CLIENT_ID` | `modulo-bridge` | MQTT client id |
| `RUST_LOG` | `info` | log level (`btleplug` is silenced below `warn` by default) |
| `TZ` | system | local timezone used to sync the device clock on each new BLE connection (e.g. `Europe/Paris`) |

TLS is not supported in v1 (plain MQTT on the internal network).

## Home Assistant

1. Add the **MQTT** integration, pointing at the same broker.
2. Start the bridge: it publishes MQTT discovery (retained) and the availability topic `modulo/bridge/status`.
3. Entities appear automatically:
   - `select.modulo_intensity`: `eteint`, `faible`, `moyen`, `intense` (maps to ramp levels `0/25/50/100`, written to both ramps).
   - `time.modulo_schedule_start` / `time.modulo_schedule_end`: linked daily schedule (written to both ramps).
   - `button.modulo_refresh_state`: reads the actual device state and publishes it.
   - `binary_sensor.modulo_ble_connected`: **ON while a BLE session with the Modulo is open**, OFF once it is closed. Because connections are on demand (and optionally held for `MODULO_SESSION_IDLE_SECONDS`), it is ON during commands/refresh and during that idle window — i.e. also when the vendor app cannot connect. This reflects the bridge's own session state and never probes the device.
4. State is real (read back from the device after writes / on refresh), not assumed. There is no automatic polling (a BLE connection blocks the vendor app).

The device clock (`f2`, seconds since midnight, no timezone) is synced to the host local time on each new BLE connection, so schedules run on the expected local time. Set `TZ=Europe/Paris` (CET/CEST) in the container.

Topics:

| Topic | Direction | Payload |
|---|---|---|
| `modulo/intensity/set` | HA → bridge | `eteint` / `faible` / `moyen` / `intense` |
| `modulo/intensity/state` | bridge → HA | actual intensity (retained) |
| `modulo/schedule/start/set` | HA → bridge | `HH:MM:SS` (local time) |
| `modulo/schedule/start/state` | bridge → HA | actual start (retained) |
| `modulo/schedule/end/set` | HA → bridge | `HH:MM:SS` (local time) |
| `modulo/schedule/end/state` | bridge → HA | actual end (retained) |
| `modulo/refresh/set` | HA → bridge | `PRESS` |
| `modulo/bridge/status` | bridge → HA | `online` / `offline` (retained, LWT) |
| `modulo/ble/connected/state` | bridge → HA | `ON` / `OFF` (retained, BLE session state) |
| `modulo/bridge/error` | bridge → HA | last error message (not retained) |

## Hardware probe

`modulo-probe` is used to document the device before/while validating:

```sh
modulo-probe scan                                   # nearby BLE devices
modulo-probe dump                                   # connect and print the GATT tree
modulo-probe status                                 # read and decode known characteristics
modulo-probe on / off                               # write both LED ramps (0x64 / 0x00)
modulo-probe level 50                               # set both ramps to the same level (0-100)
modulo-probe ramp left 50                           # set one ramp (different values dissociate)
modulo-probe clock                                  # read device clock
modulo-probe clock set 09:30:00                     # write device clock (HH:MM[:SS] or seconds)
modulo-probe schedule                               # read per-ramp schedules
modulo-probe schedule set both 09:00:00 20:00:00    # write schedule (left/right/both)
modulo-probe read <uuid>                            # raw read (hex)
modulo-probe write <uuid> 32                        # raw write to a single characteristic (hex)
```

The target comes from `--address` / `--name` or `MODULO_ADDRESS` / `MODULO_NAME`.

Notes:
- `on`/`off` and `level` write the same value to both ramps (`...bff5` and `...bff6`). `ramp`
  writes one ramp only; setting different values per ramp dissociates (unlinks) them.
- In linked mode, writing a single ramp leaves sides mismatched and the change is ignored;
  write both (use `level`/`on`/`off`, or set both ramps explicitly).
- Clock and schedule values are seconds since midnight (local time). The vendor app resyncs the
  device clock on connection. The vendor app currently shifts stored schedule values by +9 minutes
  on each connection (app bug); the probe writes the real times given.

## Behaviour

- Two write attempts with a short backoff, then an error is published and the previous state
  is kept (no silent state change).
- The BLE link is released after every command; the vendor app can connect between commands.
- If the app is connected when a command arrives, the command fails; the error appears on
  `modulo/bridge/error`.
- Full test plan and design rationale: `DESIGN.md` and `RESEARCH.md`.

## Repository layout

```
src/protocol.rs        UUIDs and on/off values
src/ble.rs             btleplug client, on-demand connection, retries
src/bridge.rs          MQTT loop, discovery, availability, command handling
src/config.rs          MQTT settings
src/bin/modulo-bridge.rs
src/bin/modulo-probe.rs
tests/                 unit tests without hardware
deploy/k8s/            Deployment, ConfigMap, Secret example, kustomization
docs/DEPLOY.md         Kubernetes and systemd deployment notes
harness/               project brief, task and roadmap
```

## Security

No MAC address, credential or secret is stored in this repository. Deployment values belong
in the host environment (systemd `EnvironmentFile`, Kubernetes Secret, …).
