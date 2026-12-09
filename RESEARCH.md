# Research — Modulo BLE

## Device
- Model: Prêt à Pousser **Modulo** (indoor garden, 4 pots, LED light, BLE).
- App: Prêt à Pousser, Android package `fr.pretapousser.lilo`.
- Connectivity: BLE; Bluetooth enabled by default; pairing from the app.
- Modes (app): automatic, manual (intensity + duration), ON/OFF, photo.
- **Manual mode ON is required** for external writes to work.

## Known protocol (confirmed)
Source: HACF forum, working ESPHome config (post #8, Jan 2026):
https://forum.hacf.fr/t/concours-dodo-les-plantes-bureau-eclairee-au-revoir-telecommande-infrarouge-et-cadre-numerique/55470

- Service: `c9d9bff1-324c-4b79-bbaf-8a473e6540ec`
- Characteristic A: `c9d9bff5-324c-4b79-bbaf-8a473e6540ec`
- Characteristic B: `c9d9bff6-324c-4b79-bbaf-8a473e6540ec`
- On: write `[0x64]` to **both** characteristics.
- Off: write `[0x00]` to **both**.
- `0x64` = 100 decimal → likely brightness 0-100, but only 0/100 are proven.
- The two characteristics drive **two separate LED ramps** (author tested many writes to find both).
- No authentication/bonding step in the working config.
- The author keeps the BLE connection **permanently open** (`auto_connect: true`); while connected,
  the vendor app cannot connect ("impossible d'avoir plusieurs connexions bluetooth").

### Working ESPHome snippet (reference)
```yaml
esp32_ble_tracker:

ble_client:
  - mac_address: XX:XX:XX:XX:XX:XX
    auto_connect: true
    id: potager_ble

switch:
  - platform: template
    name: "Modulo"
    optimistic: true
    turn_on_action:
      - ble_client.ble_write:
          id: potager_ble
          service_uuid: "c9d9bff1-324c-4b79-bbaf-8a473e6540ec"
          characteristic_uuid: "c9d9bff5-324c-4b79-bbaf-8a473e6540ec"
          value: [0x64]
      - ble_client.ble_write:
          id: potager_ble
          service_uuid: "c9d9bff1-324c-4b79-bbaf-8a473e6540ec"
          characteristic_uuid: "c9d9bff6-324c-4b79-bbaf-8a473e6540ec"
          value: [0x64]
    turn_off_action:
      # same writes with [0x00]
```

## Hardware validation (2026-12-08, owner-side, macOS + btleplug)
- Scan (macOS): device advertised as `Modulo2` (RSSI weak at distance). btleplug/CoreBluetooth did not expose the real BLE MAC (`00:00:00:00:00:00` shown); use `MODULO_NAME=Modulo2` on macOS. Real MAC should be read from Linux/BlueZ (`bluetoothctl`) for stable config on the Pi.
- `dump`: service `c9d9bff1-...` present with characteristics `...bff2`..`...bffc`. `...bff5` and `...bff6` are `READ | WRITE` (matches protocol). A noisy btleplug/BlueZ disconnect log line was observed, but the dump completed.
- `on`/`off`: writing `0x64`/`0x00` to both ramps works.
- Readback: both `...bff5` and `...bff6` returned `0x64` when on.
- Brightness scale confirmed as **0-100 (percent)**, not 0-255: values observed via the app were `0x4B` (75) and `0x32` (50); `0x64` (100) = full on, `0x00` = off.
- Two ramps / linked mode: in the default "linked" (associated) mode the device accepts a write only when **both** characteristics receive the **same value**. Writing a single characteristic leaves sides mismatched and the write is ignored (readback unchanged). Writing the same value to both works. When the app dissociates sides, different values can be set per ramp (`...bff5` vs `...bff6`).
- Not yet tested: brightness write via probe in linked mode (both sides same value), link/unlink command, manual-mode persistence across power loss, on-demand reconnect reliability / app access between commands, 24 h schedule, deployment on the Pi.

## Characteristic map (2026-12-09, owner-side reads)

All values below are little-endian where multi-byte. Encoding for time/schedule values is seconds since midnight (uint32 LE).

| UUID (suffix) | R/W | Role (confidence) | Notes |
|---|---|---|---|
| `...bff2` | R/W | Device clock (confirmed) | Seconds since midnight, uint32 LE (e.g. `0x000081C8` = 33224 s = 09:13:44). Advances over time and matches local time. Writable (write 09:28:00 -> readback 09:28:07); can be used to correct drift/DST. The vendor app resyncs `f2` on connection. |
| `...bff3` | R/W | Unknown (constant) | `0xC3` in all captures. |
| `...bff4` | R/W | Unknown (constant) | `0xC3` in all captures. |
| `...bff5` | R/W | Left ramp intensity (confirmed) | 0-100 percent (`0x00` off, `0x32`=50, `0x4B`=75, `0x64`=100). |
| `...bff6` | R/W | Right ramp intensity (confirmed) | Same encoding as `...bff5`. |
| `...bff7` | R/W | Left ramp schedule start (confirmed) | Seconds since midnight, uint32 LE. |
| `...bff8` | R/W | Right ramp schedule start (confirmed) | Seconds since midnight, uint32 LE. |
| `...bff9` | R/W | Left ramp schedule end (confirmed) | Seconds since midnight, uint32 LE. |
| `...bffa` | R/W | Right ramp schedule end (confirmed) | Seconds since midnight, uint32 LE. |
| `...bffb` | R   | Unknown (constant) | `0x06` in all captures. |
| `...bffc` | R/W | Unknown (constant) | `0x00 00 00 00` in all captures (schedule disabled flag? to confirm). |

Observations:
- Schedule is per-ramp: `(f5, f7, f9) = left (intensity, start, end)`, `(f6, f8, fa) = right (intensity, start, end)`. In linked mode the two sides carry the same values; in dissociated mode they diverge.
- Schedule encoding is **seconds since midnight (uint32 LE), no offset**: setting the app to 13:00/13:15 stored `d0 b6 00 00` (46800 s = 13:00:00) and `54 ba 00 00` (47700 s = 13:15:00), matching the app times exactly.
- **Vendor app bug (confirmed by owner)**: each time the app is opened/connected, it shifts the stored schedule values (`f7/f8/f9/fa`) by **+9 minutes**. This explains the earlier +9 min capture (app-reported 07:30/20:00/09:30/23:15 vs stored 07:39:00/20:09:00/09:39:00/23:24:00) and the re-read after reopening the app (13:00/13:15 became 13:09:00/13:24:00 = `ec b8 00 00` / `70 bc 00 00`). Schedules therefore drift forward by +9 min on every app launch.
- Schedule trigger is evaluated against `f2`: after setting `f2` to ~09:28, the right ramp turned on when `f2` reached the stored start `f8` = 09:39:00 (a value that had been shifted by the app bug). The vendor app resyncs `f2` on connection.
- No dedicated on/off flag observed; power appears driven only by intensity on `f5/f6` (0/100). Still to be proven by write tests on other characteristics.
- Link/unlink (associate/dissociate) has no obvious dedicated flag in these fields; it may be implicit (ramp values equal vs different). Needs a controlled diff (same intensity, toggle link only).

Raw captures (hex, as read):

```text
OFF (linked)
f2: 25 7a 00 00  f3: c3  f4: c3  f5: 00  f6: 00
f7: 00 00 00 00  f8: 00 00 00 00  f9: 44 51 01 00  fa: 44 51 01 00  ffb: 06  ffc: 00 00 00 00

Manual ON 0x4B (linked)
f2: ad 7a 00 00  f3: c3  f4: c3  f5: 4b  f6: 4b
f7: 88 77 00 00  f8: 88 77 00 00  f9: 70 43 01 00  fa: 70 43 01 00  ffb: 06  ffc: 00 00 00 00

Dissociated 0x4B / 0x64
f2: e4 7a 00 00  f3: c3  f4: c3  f5: 4b  f6: 64
f7: a4 79 00 00  f8: a4 79 00 00  f9: 8c 45 01 00  fa: 8c 45 01 00  ffb: 06  ffc: 00 00 00 00

Associated 0x32 (linked)
f2: 39 7f 00 00  f3: c3  f4: c3  f5: 32  f6: 32
f7: c0 7b 00 00  f8: c0 7b 00 00  f9: a8 47 01 00  fa: a8 47 01 00  ffb: 06  ffc: 00 00 00 00

Dissociated with schedules (left 07:30->20:00 @100, right 09:30->23:15 @50; app-reported times)
f2: c8 81 00 00  f3: c3  f4: c3  f5: 64  f6: 32
f7: 94 6b 00 00  f8: b4 87 00 00  f9: 5c 1b 01 00  fa: 10 49 01 00  ffb: 06  ffc: 00 00 00 00
```

## Hypotheses / status
- [confirmed] `0x00`-`0x64` sets intensity as a 0-100 percent value (not just on/off); 0/100 proven by writes, 50/75 observed by readback.
- [confirmed] The two characteristics drive two separate LED ramps; in linked mode both must be written with the same value.
- [confirmed] `f2` is the device clock (seconds since midnight, uint32 LE); it tracks local time, is writable, and the vendor app resyncs it on connection. Can be used to correct drift/DST (mind the app overwrite on connect).
- [confirmed] `f7/f8` are per-ramp schedule start and `f9/fa` per-ramp schedule end (seconds since midnight, uint32 LE), evaluated against `f2`, matching app-displayed times (no offset) in controlled tests. `ffc` role unknown (possibly schedule enable/flag).
- [open] Other characteristics in the same service may expose mode/config and the link/unlink setting (`f3`, `f4`, `ffc` candidates).
- [open] State is not pushed by the device (no notify observed in probe); optimistic state in HA remains the right model.
- [open] Manual mode may reset after a power cut.
- [open] The app may switch the device back to automatic mode when used.

## Open questions
- Which characteristic controls link/unlink (associated vs dissociated ramps)? (no obvious dedicated flag; may be implicit)
- Confirm schedule encoding by write: do writes to `f7/f8/f9/fa` take effect and trigger as expected?
- What is `ffc` (schedule enable/other)? What are `f3`/`f4` (`0xC3`) and `ffb` (`0x06`)?
- Can `f2` (clock) be written safely to correct drift / daylight saving time without side effects?
- Prove no other on/off control exists by write-testing remaining writable characteristics (with restore).
- Does the device report current state/notify on any characteristic?
- Does manual mode persist across power loss?
- Does the app switch the device back to automatic mode when used?
- Does connecting/disconnecting repeatedly work reliably (on-demand model)? (module blinks on each new connection; no known way to disable)
- Real BLE MAC address (read from Linux/BlueZ on the Pi; macOS does not expose it).

## Sources
- HACF forum (working Modulo ESPHome config): https://forum.hacf.fr/t/concours-dodo-les-plantes-bureau-eclairee-au-revoir-telecommande-infrarouge-et-cadre-numerique/55470
- Product page: https://pretapousser.com/collection/jardins-interieur/la-gamme-modulo/modulo-pack-aromatiques
- App modes: https://pretapousser.com/application
- Manual PDF: https://qo.qa/2019/04/Qooking_Mode-emploi-Modulo-multilangue_V2.pdf
- Lilo thread (not applicable to Modulo; BLE/ESPHome background): https://community.home-assistant.io/t/bluetooth-communication-specific-protocol-with-esphome/499808
- Lilo reverse engineering (not applicable): https://github.com/jzarca01/assistant-lilo

No other public Modulo BLE project found (GitHub repository search, grep.app).

## Constraints of the build environment
- The agent only has **Nix**; no Bluetooth, no Kubernetes, no access to the target infra.
- Hardware tests and deployment are done later by the owner.
- A Mosquitto broker is available in the target infra.

## Next experiments (hardware, later)
1. `modulo-probe scan` on a Linux host with BlueZ: BLE name, address, RSSI.
2. `modulo-probe dump`: services/characteristics/properties.
3. Read/notify every readable characteristic with the light on/off.
4. Write `0x00`, `0x32`, `0x64` to each characteristic separately and observe.
5. Test on-demand connect/write/disconnect repeated 10x, and app access between commands.
6. Power-cycle the Modulo, check manual mode persistence.
