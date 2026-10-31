# Principles PLUGIN.BLUETOOTH keeps

Each rule is pointed at the code that keeps it; where the code bends one, it says so. Ecosystem
rules live in the root: [Doctrine](../../../../../../Documentation/%F0%9F%8F%9BPhilosophy/Doctrine/readme.Doctrine.md),
[Dockers](../../../../../../Documentation/%F0%9F%8F%9BPhilosophy/Dockers/readme.Dockers.md).

← [Philosophy](INDEX.md) · [Repo README](../../README.md)

| Principle | Kept by |
|---|---|
| **Read the host, ask nothing.** Adapters are found by listing `/sys/class/bluetooth/hci*` and reading each address and up/down (the sysfs `address` file, else the read-only `HCIGETDEVINFO` ioctl, whose `HCI_UP` flag is the status; an unknown address is left out, not published empty); no HCI command is sent and no device is paired or connected. | `discover_sysfs_adapters`, [`apkaudio_bluetooth.py:147`](../../SRC/apkaudio_bluetooth.py). |
| **A plugin in Python is a plugin like any other.** It runs on `apk_plugin_runner`, the Python twin of `apk-plugin-runner`: the same retained config, last will (`incoming/state = unavailable`), telemetry, self test, `incoming/api` (so `GET /plugins` lists it), health file and stall watchdog, which every sweep's `tick()` arms. The runner is required, not optional: without it there is no plugin. | `_load_runner`, `main` → `runner.main(...)`, `run_sysfs_scan`, `self_test` in `apkaudio_bluetooth.py`; `DISCOVERY.Engine/SRC/RUNNER/python/apk_plugin_runner.py`. |
| **Tunables live in config.ini; the environment may override.** `adapter` (`*` = every `hci*`, or a comma list) and `scan_interval_s` are `[bluetooth]` in `SRC/config.ini`; `APK_BT_ADAPTER` / `APK_BT_SCAN_INTERVAL` are laid over them BEFORE the runner publishes, so `bluetooth/config` says what it scans with. The broker is the base's. | `settings`, `overlay_environment`; [`SRC/config.ini`](../../SRC/config.ini); `environment:` in [`Docker/docker-compose.yml`](../../Docker/docker-compose.yml). |
| **In the pod, on the Python plugin image.** The compose file carries `x-apk-plugin: true`, the engine's `include:` list names it, and it extends `plugin-host-python` (`apk-plugins-python:local`); `plugin-includes.sh` (run by `naming.sh`) fails if either changes alone. | top of [`Docker/docker-compose.yml`](../../Docker/docker-compose.yml); `DISCOVERY.Engine/Docker/Dockerfile.python`; `PODS/POD.manager/MANAGER.Docktor/K8/plugin-includes.sh`. |
| **Unreachable is dead.** Controller fields are restated every sweep and never retained, so a controller that leaves sysfs, a stop and a `kill -9` all leave nothing behind; stale retained fields from older builds are cleared on connect. A stop says `idle`; a death says `error` through the last will. | `sweep`, `is_stale_retained` and the `Device/+/+` subscription in `on_connect`; `will_set`; `say_stopped`, the runner's stop hook (`runner.at_stop`) on SIGTERM. |
| **The controller presents its own panel.** Each controller the kernel answers for has an adapter panel retained at `Gui/Panels/bluetooth-<key>`, presented by the runner (`panels=["bluetooth"]`, `apk_plugin_panels`) from `gui/`, so the OS draws it with no Bluetooth window and the plugin hand-publishes no panel; it is emptied when the controller stops saying online, after `panels_expire_after_s` of silence, and (left by a kill) after the runner's adopt grace. | `main` (`panels=[TOKEN]`), `last_online` in `sweep`; `SRC/apkaudio_bluetooth_panels_test.py` (`AdapterPanel`). |
| **Identity is the BD address, never the kernel index.** A controller is filed under `Device/<key>`, `key` = `identity.device_id_for("bluetooth", None, <BD address>)` as one topic level (`bluetooth_AA_BB_CC_DD_EE_FF`); `hciN` is a boot-order accident, so it is the `adapter` field, and the key only when the kernel will not give the address. | `device_key`; `SRC/apkaudio_bluetooth_panels_test.py` (`Identity`). |
| **Least privilege, named.** Host networking from the base, no capabilities and no D-Bus socket: reading sysfs needs neither. | no `cap_add`, no `volumes` in the compose file; `cap_drop: [ALL]` in `plugin-base.yml`. |

## Where the code bends a rule

* None known: `adapter` is read (`settings` → `adapter_filter`), and controller fields are
  unretained, so a death leaves none behind.

## Kept by design (audit 2026-10-30)

* **Compose `extends` DISCOVERY.Engine's `plugin-base.yml` (`plugin-host-python`), and the command
  runs the script at its checkout path under `/src`.** The Python plugin image
  (`DISCOVERY.Engine/Docker/Dockerfile.python`) mirrors the checkout under `/src` for every Python
  plugin, with PYTHONPATH set to the runner and contracts there; one image, one layout. What this
  repository controls — no runtime path climbed into another repository — is done (`_load_runner`,
  `_load_contracts`).
* **The panels are the runner's.** `panels=["bluetooth"]`: `apk_plugin_panels`, the twin of
  `panels.rs`, presents them from `gui/`; this plugin publishes only `Device/<key>/<field>` leaves
  (`model`, `last_online = -1` while up, empty when unverified).
