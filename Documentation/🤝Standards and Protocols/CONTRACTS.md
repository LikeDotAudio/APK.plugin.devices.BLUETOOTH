# PLUGIN.BLUETOOTH contracts

Paths are under `SRC/`.

## Host interfaces

| Interface | Use | Kept at |
|---|---|---|
| `/sys/class/bluetooth/hci*` (`address`), `HCIGETDEVINFO` `0x800448D3`, 92-byte `hci_dev_info` | controllers and counters; flags at byte 16 (`HCI_UP` = bit 0), bus at 20, address at 10, MTUs at 44-51, ten counters from 52 | `src/hci.rs:16-23`, `:106-191` |
| HCI monitor socket (`CAP_NET_RAW`), `AF_BLUETOOTH` raw, channel 2, device `0xffff` | 6-byte header `{opcode, index, len}`; opcodes 0-7, 18, 19; LE advertising report event `0x3e`, subevents `0x02` (one report only) and `0x0d` | `src/hci.rs:24-27`, `:195-207`, `:260-305`, `:358-394` |
| D-Bus `org.bluez` (`Adapter1`, `Device1`) on the system bus, 30 s method timeout | `GetManagedObjects`; `SetDiscoveryFilter {Transport: auto, DuplicateData: true}`, `StartDiscovery`, `StopDiscovery`, `RemoveDevice`, `Pair`, `CancelPairing`, `Connect`, `Disconnect`; property `Set` of `Powered`, `Discoverable`, `Trusted`, `Blocked` | `src/bluez.rs:23-29`, `:235-308` |
| Telemetry `127.0.0.1:8195` | `/status`, `/telemetry`; a packet is one monitor frame or one BlueZ snapshot; `APK_TELEMETRY_PORT` moves it, `0` turns it off | `agent.toml:15-24`, `src/agent.rs:32`, `:218` |
| SIG registry (outbound HTTPS) | up to four GETs, `User-Agent: apkaudio-bluetooth-refresh`, 30 s timeout | `src/refresh.rs:22-32`, `:100-108` |
| MQTT client | id `apkaudio-bluetooth-<pid>`, keep-alive 30 s, queue 1024, credentials from the shared broker rule | `src/agent.rs:91-100` |

## Bus topics (root `APK.audio/System/Protocols/bluetooth`)

| Topic | Retained | Content |
|---|---|---|
| `Scan/State` | yes | `scanning` or `idle` (also the last will) |
| `Scan/Log` | no | one line for each connect |
| `Device/<key>/<field>` | no, each sweep | one controller (`src/lib.rs`) |
| `Peer/<key>/<field>` | no, each sweep | one peer heard within `peer_expire_s` |
| `outgoing/command` (subscribed, QoS 1) | a retained message is ignored | `{id, action, adapter, address, on}` (`src/command.rs:39-40`, `:52-81`, `src/agent.rs:132-164`) |
| `incoming/reply` | no, QoS 1 | `{id, action, adapter, address, ok, detail}` (`src/command.rs:84-93`) |
| `APK.audio/System/Gui/Panels/bluetooth-<key>` | yes | controller panel |

`<key>` is the D2 identity of the BD address (`bluetooth_AA_BB_CC_DD_EE_FF`); a controller with no address uses `hciN` (`src/lib.rs:173-184`). Leaves go out at QoS 0, not retained (`src/agent.rs:354-356`). Controller actions: `power`, `discoverable`, `discovery`. Peer actions: `pair`, `cancel_pair`, `connect`, `disconnect`, `trust`, `untrust`, `block`, `unblock`, `remove`.

### Command rules (`src/command.rs`)

- `action` is required, and case does not matter. `address` is made upper case. `id` can be any JSON value; it returns as text.
- A controller action needs `on`: a boolean, or `on`/`off`, `true`/`false`, `1`/`0` as text (`:54-61`).
- A peer action needs `address`. BlueZ must know the peer. `adapter` picks among controllers.
- `adapter` is `hciN`, a BD address or a topic key. Without it, the first BlueZ controller is used (`:96-109`).
- No pairing agent is registered: a pairing that needs a PIN fails (`:17-20`).

## Leaves under `Device/<key>/` (`src/controller.rs:16-106`)

| Leaf | Value |
|---|---|
| `last_online` | `-1` when up; empty when `up` is unknown; not sent when down |
| `model`, `device_class` | `HCI Controller` |
| `name`, `adapter`, `address`, `status` | name with `(hciN)`; `status` is `up`, `down` or `unknown` |
| `bus`, `errors`, `err_rx`, `err_tx`, `cmd_tx`, `evt_rx`, `acl_tx`, `acl_rx`, `sco_tx`, `sco_rx`, `byte_rx`, `byte_tx`, `acl_mtu`, `sco_mtu` | from `hci_dev_info`; `errors` is `rx/tx` |
| `bluez` | `present` or `absent` |
| `powered`, `discovering`, `discoverable`, `pairable` | `true` or `false`, only when BlueZ says |
| `alias`, `bluez_name`, `address_type`, `class` (`0x%06x`) | only when not empty |
| `uuids`, `paired` | JSON arrays as text; `paired` lists paired or bonded peers |
| `peers` | number heard |
| `raw_commands`, `raw_events`, `raw_acl`, `raw_sco`, `raw_iso`, `raw_adv_reports` | monitor counts since start |

## Leaves under `Peer/<key>/` (`src/peer.rs:132-229`)

`last_online` (`-1`), `online_since`, `last_seen` (Unix seconds), `address`, `adapter`, `source` (`bluez`, `raw`, `bluez+raw`), `address_type`, `name`, `alias`, `icon`, `rssi`, `tx_power`, `appearance` (`0x%04x`), `class`, `uuids`, `company_id`, `company`, `manufacturer` (JSON map `0xNNNN` to hex), `service_data` (JSON map), `paired`, `bonded`, `trusted`, `connected`, `blocked`, `services_resolved`, `legacy_pairing`, `apple_continuity`, `ibeacon`, `fast_pair`, `services` (`0x180d Heart Rate · …`), `oui_vendor` (public address only), `raw_adv`, `raw_rssi`, `raw_event_type`, `raw_count`, `model` (icon, else `Bluetooth Peer`), `device_class` (`Bluetooth Peer`). Only known values go out.

A peer is heard when it is connected, its RSSI is new or changed, or the monitor caught an advertisement. A cached BlueZ object is not enough (`src/peer.rs:241-255`). It leaves after `peer_expire_s`.

## Decoded advertising

| Source | Output | Kept at |
|---|---|---|
| Apple company `0x004c` | message type names (`0x02`-`0x10`, `0x12`), payload not decoded | `src/adverts.rs:18-61` |
| iBeacon (`0x02 0x15`) | `<uuid> major <n> minor <n> power <dBm>` | `src/adverts.rs:65-74` |
| Fast Pair service data `0xfe2c` | 3 bytes: `model 0x……`; else `not discoverable (account key data)` | `src/adverts.rs:78-83` |
| AD types `0x02`, `0x03`, `0x16` | 16-bit UUIDs | `src/uuids.rs:121-138` |

## Records and presence (runner)

The controller record has `extra.bluetoothController` `{key, adapter, name, address, status, powered, discovering, bus, bluez, errors}`; the peer record has `extra.bluetoothPeer` `{key, name, address, addressType, icon, manufacturer, paired, connected, source, adapter, services}`. Classes are `Bluetooth Controller` and `Bluetooth peer`. RSSI, counters and raw data are left out so the record does not change at each sweep (`src/controller.rs:113-134`, `src/peer.rs:75-129`). A peer at an address of this host's own controller is not reported as a peer (`src/agent.rs:309-320`).

## `config.ini` `[bluetooth]`

`raise=compose`, `presence_protocols=bluetooth`, `presence_inactive_after_s=0`, `adapter=*`, `scan_interval_s=5`, `panels_expire_after_s=30`, `discover=on`, `peer_expire_s=60`, `raw_monitor=on`, `company_ids_file`, `uuids_file` (both under `/var/lib/apkaudio/bluetooth/`), `registry_source` (the Bluetooth SIG repository), `registry_refresh_days=30`, `discovery_unstick_s=60` (`config.ini:6-68`).

The agent refuses to start on a missing or bad value. `scan_interval_s` must be 1 or more. `peer_expire_s` and a non-zero `panels_expire_after_s` must be longer than it. Switches take `on/off`, `true/false`, `yes/no`, `1/0` (`src/lib.rs:92-148`).

After `discovery_unstick_s` of `org.bluez.Error.InProgress`, with no peer connected, the adapter is powered off and on once (`src/lib.rs:216-223`, `src/agent.rs:241-280`).

## Environment, files, CLI

- `APK_BT_ADAPTER`, `APK_BT_SCAN_INTERVAL` override two keys; blank values do nothing (`src/lib.rs:114-118`, `Docker/docker-compose.yml:80-81`).
- Registry files `bt_company_ids.tsv` and `bt_uuid16.tsv` on volume `apk-audio-bluetooth-registry`. Compiled-in copies are `company_ids.tsv` and `uuid16.tsv`. Format: `0xNNNN<TAB>name` and `0xNNNN<TAB>name<TAB>service|class|member`; `#` starts a comment (`src/companies.rs:31-42`, `src/uuids.rs:57-69`).
- A file is fetched again when absent or older than `registry_refresh_days`; the age check runs each hour. A parse under 1000 companies or 500 UUIDs is refused. The write is a temporary file, then a rename (`src/refresh.rs:125-187`).
- `apk-bluetooth-list [--self-test]` prints the leaves as JSON without a broker; exit 2 on a bad config (`src/bin/apk-bluetooth-list.rs:12-57`).
- `python3 -I refresh_company_ids.py [OUT.tsv]`, `--from FILE.yaml [OUT.tsv]`, `--uuids [OUT.tsv]` (`refresh_company_ids.py:68-101`).

## Self test (`src/self_test.rs`)

Module `bluetooth`. Depth Own: `landing_spots_build`, `config_section_still_names_this_module`, `the_compiled_in_config_parses`, `hci_dev_info_decodes`, `panel_template_binds`, `commands_parse` (parses one `pair` example). Depth Device: `sysfs_lists_controllers`, `bluez_answers`, `raw_monitor_opens`.

## Code interface

`src/lib.rs`: modules `adverts`, `bluez`, `command`, `companies`, `hci`, `refresh`, `self_test`, `uuids`; `run_bluetooth_agent`, `controller_leaves`, `controller_sighting`, `peer_leaves`, `peer_sighting`, `peer_views`, `peer_gone_id`, `Heard`, `PeerView`, `Settings`, `topic_root`, `device_key`, `unstick_due`, `is_in_progress`, `is_stale_retained`; constants `TOKEN`, `MODEL`, `PEER_MODEL`, `SYSFS`, `CONFIG_INI`.

## GUI and container

`gui/manifest.json`: family `bluetooth`, tree `7_Device_Consoles`, BIM part `protocol/bluetooth`; `device_depth: 1`; template `gui/bluetooth/bluetooth.json`, which reads `name`, `address`, `status`, `device_class`, `bus`, `powered`, `discovering`, `peers`, `errors`, `last_online`. Peers get no panel.

`Plugin-BLUETOOTH`: command `apk-bluetooth`, host network, user `0:0`, `cap_add: NET_RAW`, `apparmor:unconfined`, profiles `baremetal` and `discovery`, bind of `/run/dbus/system_bus_socket`, volume `apk-audio-bluetooth-registry`, labels `audio.apk.raise=compose`, `audio.apk.serves=bluetooth`, `audio.apk.purpose*` (`Docker/docker-compose.yml:28-99`).

**Security.** The command topic has no authentication of its own: any publisher on the broker can power, pair, trust or remove. The container is root on the host's system bus without AppArmor confinement, so it can reach every D-Bus service that admits root, not only BlueZ (`Docker/docker-compose.yml:41-66`).

## External standards

Bluetooth SIG Assigned Numbers, Apple iBeacon, Google Fast Pair (service `0xfe2c`), BlueZ D-Bus API.

## Additions: configuration override and bus housekeeping

| Contract | Direction | Detail | Kept at |
|---|---|---|---|
| `APK_PLUGIN_CONFIG` | env, read | path of a `config.ini` that replaces the compiled-in file | `SRC/src/lib.rs:157` |
| `Device/+/+`, `Peer/+/+` | subscribe | a stale retained leaf is cleared with an empty retained payload | `SRC/src/agent.rs:134-141` |
| `Scan/State` last will | publish, retained, QoS 1 | `idle`; `scanning` on each connect; `idle` at stop | `SRC/src/agent.rs:96`, `:122`, `:185` |
| Agent state report | publish | `AgentReport` (`listening` or `partial`) with the adapter names, restated or on change | `SRC/src/agent.rs:371-395` |
| Presence | publish | sighting of each controller that has a known `up` state and of each heard peer; `gone` when it leaves | `SRC/src/agent.rs:309-349` |
| `Scan/Log` text | publish, QoS 0 | `Bluetooth sweep active, every <n>s` | `SRC/src/agent.rs:123-128` |
| Agent state detail | publish | counts, BlueZ and monitor state, registry size, stuck adapters and power cycles | `SRC/src/agent.rs:358-378` |

## Audit coverage

Read line by line: every `.rs` file under `SRC/src/`, `SRC/refresh_company_ids.py`, `agent.toml`, `config.ini`, `Cargo.toml`, `gui/manifest.json`, `gui/bluetooth/bluetooth.json`, `Docker/docker-compose.yml`, `.github/workflows/ci.yml`.

Not read: `company_ids.tsv` and `uuid16.tsv` rows (data tables), `Cargo.lock`, `.gitignore`, and the shared runner, contracts and MAC lookup sources.
