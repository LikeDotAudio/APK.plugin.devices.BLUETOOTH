# Principles PLUGIN.BLUETOOTH keeps

Each rule is pointed at the code that keeps it; where the code bends one, it says so. Ecosystem
rules live in the root: [Doctrine](../../../../../../Documentation/%F0%9F%8F%9BPhilosophy/Doctrine/readme.Doctrine.md),
[Dockers](../../../../../../Documentation/%F0%9F%8F%9BPhilosophy/Dockers/readme.Dockers.md).

← [Philosophy](INDEX.md) · [Repo README](../../README.md)

| Principle | Kept by |
|---|---|
| **Read the host, ask nothing.** Adapters are found by listing `/sys/class/bluetooth/hci*` and reading each `address` file; no HCI command is sent and no device is paired or connected. | `discover_sysfs_adapters`, [`apkaudio_bluetooth.py:57`](../../SRC/apkaudio_bluetooth.py). |
| **Every plugin describes itself on the bus.** The probe publishes the same retained `incoming/api` document the Rust plugins publish through `apk-plugin-runner`, so `GET /plugins` on the node lists it too. | `_load_plugin_api` (`:37`), `PluginApi(...)` (`:83`), re-attached on every connect in `on_connect` (`:97`). |
| **A missing helper is a warning, not a crash.** No `apk_plugin_api` means no API document; no broker means the loop keeps running stand-alone. | `_load_plugin_api` `ImportError` arm; the `except` around the MQTT connect (`:122`). |
| **Tunables come from the environment, not the source.** Broker, adapter and sweep interval are `MQTT_HOST`, `MQTT_PORT`, `APK_BT_ADAPTER`, `APK_BT_SCAN_INTERVAL`, set in the compose file. | module constants, `apkaudio_bluetooth.py:23-26`; `environment:` in [`Docker/docker-compose.yml`](../../Docker/docker-compose.yml). |
| **A plugin that cannot run in the pod says so and stays out.** The shared plugin image has no `python3` and no `/app/SRC`, so the compose file carries `x-apk-standalone` and the engine's `include:` list does not name it; `plugin-includes.sh` (run by `naming.sh`) fails if either changes alone. | top of [`Docker/docker-compose.yml`](../../Docker/docker-compose.yml); `PODS/POD.manager/MANAGER.Docktor/K8/plugin-includes.sh`. |
| **Least privilege, named.** Host networking, `NET_ADMIN` + `NET_RAW`, and the host D-Bus system socket read-only. | `cap_add`, `network_mode`, `volumes` in the compose file. |

## Where the code bends a rule

* **Unreachable is dead** is not kept yet: every per-adapter field is published *retained* and
  nothing clears it when an adapter disappears, so a removed dongle stays `online` on the bus
  (`:131-135`).
* `Scan/State` goes to `idle` only on `KeyboardInterrupt`; a `SIGTERM` from `docker stop` leaves
  `scanning` retained (`:140`).
* The README describes BlueZ D-Bus sweeps, BLE advertisements, GATT services and `Connect` /
  `Pair` / `Rescan` / `Clear` verbs. The code does none of that today: it lists host controllers
  only, and subscribes to nothing but its own `incoming/api` request.
