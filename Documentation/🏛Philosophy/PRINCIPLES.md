# Principles PLUGIN.BLUETOOTH keeps

Each rule is pointed at the code that keeps it; where the code bends one, it says so. Ecosystem
rules live in the root: [Doctrine](../../../../../../Documentation/%F0%9F%8F%9BPhilosophy/Doctrine/readme.Doctrine.md),
[Dockers](../../../../../../Documentation/%F0%9F%8F%9BPhilosophy/Dockers/readme.Dockers.md).

← [Philosophy](INDEX.md) · [Repo README](../../README.md)

| Principle | Kept by |
|---|---|
| **Read the host, ask nothing.** Adapters are found by listing `/sys/class/bluetooth/hci*` and reading each address and up/down (the sysfs `address` file, else the read-only `HCIGETDEVINFO` ioctl, whose `HCI_UP` flag is the status; an unknown address is left out, not published empty); no HCI command is sent and no device is paired or connected. | `discover_sysfs_adapters`, [`apkaudio_bluetooth.py:147`](../../SRC/apkaudio_bluetooth.py). |
| **Every plugin describes itself on the bus.** The probe publishes the same retained `incoming/api` document the Rust plugins publish through `apk-plugin-runner`, so `GET /plugins` on the node lists it too. | `_load_plugin_api` (`:70`), `PluginApi(...)` (`:323`), re-attached on every connect in `on_connect` (`:337`). |
| **A missing helper is a warning, not a crash.** No `apk_plugin_api` means no API document; no broker means the loop keeps running stand-alone. | `_load_plugin_api` `ImportError` arm; the `except` around the MQTT connect (`:380`). |
| **Tunables come from the environment, not the source.** Broker, adapter selection and sweep interval are `MQTT_HOST`, `MQTT_PORT`, `APK_BT_ADAPTER` (`*` = every `hci*`, or a comma list), `APK_BT_SCAN_INTERVAL`, set in the compose file. | module constants and `adapter_filter` in `apkaudio_bluetooth.py`; `environment:` in [`Docker/docker-compose.yml`](../../Docker/docker-compose.yml). |
| **A plugin that cannot run in the pod says so and stays out.** The shared plugin image has no `python3` and no `/app/SRC`, so the compose file carries `x-apk-standalone` and the engine's `include:` list does not name it; `plugin-includes.sh` (run by `naming.sh`) fails if either changes alone. | top of [`Docker/docker-compose.yml`](../../Docker/docker-compose.yml); `PODS/POD.manager/MANAGER.Docktor/K8/plugin-includes.sh`. |
| **Unreachable is dead.** Controller fields are restated every sweep and never retained, so a controller that leaves sysfs, a stop and a `kill -9` all leave nothing behind; stale retained fields from older builds are cleared on connect. A stop says `idle`; a death says `error` through the last will. | `sweep`, `is_stale_retained` and the `Device/+/+` subscription in `on_connect`; `will_set`; the `SIGTERM` handler and the `finally` arm. |
| **The controller presents its own panel.** Each controller the kernel answers for has an adapter panel retained at `Gui/Panels/bluetooth-<hciN>`, in apk-plugin-runner's document shape from `gui/`, so the OS draws it with no Bluetooth window; it is emptied when the controller goes, on stop, and (left by a kill) on the next sweep. | `Panels`, `panel_document`, `load_panel_template` and the `panels` arm of `sweep`; `SRC/apkaudio_bluetooth_panels_test.py`. |
| **Least privilege, named.** Host networking from the base, no capabilities and no D-Bus socket: reading sysfs needs neither. | no `cap_add`, no `volumes` in the compose file; `cap_drop: [ALL]` in `plugin-base.yml`. |

## Where the code bends a rule

* None known: `APK_BT_ADAPTER` is read (`adapter_filter`), and controller fields are unretained,
  so a death leaves none behind.
