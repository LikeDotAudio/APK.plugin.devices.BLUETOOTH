# PLUGIN.BLUETOOTH architecture

One Rust crate, `apkaudio-bluetooth` 0.3.0 (token `bluetooth`), a member of the
`DISCOVERY.Engine/SRC` workspace as `members/PLUGIN.BLUETOOTH`, on `apk-plugin-runner`. It
replaced `SRC/apkaudio_bluetooth.py` (the Python runner, controllers only) on 2026-10-31 and keeps
that script's controller contract leaf for leaf.

← [Manual and Artifacts](INDEX.md) · [Repo README](../../README.md)

## Use

```sh
cd PODS/POD.THICK/DISCOVERY.Engine/SRC
MQTT_HOST=127.0.0.1 cargo run -p apkaudio-bluetooth --bin apk-bluetooth
mosquitto_sub -t 'APK.audio/System/Protocols/bluetooth/#' -v
cargo run -q -p apkaudio-bluetooth --bin apk-bluetooth-list   # one sweep, printed, no broker
```

On a desktop the BlueZ half answers as a user in the `bluetooth` group (or at the console); the
monitor channel needs CAP_NET_RAW, so outside the container it reports `raw monitor off`.

## Three sources, any of which may be missing

| Source | Module | Needs | Gives |
|---|---|---|---|
| The kernel | `src/hci.rs` `controllers` | nothing (host netns) | which controllers exist (`/sys/class/bluetooth/hci*`, narrowed by `adapter`); per controller the `HCIGETDEVINFO` answer: address, `HCI_UP`, bus, MTUs and `hci_dev_stats` |
| BlueZ | `src/bluez.rs` `Bluez::snapshot` | the host system bus socket, BlueZ's bus policy (root), no AppArmor in the way | `GetManagedObjects`: every `Adapter1` (power, discovery, alias, class, UUIDs) and `Device1` (RSSI, Tx power, name, appearance, UUIDs, manufacturer and service data, pairing state) |
| The monitor channel | `src/hci.rs` `Monitor`, `RawBook` | CAP_NET_RAW | every HCI frame on every controller, counted; the last LE advertising report (legacy and extended) per address — including peers BlueZ never exports |

The kernel decides which controllers are published; BlueZ and the monitor only add to them. The
agent state is `listening` while BlueZ answers and `partial` while only the kernel does.

## Flow

0. `main!` (runner): last will `incoming/state = unavailable`; `config`, `status`, `host` and
   `incoming/api` retained; `outgoing/#` for the self test; telemetry and the health file;
   `panels = [bluetooth]` registers `gui/`. `run_bluetooth_agent` runs on its own thread.
1. `Settings::load`: `[bluetooth]` from the compiled-in `config.ini` (`APK_PLUGIN_CONFIG` instead,
   if set), `APK_BT_ADAPTER` / `APK_BT_SCAN_INTERVAL` laid over it when not blank. A bad key is
   named and the agent does not start.
2. With `raw_monitor = on`, a thread binds the monitor channel and feeds `RawBook`; a refusal is
   kept as the reason (`raw monitor off: …` in `incoming/detail`).
3. Its own MQTT session, last will `Scan/State = idle` (retained). On every connect:
   `Scan/State = scanning`, one `Scan/Log` line, the last agent state, and subscriptions to
   `Device/+/+` and `Peer/+/+` (any retained non-empty field replayed there — an older build's or a
   killed one's — is cleared, `is_stale_retained`) and `outgoing/command`.
4. Every `scan_interval_s`: list the controllers; (re)connect BlueZ and take a snapshot (a failure
   drops the connection and is retried next sweep); hold discovery open on every wanted, powered
   controller (`SetDiscoveryFilter` Transport=auto, DuplicateData; `StartDiscovery`) — per
   controller as last asked by a `discovery` command, else `discover`; prune the raw book; update
   `Heard`; publish, NOT retained, every controller's leaves (`controller_leaves`, `last_online`
   first) and every heard peer's (`peer_leaves`); restate the agent state when it changes or
   every 30 s; `tick()`.
5. `outgoing/command` (not retained) runs on its own thread — a pairing can take seconds — against
   a fresh snapshot (`command::execute`) and answers on `incoming/reply`. Pairing registers no
   agent: Just Works completes, a PIN-wanting pairing fails with BlueZ's reason.
6. `SIGTERM`: the `at_stop` drain stops the discovery this process started, says
   `Scan/State = idle` and disconnects; the runner exits 143.

## The adapter view

The runner's panel book (`panels = [bluetooth]`, `device_depth: 1`) watches `Device/<key>/…`, binds
`gui/bluetooth/bluetooth.json` (name, BD address, status, class, bus, powered, discovering, peers
heard, HCI errors, last online) and keeps it retained at `Gui/Panels/bluetooth-<key>`; empty
`last_online` empties it, silence for `panels_expire_after_s` too. Peers live under `Peer/`, which
the book does not watch.

## Identity

`device_key`: `sanitize_segment(identity::device_id_for("bluetooth", None, <BD address>))` —
`bluetooth_AA_BB_CC_DD_EE_FF` — for controllers and peers alike; the kernel index only for a
controller whose address the kernel will not give. A random (private) LE address rotates, so such
a peer reappears under a new key — that is what BlueZ sees too.
