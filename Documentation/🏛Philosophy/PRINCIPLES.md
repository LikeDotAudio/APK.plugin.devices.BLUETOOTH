# Principles PLUGIN.BLUETOOTH keeps

Each rule is pointed at the code that keeps it; where the code bends one, it says so. Ecosystem
rules live in the root: [Doctrine](../../../../../../Documentation/%F0%9F%8F%9BPhilosophy/Doctrine/readme.Doctrine.md),
[Dockers](../../../../../../Documentation/%F0%9F%8F%9BPhilosophy/Dockers/readme.Dockers.md).

← [Philosophy](INDEX.md) · [Repo README](../../README.md)

| Principle | Kept by |
|---|---|
| **The kernel decides what exists.** Controllers are the `hci*` sysfs lists; BlueZ and the monitor channel only add to them. An unknown address is left out, never published empty or all-zero. | `hci::controllers`, `controller_leaves` in `src/lib.rs`. |
| **Unreachable is dead; a cache is a hint.** Nothing under `Device/` or `Peer/` is retained. A BlueZ device object alone is not a sighting: a peer is restated only while its RSSI moves, it is connected, or the monitor caught its advertisement, within `peer_expire_s`. Stale retained fields from older builds are cleared on connect. | `Heard`, `peer_views`, `is_stale_retained`; tests `a_cached_bluez_object_is_not_a_sighting`, `only_retained_non_empty_device_and_peer_fields_are_stale`. |
| **Identity is the BD address, never the kernel index.** `Device/<key>` and `Peer/<key>`, `key` = the D2 identity (`bluetooth_AA_BB_CC_DD_EE_FF`); `hciN` is the `adapter` field. | `device_key`; test `the_key_is_the_contract_device_id_of_the_bd_address`. |
| **Each source degrades alone.** No BlueZ → the kernel view, state `partial`, said in `incoming/detail`; no CAP_NET_RAW → `raw monitor off: …`; no controller → nothing to say. None stops the others. | the sweep in `run_bluetooth_agent`, `start_monitor`. |
| **Verbs are asked, answered and never retained.** `outgoing/command` is acted on only when not retained, on its own thread, and every request — parsed or not — gets an `incoming/reply`. | `command::parse`, `command::execute`, the `Publish` arm in `run_bluetooth_agent`. |
| **The controller presents its own panel.** The runner's panel book, from `gui/`; the plugin publishes leaves only. | `panels = [bluetooth]` in `src/bin/apk-bluetooth.rs`; tests `an_up_controller_presents_its_panel_bound_to_its_fields` and friends. |
| **Tunables live in config.ini; the environment may override.** `adapter`, `scan_interval_s`, `panels_expire_after_s`, `discover`, `peer_expire_s`, `raw_monitor`; `APK_BT_ADAPTER`, `APK_BT_SCAN_INTERVAL` over the first two. | `Settings::from_ini_with`; `SRC/config.ini`. |
| **Privilege, each grant named.** uid 0 (BlueZ's bus policy), `cap_add: NET_RAW` only (the monitor channel), the system bus socket, `apparmor:unconfined` (docker-default denies the D-Bus `Hello`). No NET_ADMIN: nothing writes the management channel. | `Docker/docker-compose.yml`, each with its reason. |

## Where the code bends a rule

* **`config` on the bus is the file, not the overlay.** The Rust runner publishes the compiled-in
  `config.ini`; `APK_BT_ADAPTER` / `APK_BT_SCAN_INTERVAL` are applied by `Settings::load`, so the
  values actually used are in `incoming/detail` (`sweep every Ns`), not in `bluetooth/config`.
  The Python runner laid them over before publishing.
