# PLUGIN.BLUETOOTH delivery

← [Publishing](INDEX.md) · [Repo README](../../README.md)

## Built

`apk-bluetooth` and `apk-bluetooth-list` are built into the shared plugin image `apk-plugins:local`
by `DISCOVERY.Engine/Docker/Dockerfile` (the whole engine workspace, `--locked`), so a change here
is `docker compose -f PODS/POD.THICK/DISCOVERY.Engine/Docker/docker-compose.yml --profile build build`
and an `up` of the stack. Standalone, the crate builds from this repository alone (runner and
contracts from `APK.plugin.SDK` at `sdk-v0.9`). The repo is `LikeDotAudio/APK.plugin.devices.BLUETOOTH`
(private), a submodule of APK.audio at `PODS/POD.THICK/PLUGINS/PLUGIN.BLUETOOTH`.

Until 2026-10-31 this was a Python script on `apk-plugins-python:local`; the Rust crate replaced it
and the script and its test were deleted.

## Tested

`cargo test -p apkaudio-bluetooth` (26: the adapter panel through the runner's own `Book`, the
identity key, the settings and their overlay, peer sighting, raw-only peers, stale clearing,
`hci_dev_info` and advertising-report decoding, D-Bus property maps, command parsing) and
`cargo clippy -p apkaudio-bluetooth --no-deps --all-targets -- -D warnings`, clean.

Verified live on APK-Shop, 2026-10-31, in a single-plugin image (`--build-arg PLUGIN=apkaudio-bluetooth`)
run as the compose file runs it (uid 0, `cap_drop ALL` + `NET_RAW`, the bus socket,
`apparmor=unconfined`), against a throwaway broker: device-depth self test — sysfs ✅, BlueZ
`GetManagedObjects` ✅, monitor channel ✅; the bus carried `Scan/State`, `Device/hci0/…`,
`incoming/detail` (`1 controller(s), 0 up; bluez present; raw monitor on; 0 peer(s) heard`) and
`incoming/reply` for a refused `power` and a malformed `pair`; `idle` on stop. Under docker-default
AppArmor the D-Bus `Hello` itself is denied — hence `apparmor:unconfined`.

## Not verified

* **Peers, discovery and the verbs against a live radio.** APK-Shop's controller (MediaTek
  MT7925, USB 0489:e14f) fails its firmware load (`Failed to send wmt patch dwnld (-110)`, since
  2026-10-25), stays DOWN with an all-zero address, and BlueZ exports no adapter for it. Needs a
  full power-off or a USB dongle as hci1; until then `Peer/…`, `StartDiscovery` and pair/connect
  are covered by unit tests only.
* **PIN pairing.** No BlueZ agent is registered; only Just Works completes.

## Shipped

In the pod: `DISCOVERY.Engine/Docker/docker-compose.yml` include:s it, and the `discovery` (or
`baremetal`) profile starts `Plugin-BLUETOOTH` on `apk-plugins:local`, healthchecked by
`apk-plugin-health`. Documents land on the broker; no URL of its own.

## Not automated

* CI: `.github/workflows/ci.yml` → the SDK's `plugin-ci.yml@sdk-v0.9`.
* No registry, no image of its own.

## Delivered 2026-11-11 – 2026-11-12

From this repository's own commits (the commit message is the record):

- Bluetooth: unstick BlueZ's InProgress wedge, refresh the SIG registries itself, name services and decode Apple/Fast Pair/OUI (ROAD-3634, ROAD-3635, ROAD-3636, ROAD-3663) (`d3c010b`)
- pin sdk-v2.4 and the providers re-released on it (ROAD-3731: contracts 2.4.0 published) (`8b06520`)
- ROAD-3731: error/warn prints go through apk_plugin_runner::elog! (6 lines) so they reach System/Log/<token>/<level> (`c764d7a`)
- lib.rs: agent loop, controller and peer leaves split into modules, tests out of line (ROAD-3758) (`42e1df0`)

## Releases
- **Released `2.0.0`, tag `v2.0.0`** (2026-11-01, ROAD-3452, the owner's V2) — on `sdk-v2.0` (contracts 2.0.0); every manifest says 2.0.0; GitHub release `v2.0.0`.
