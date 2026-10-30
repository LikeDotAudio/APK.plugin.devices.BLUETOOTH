# Principles PLUGIN.BLUETOOTH keeps

Each rule is pointed at the code that keeps it; where the code bends one, it says so. Ecosystem
rules live in the root: [Doctrine](../../../../../../Documentation/%F0%9F%8F%9BPhilosophy/Doctrine/readme.Doctrine.md),
[Dockers](../../../../../../Documentation/%F0%9F%8F%9BPhilosophy/Dockers/readme.Dockers.md).

← [Philosophy](INDEX.md) · [Repo README](../../README.md)

| Principle | Kept by |
|---|---|
| **Read the host, ask nothing.** Adapters are found by listing `/sys/class/bluetooth/hci*` and reading each `address` file; no HCI command is sent and no device is paired or connected. | `discover_sysfs_adapters`, [`apkaudio_bluetooth.py:65`](../../SRC/apkaudio_bluetooth.py). |
| **Every plugin describes itself on the bus.** The probe publishes the same retained `incoming/api` document the Rust plugins publish through `apk-plugin-runner`, so `GET /plugins` on the node lists it too. | `_load_plugin_api` (`:45`), `PluginApi(...)` (`:91`), re-attached on every connect in `on_connect` (`:105`). |
| **A missing helper is a warning, not a crash.** No `apk_plugin_api` means no API document; no broker means the loop keeps running stand-alone. | `_load_plugin_api` `ImportError` arm; the `except` around the MQTT connect (`:132`). |
| **Tunables come from the environment, not the source.** Broker, adapter and sweep interval are `MQTT_HOST`, `MQTT_PORT`, `APK_BT_ADAPTER`, `APK_BT_SCAN_INTERVAL`, set in the compose file. | module constants, `apkaudio_bluetooth.py:30-33`; `environment:` in [`Docker/docker-compose.yml`](../../Docker/docker-compose.yml). |
| **A plugin that cannot run in the pod says so and stays out.** The shared plugin image has no `python3` and no `/app/SRC`, so the compose file carries `x-apk-standalone` and the engine's `include:` list does not name it; `plugin-includes.sh` (run by `naming.sh`) fails if either changes alone. | top of [`Docker/docker-compose.yml`](../../Docker/docker-compose.yml); `PODS/POD.manager/MANAGER.Docktor/K8/plugin-includes.sh`. |
| **Unreachable is dead.** A controller that leaves sysfs has its retained fields cleared on the next sweep; a stop clears them all and says `idle`; a death says `error` through the last will. | `sweep` and `clear_adapter` (`:162`, `:168`); `will_set` (`:126`); the `SIGTERM` handler (`:141`) and the `finally` arm. |
| **Least privilege, named.** Host networking from the base, no capabilities and no D-Bus socket: reading sysfs needs neither. | no `cap_add`, no `volumes` in the compose file; `cap_drop: [ALL]` in `plugin-base.yml`. |

## Where the code bends a rule

* **Declared config is read config.** `APK_BT_ADAPTER` is published in the `incoming/api` config
  but nothing reads it: every controller in sysfs is listed.
* A death clears no `Device/<hciN>` field — a last will carries one topic, and it is spent on
  `Scan/State = error`; a reader must take `error` to mean the controller fields are unvouched.
