# APK:plugin:BLUETOOTH

Lists this host's Bluetooth **controllers** (`hci0`, `hci1`, …) on the MQTT bus. That is all it
does today, plus one adapter panel per controller: it reads `/sys/class/bluetooth`, it does
not talk to BlueZ or D-Bus, scan for peripherals or BLE advertisements, read GATT services, or
take any command.

| | |
|---|---|
| **Recipe** | `Docker/docker-compose.yml` — service `bluetooth`, container `Plugin-BLUETOOTH`, profiles `baremetal`, `discovery`; in the pod (`x-apk-plugin: true`, include:d by `DISCOVERY.Engine`), extending `plugin-host-python` — image `apk-plugins-python:local` from `DISCOVERY.Engine/Docker/Dockerfile.python` |
| **Entry point** | `SRC/apkaudio_bluetooth.py` (`apkaudio-bluetooth` 0.2.0) on `apk_plugin_runner`, the Python twin of the runner crate — every `scan_interval_s` seconds (`SRC/config.ini`, default 5; `APK_BT_SCAN_INTERVAL` over it) lists `/sys/class/bluetooth/hci*` and reads each address (sysfs, else the `HCIGETDEVINFO` ioctl; left out while unknown) |
| **Talks to** | the MQTT broker only (`APK.audio/System/Protocols/bluetooth/#`) |

## On the bus

| Topic under `APK.audio/System/Protocols/bluetooth` | Retained | What |
|---|---|---|
| `Scan/State` | yes | `scanning` while running; `idle` after a stop (SIGTERM or ^C); `idle` too from the last will when the process dies (the death itself is the runner's `incoming/state = unavailable`) |
| `Scan/Log` | no | one line on each connect |
| `Device/<key>/{last_online,model,name,adapter,address,status,device_class}` | no — restated every sweep | `status` is `up`/`down` from `HCIGETDEVINFO`'s `HCI_UP` flag (`unknown` if the ioctl fails), `last_online` is `-1` (online now) while up and empty when the ioctl fails; one entry per controller `adapter` selects (`SRC/config.ini`, `APK_BT_ADAPTER` over it) (`*`, the default, = every `hci*`; or `hci0,hci1`); a controller that leaves sysfs, a stop or a kill just stops being restated. Retained copies left by an older build are cleared on connect |
| `config`, `status`, `host` | yes | the runner's: `[bluetooth]` as loaded (environment laid over), `online`, the machine |
| `incoming/state`, `incoming/detail`, `Agent/*` | yes | `listening` on connect and every 30 s; `unavailable` is the runner session's last will; `under_test` while withdrawn |
| `incoming/selftest`, `selftest_result`, `selftest_report` | yes | the self test (`self_test`), answered by the runner on `outgoing/selftest` + `outgoing/selftest_run` |
| `incoming/telemetry` | no | the runner's 15 s tick (uptime, pid, last tick age) |
| `incoming/api` | yes | the plugin's self-description, as every plugin |
| `APK.audio/System/Gui/Panels/bluetooth-<key>` | yes | the adapter view: `SRC/gui/bluetooth/bluetooth.json` bound to the controller's fields, drawn by the OS "Device Consoles" display; kept by the runner (`panels=["bluetooth"]`) while the kernel answers for the controller (up or down), emptied when it goes (`panels_expire_after_s`) |

The runner subscribes to its own `outgoing/#` (self test, `api_get`); the agent to `Device/+/+` only to clear stale retained fields; the runner's panel book subscribes to `Device/#` and `APK.audio/System/Gui/Panels/+`. Test: `PYTHONPATH=PODS/POD.THICK/DISCOVERY.Engine/SRC/RUNNER/python:contracts/python python3 -m unittest discover -s PODS/POD.THICK/PLUGINS/PLUGIN.BLUETOOTH/SRC -p '*test*.py'` (12 tests); the self test over the bus: publish `engaged` (retained) to `outgoing/selftest`, then `all` to `outgoing/selftest_run`.

More: [Documentation/](Documentation/README.md).

---

*© 2026 — Written & Maintained by Anthony P. Kuzub. MIT Licence.*

<!-- wiki:smoke -->
**Smoke test** — ❌ FAIL 1/2 since 2026-10-30 22:42 EDT — [results](Documentation/%F0%9F%A7%A9Manual%20and%20Artifacts/SMOKE.md)
<!-- /wiki:smoke -->
