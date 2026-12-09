# Roadmap

## Phase 0 — Reconnaissance
- [x] Identify model/app, BLE advertisement, pairing.
- [x] Collect reverse engineering sources.

## Phase 1 — Protocol
- [x] Document known GATT service/characteristics for on/off (two LED ramps).
- [x] Confirm brightness scale (0-100) and linked-mode same-value constraint.
- [ ] Baseline read of all characteristics (`...bff2`..`...bffc`) in known states.
- [ ] Identify associate/dissociate (link/unlink ramps) characteristic and encoding; validate by write.
- [ ] Identify lighting schedule (plage horaire d'allumage) characteristic(s) and encoding; validate by read diff.
- [ ] Confirm device clock (`f2`) and schedule encoding/offset; validate clock update (drift / DST).
- [ ] Confirm no other parameter controls on/off besides intensity 0/100 on `...bff5`/`...bff6`.
- [ ] Identify state read/notify and authentication (if any).

## Phase 2 — Design
- [x] Compare ESPHome BLE bridge, HA host BLE, custom integration.
- [x] Choose architecture and HA entities.
- [x] Write `DESIGN.md` + test plan.

## Phase 3 — Prototype
- [x] Read-only probe / GATT dump.
- [x] On/off via probe and bridge.
- [ ] Schedule/link control (only after protocol is confirmed).

## Phase 4 — Integration
- [x] Package bridge + OCI image + Kubernetes manifests.
- [x] Add Nix `flake.nix`, docs, checks.
- [ ] Expose schedule/link in HA (follow-up, if useful).

## Phase 5 — Validation
- [~] Hardware test (on/off confirmed; remaining: brightness write, link/schedule, reconnect, power cycle).
- [ ] HA automation / 24 h schedule.
- [ ] Rollback / recovery notes validated.
