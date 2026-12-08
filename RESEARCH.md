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

## Hypotheses (to confirm on hardware)
- `0x00`-`0x64` might set intensity, not just on/off.
- Other characteristics in the same service may expose state/mode/schedule.
- State is likely not readable → optimistic state in HA.
- Manual mode may reset after a power cut.
- Writing only one characteristic may leave one ramp in the previous state.

## Open questions
- GATT properties: which characteristics are read/notify/write?
- Does the device report current state?
- Does manual mode persist across power loss?
- Does the app switch the device back to automatic mode when used?
- Does connecting/disconnecting repeatedly work reliably (on-demand model)?
- BLE name advertised by the device (for name-based discovery).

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
