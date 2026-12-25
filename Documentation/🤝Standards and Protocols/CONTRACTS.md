# PLUGIN.BLUETOOTH contracts

Paths are under `SRC/`.

## Host interfaces

| Interface | Use | Kept at |
|---|---|---|
| `/sys/class/bluetooth/hci*`, `HCIGETDEVINFO` | controllers and counters | `src/hci.rs` |
| HCI monitor socket (`CAP_NET_RAW`) | frames and LE advertising | `src/hci.rs` |
| D-Bus `org.bluez` (`Adapter1`, `Device1`) on the system bus | state, peers, verbs | `src/bluez.rs:23-26` |
| Telemetry `127.0.0.1:8195` | `/status`, `/telemetry` | `agent.toml` |

## Bus topics (root `APK.audio/System/Protocols/bluetooth`)

| Topic | Retained | Content |
|---|---|---|
| `Scan/State` | yes | `scanning` or `idle` (also the last will) |
| `Scan/Log` | no | one line for each connect |
| `Device/<key>/<field>` | no, each sweep | one controller (`src/lib.rs`) |
| `Peer/<key>/<field>` | no, each sweep | one peer heard within `peer_expire_s` |
| `outgoing/command` (subscribed) | a retained message is ignored | `{id, action, adapter, address, on}` (`src/command.rs:39-40`) |
| `incoming/reply` | no | `{id, action, adapter, address, ok, detail}` |
| `APK.audio/System/Gui/Panels/bluetooth-<key>` | yes | controller panel |

`<key>` is the D2 identity of the BD address (`bluetooth_AA_BB_CC_DD_EE_FF`). The README lists every leaf. Controller actions: `power`, `discoverable`, `discovery`. Peer actions: `pair`, `cancel_pair`, `connect`, `disconnect`, `trust`, `untrust`, `block`, `unblock`, `remove`.

## `config.ini` `[bluetooth]`

`raise=compose`, `presence_protocols`, `presence_inactive_after_s=0`, `adapter=*`, `scan_interval_s=5`, `panels_expire_after_s=30`, `discover=on`, `peer_expire_s=60`, `raw_monitor=on`, `company_ids_file`, `uuids_file`, `registry_source`, `registry_refresh_days=30`, `discovery_unstick_s=60`.

## Environment, files, CLI

- `APK_BT_ADAPTER`, `APK_BT_SCAN_INTERVAL` override two keys.
- Registry files `bt_company_ids.tsv` and `bt_uuid16.tsv` on volume `apk-audio-bluetooth-registry`. Compiled-in copies are `company_ids.tsv` and `uuid16.tsv`.
- `apk-bluetooth-list [--self-test]`; `python3 -I refresh_company_ids.py [path] [--uuids]`.

## GUI and container

`gui/manifest.json`: family `bluetooth`, tree `7_Device_Consoles`, BIM part `protocol/bluetooth`; template `gui/bluetooth/bluetooth.json`. `Plugin-BLUETOOTH`: host network, user `0:0`, `NET_RAW`, `apparmor:unconfined`, system bus socket, profiles `baremetal` and `discovery`.

## External standards

Bluetooth SIG Assigned Numbers, Apple iBeacon, Google Fast Pair (service `0xfe2c`), BlueZ D-Bus API.

## Additions: configuration override and bus housekeeping

| Contract | Direction | Detail | Kept at |
|---|---|---|---|
| `APK_PLUGIN_CONFIG` | env, read | path of a `config.ini` that replaces the compiled-in file | `SRC/src/lib.rs:157` |
| `Device/+/+`, `Peer/+/+` | subscribe | a stale retained leaf is cleared with an empty retained payload | `SRC/src/agent.rs:134-141` |
| `Scan/State` last will | publish, retained, QoS 1 | `idle`; `scanning` on each connect; `idle` at stop | `SRC/src/agent.rs:96`, `:122`, `:185` |
| Agent state report | publish | `AgentReport` (`listening` or `partial`) with the adapter names, restated or on change | `SRC/src/agent.rs:383-390` |
| Presence | publish | sighting of each controller that has a known `up` state; `gone` when it leaves | `SRC/src/agent.rs:341-346` |
