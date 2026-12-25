# APK:plugin:BLUETOOTH

This host's Bluetooth **controllers** (`hci0`, `hci1`, …) and every **peer** they can hear, on
the MQTT bus — kernel state and HCI counters per controller, BlueZ's view (power, discovery,
bonds), a discovery session held open, raw LE advertising reports off the HCI monitor channel,
and the verbs a person asks of them (power, discovery, pair, connect, trust, block, remove).
One adapter panel per controller. Rust, since 2026-10-31 (it was `apkaudio_bluetooth.py` on the
Python runner, which listed controllers only).

**Wiki:** [Documentation/README.md](Documentation/README.md) — principles, architecture, delivery.

| | |
|---|---|
| **Recipe** | `Docker/docker-compose.yml` — no Dockerfile: it runs a binary from the shared plugin image built by `PODS/POD.THICK/DISCOVERY.Engine/Docker/Dockerfile`, extending `plugin-host` in `DISCOVERY.Engine/Docker/plugin-base.yml` |
| **Source** | `SRC/` — crate `apkaudio-bluetooth` 2.0.0, a member of the `DISCOVERY.Engine/SRC` workspace (as `members/PLUGIN.BLUETOOTH`) that also builds from this repository alone; bins `apk-bluetooth` (`apk_plugin_runner::main!(token = "bluetooth", lib = apkaudio_bluetooth, run = […], panels = [bluetooth])`) and `apk-bluetooth-list` (what it would publish, printed; `--self-test` for the device-depth self test). Modules: `src/hci.rs` (sysfs, `HCIGETDEVINFO`, the monitor channel), `src/bluez.rs` (BlueZ over D-Bus, `zbus` blocking), `src/command.rs`, `src/lib.rs`, `src/self_test.rs` |
| **Container** | `Plugin-BLUETOOTH`, command `apk-bluetooth`, **user 0:0**, `apparmor:unconfined` (docker-default denies D-Bus), the host's `/run/dbus/system_bus_socket` bound in — why each, in the compose file |
| **Profile** | `baremetal`, `discovery` |
| **Network** | host (HCI sockets are per network namespace) |
| **Capability** | `NET_RAW`, for the HCI monitor channel only (`cap_drop: ALL` from the base) |
| **Talks to** | the broker; BlueZ (`org.bluez`) on the host system bus; the kernel (sysfs, HCI sockets) |
| **Bus token** | `bluetooth` |
| **CI** | `.github/workflows/ci.yml` → `LikeDotAudio/APK.plugin.SDK` `plugin-ci.yml@sdk-v2.5` (cargo test + clippy alone, api shape, compose config) |

## On the bus

| Topic under `APK.audio/System/Protocols/bluetooth` | Retained | What |
|---|---|---|
| `Scan/State` | yes | `scanning` while running; `idle` after a stop and from the last will on a death (the death itself is the runner's `incoming/state = unavailable`) |
| `Scan/Log` | no | one line on each connect |
| `Device/<key>/…` | no — restated every sweep | one per controller `adapter` selects. Kept from the Python build: `last_online` (`-1` while up, empty when the kernel could not be asked, not said while down), `model`, `name`, `adapter` (`hciN`), `address`, `status` (`up`/`down`/`unknown` from `HCI_UP`), `device_class`. Added: `bus`, `errors` (`rx/tx`), `err_rx` `err_tx` `cmd_tx` `evt_rx` `acl_tx` `acl_rx` `sco_tx` `sco_rx` `byte_rx` `byte_tx` `acl_mtu` `sco_mtu` (`hci_dev_stats`), `bluez` (`present`/`absent`), and from BlueZ `powered` `discovering` `discoverable` `pairable` `alias` `bluez_name` `address_type` `class` `uuids` `paired` (JSON list of bonded addresses); `peers` (heard now); with the monitor `raw_commands` `raw_events` `raw_acl` `raw_sco` `raw_iso` `raw_adv_reports` |
| `Peer/<key>/…` | no — restated every sweep while heard within `peer_expire_s` | the discovery feed, keyed by the D2 identity of the peer's BD address: `last_online` (`-1`), `online_since`, `last_seen`, `address`, `adapter`, `source` (`bluez`/`raw`/`bluez+raw`), and what is known of `address_type` `name` `alias` `icon` `rssi` `tx_power` `appearance` `class` `uuids` `company_id` `manufacturer` (`{"0x004c": "<hex>"}`) `service_data` `paired` `bonded` `trusted` `connected` `blocked` `services_resolved` `legacy_pairing` `raw_adv` (hex) `raw_rssi` `raw_event_type` `raw_count` `model` `device_class`; decoded (src/adverts.rs, src/uuids.rs): `services` (every advertised 16-bit UUID with its SIG name, `0x180d Heart Rate · 0xfd62 Google LLC`, also on the record as `extra.bluetoothPeer.services`), `apple_continuity` (Apple's message types, `Nearby Info (0x10)`), `ibeacon`, `fast_pair` (`model 0x…` while discoverable), `oui_vendor` (LIB.MAC_LOOKUP, public addresses only) |
| `outgoing/command` | no (a retained one is ignored) | `{"id","action","adapter","address","on"}` — `power` / `discoverable` / `discovery` (with `on`), `pair` / `cancel_pair` / `connect` / `disconnect` / `trust` / `untrust` / `block` / `unblock` / `remove` (with `address`) |
| `incoming/reply` | no | `{"id","action","adapter","address","ok","detail"}` — BlueZ's error name and message when it refused |
| `config`, `status`, `host` | yes | the runner's |
| `incoming/state`, `incoming/detail`, `incoming/interface`, `Agent/*` | yes | `listening` (BlueZ reachable) or `partial` (kernel view only); `detail` says the controller count, BlueZ, the raw monitor and the peers heard |
| `incoming/selftest`, `selftest_result`, `selftest_report` | yes | the self test |
| `incoming/telemetry` | no | the runner's 15 s tick |
| `incoming/api` | yes | the plugin's self-description, as every plugin |
| `APK.audio/System/Gui/Panels/bluetooth-<key>` | yes | the adapter panel (`SRC/gui/bluetooth/bluetooth.json`), kept by the runner's panel book while the kernel answers for the controller, emptied when it goes (`panels_expire_after_s`) |

**A peer is heard, not listed.** BlueZ keeps device objects long after the device left (every bond,
for ever), so a peer is restated only while its RSSI moves, it is connected, or the monitor caught
one of its advertisements — within `peer_expire_s` (60 s).

## Who made it — company names

A peer's advertisement carries only the 16-bit company id the Bluetooth SIG assigned (`0x004c`). `SRC/company_ids.tsv` is the SIG's Assigned Numbers registry (about 4,000 companies), generated by `SRC/refresh_company_ids.py` and compiled in (`SRC/src/companies.rs`). Each peer gets a `company` leaf (`Apple, Inc.`) beside `company_id`. Its record's `bluetoothPeer.manufacturer` reads `Apple, Inc. (0x004c)` and its make is the company. An id the registry lacks stays bare; no name is guessed. The running plugin keeps the registry fresh itself (`SRC/src/refresh.rs`, ROAD-3635): once an hour it looks at the age of `company_ids_file` and `uuids_file`, and one older than `registry_refresh_days` (30) or absent is fetched from `registry_source` (the SIG's public Assigned Numbers repository), parsed, written whole and laid over the compiled-in table. A parse under 1,000 companies (500 UUIDs) is refused, so a failed download keeps the old table. Both files live on the plugin's own volume, `apk-audio-bluetooth-registry`: the container is root with every capability dropped, so it cannot write the uid-1000 `mac-lookup-cache` volume. `incoming/detail` says how many companies and UUIDs the tables hold and what the last refresh did. To refresh the compiled-in copies, run `python3 -I SRC/refresh_company_ids.py` (companies) and `python3 -I SRC/refresh_company_ids.py --uuids` (`SRC/uuid16.tsv`: GATT services, service classes and member UUIDs).

**When BlueZ wedges** (ROAD-3634): BlueZ can refuse every `StartDiscovery` with `org.bluez.Error.InProgress` while the adapter says `Discovering: no`, and nothing is heard. After `discovery_unstick_s` (60) of that, with no peer connected on that adapter, the plugin power-cycles it once through BlueZ (`Adapter1.Powered` off, then on) and says so in `incoming/detail`. It never does this while a peer is connected, and only once per episode.

## Run, test

```sh
cd PODS/POD.THICK/DISCOVERY.Engine/SRC
cargo test -p apkaudio-bluetooth                       # 26 tests: panels through the runner's Book, identity, peers, commands, decoding
cargo clippy -p apkaudio-bluetooth --no-deps --all-targets -- -D warnings
cargo run -q -p apkaudio-bluetooth --bin apk-bluetooth-list                 # what it would publish, no broker
cargo run -q -p apkaudio-bluetooth --bin apk-bluetooth-list -- --self-test  # sysfs, BlueZ, monitor
mosquitto_pub -t APK.audio/System/Protocols/bluetooth/outgoing/command -m '{"id":"1","action":"discovery","adapter":"hci0","on":true}'
```

More: [Documentation/](Documentation/README.md).

---

*© 2026 — Written & Maintained by Anthony P. Kuzub. MIT Licence.*

<!-- wiki:smoke -->
**Smoke test** — ✅ PASS 2/2 since 2026-10-31 12:49 EDT — [results](Documentation/%F0%9F%A7%A9Manual%20and%20Artifacts/SMOKE.md)
<!-- /wiki:smoke -->

## Documentation

- [Manual](Documentation/%F0%9F%A7%A9Manual%20and%20Artifacts/MANUAL.md) (Simplified Technical English, with screenshot)
- [Contracts](Documentation/%F0%9F%A4%9DStandards%20and%20Protocols/CONTRACTS.md)
- [Character](Documentation/%F0%9F%8F%9BPhilosophy/CHARACTER.md)
- [Development ideas](Documentation/%F0%9F%92%A1Notes%20and%20Ideas/DEVELOPMENT-IDEAS.md)
