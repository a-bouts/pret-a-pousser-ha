# Deployment notes

The bridge must run where **BlueZ** runs (the Pi host) and must be the only BLE client
when a command is executed. It does not need `/dev/hci*` directly: `btleplug` talks to
BlueZ over the system D-Bus socket.

```
HA (MQTT) ──► Mosquitto ──► modulo-bridge pod (Pi) ──D-Bus──► BlueZ ──BLE──► Modulo
```

Two options are supported by the same binary. **Option A (Kubernetes) is the chosen
default**, matching the existing Home Assistant infrastructure; Option B (systemd) is kept
as a fallback.

## Option A — Kubernetes pod (recommended)

Manifests live in [`deploy/k8s/`](../deploy/k8s):

| File | Purpose |
|---|---|
| `configmap.yaml` | `MQTT_HOST`, `MQTT_PORT`, `RUST_LOG` |
| `deployment.yaml` | single replica, `Recreate`, host D-Bus mount, pinned to the Pi |
| `secret.example.yaml` | `MODULO_ADDRESS` + MQTT credentials (never commit a filled copy) |
| `kustomization.yaml` | applies ConfigMap + Deployment (Secret excluded) |

### 1. Build the image

```sh
nix build .#container --print-out-paths
# => /nix/store/...-modulo-bridge.tar.gz
```

The image is built for the **host architecture**. This aarch64 machine produces an
`arm64` image, ready for the Pi. From an x86 machine, configure an `aarch64-linux`
remote builder or binfmt first, then build with `--system aarch64-linux`.

The image contains both `bin/modulo-bridge` (entrypoint) and `bin/modulo-probe`
(for hardware sessions), plus the `libdbus` closure.

### 2. Load the image on the Pi

Build on the Pi (if it has Nix):

```sh
sudo k3s ctr images import $(nix build .#container --print-out-paths)
# or, without k3s:
sudo ctr -n k8s.io images import $(nix build .#container --print-out-paths)
```

Build elsewhere, then copy the tarball:

```sh
nix build .#container
scp "$(readlink -f result)" pi:/tmp/modulo-bridge.tar.gz
ssh pi 'sudo k3s ctr images import /tmp/modulo-bridge.tar.gz'
```

Docker/Podman hosts: `docker load < result` / `podman load < result`.

Check the tag:

```sh
sudo k3s ctr images ls | grep modulo-bridge   # modulo-bridge:0.1.0
```

### 3. Create the Secret

```sh
kubectl create secret generic modulo-bridge \
  --from-literal=MODULO_ADDRESS=AA:BB:CC:DD:EE:FF \
  --from-literal=MQTT_USERNAME=... \
  --from-literal=MQTT_PASSWORD=...
```

Or copy `secret.example.yaml` to `secret.yaml` (git-ignored), fill it, and
`kubectl apply -f deploy/k8s/secret.yaml`.

### 4. Pin the pod to the Pi

Edit `deploy/k8s/deployment.yaml` and replace `replace-with-pi-hostname` with the node
name that owns the Bluetooth adapter (`kubectl get nodes`). Adjust `MQTT_HOST` in
`configmap.yaml` if the broker service has another name.

### 5. Apply

```sh
kubectl apply -k deploy/k8s
kubectl rollout status deploy/modulo-bridge
kubectl logs -f deploy/modulo-bridge
```

Expected log lines: `MQTT connected`, then nothing until a command arrives. In Home
Assistant, `switch.modulo` appears through MQTT discovery.

### 6. Probe the device from the pod

```sh
kubectl exec -it deploy/modulo-bridge -- /bin/modulo-probe scan
kubectl exec -it deploy/modulo-bridge -- /bin/modulo-probe dump
kubectl exec -it deploy/modulo-bridge -- /bin/modulo-probe on
```

The pod already has `MODULO_ADDRESS` (or `MODULO_NAME`) in its environment. `scan` and
`dump` are safe while the bridge runs; avoid `on`/`off` at the same moment as a command
from HA (only one BLE connection at a time).

### Permissions

The pod runs as root and mounts `/run/dbus`. That is enough on a stock BlueZ setup, where
the D-Bus policy allows root. If BlueZ still refuses (`Permission denied` in the logs),
enable `securityContext.privileged: true` on the container. Mounting `/dev` or using
`hostNetwork` is **not** required.

### Updating

Re-import the image with the same tag, then:

```sh
kubectl rollout restart deploy/modulo-bridge
```

With `imagePullPolicy: IfNotPresent`, the freshly imported tag is used. If you change the
tag, update `deployment.yaml` too.

## Option B — systemd on the Pi host

Direct access to BlueZ, no container plumbing. The binary must come from the Nix store
(its `libdbus` dependency is a store path), so either the Pi runs Nix or the whole closure
is copied.

```sh
nix copy --to ssh://pi .#default
```

`/etc/modulo-bridge.env` (root-only, never committed):

```sh
MODULO_ADDRESS=AA:BB:CC:DD:EE:FF
MQTT_HOST=mosquitto.internal
MQTT_PORT=1883
MQTT_USERNAME=...
MQTT_PASSWORD=...
RUST_LOG=info
```

`/etc/systemd/system/modulo-bridge.service`:

```ini
[Unit]
Description=Prêt à Pousser Modulo BLE to MQTT bridge
After=bluetooth.service network-online.target
Wants=network-online.target

[Service]
ExecStart=/nix/store/...-modulo-bridge-0.1.0/bin/modulo-bridge
EnvironmentFile=/etc/modulo-bridge.env
Restart=on-failure
RestartSec=5s

[Install]
WantedBy=multi-user.target
```

Run as root, or as a user allowed to use the BlueZ D-Bus API. The unit does not need
Bluetooth at boot; the bridge scans on demand.

## TLS

v1 speaks plain MQTT. For TLS, enable `rumqttc`'s `use-rustls` feature, add a CA path to the
settings, and set `MQTT_TLS=true`; not needed for the internal broker.

## Validation checklist (owner-side)

1. `modulo-probe scan` finds the Modulo; `dump` lists service/characteristics. *(done: `Modulo2`, GATT confirmed)*
2. `modulo-probe on` / `off` toggles both LED ramps. *(done)* Brightness scale is 0-100 (`0x64` on, `0x32`=50, `0x4B`=75); write the same value to both `...f5`/`...f6` (different values per ramp dissociates them).
3. Bridge running: `switch.modulo` appears in HA via discovery.
4. Toggle from HA; both ramps react within a few seconds.
5. Open the vendor app between commands: it connects; then a command from HA still works
   after the app is closed.
6. Reboot the Pi and the Modulo; check manual mode and the switch after restart.
7. 24 h schedule run.

Record results (pass/fail + firmware/app version) in `RESEARCH.md`; do not commit the MAC
address.
