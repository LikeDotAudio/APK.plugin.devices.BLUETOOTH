# PLUGIN.BLUETOOTH architecture

One Python script, `SRC/apkaudio_bluetooth.py` (`apkaudio-bluetooth` 0.1.0, token `bluetooth`):
a probe that lists the host's Bluetooth controllers and publishes them to the MQTT bus. Not a Rust
crate and not a member of the `DISCOVERY.Engine/SRC` workspace — `plugin-includes.sh` finds no
`Cargo.toml` here and leaves it out by detection.

← [Manual and Artifacts](INDEX.md) · [Repo README](../../README.md)

## Use

```sh
# on the host, from the checkout root (finds apk_plugin_api in DISCOVERY.Engine/SRC/RUNNER/python)
pip install paho-mqtt
MQTT_HOST=127.0.0.1 python3 PODS/POD.THICK/PLUGINS/PLUGIN.BLUETOOTH/SRC/apkaudio_bluetooth.py
mosquitto_sub -t 'APK.audio/System/Protocols/bluetooth/#' -v
```

## Flow

1. `discover_sysfs_adapters` lists `/sys/class/bluetooth/hci*` — narrowed to the names in
   `APK_BT_ADAPTER` (`adapter_filter`; `*` or empty = all, the default) — and reads each controller's address:
   a sysfs `address` file where the kernel has one, else the `HCIGETDEVINFO` ioctl on an HCI
   socket (`hci_dev_info`, read-only, no capability). `00:00:00:00:00:00` (a controller that
   never came up) counts as unknown. The same ioctl's `HCI_UP` flag is the controller's `up`
   (None when the ioctl cannot be asked): listed in sysfs means only that it exists.
2. `_load_plugin_api` imports `apk_plugin_api` from `APK_PLUGIN_API_PATH`, else from
   `../../../DISCOVERY.Engine/SRC/RUNNER/python` beside the script; without it, no API document.
3. Connect to `MQTT_HOST:MQTT_PORT` with `paho-mqtt` (username/password from
   `APK_MQTT_USERNAME` / `APK_MQTT_PASSWORD` when set). On every connect `PluginApi.attach` +
   `publish` put the retained `incoming/api` document up (fields: `agents: ["sysfs_scan"]`,
   `presence_online` = count of adapters with `HCI_UP`), `Scan/State = scanning` (retained) and one `Scan/Log`
   line, and subscribes to `Device/+/+`: any retained non-empty field replayed there (left by an
   older build or a killed one) is cleared with an empty retained payload (`is_stale_retained`).
   The last will is `Scan/State = error` (retained).
4. Every `APK_BT_SCAN_INTERVAL` seconds (default 5) `sweep` re-lists the adapters and publishes,
   NOT retained, `Device/<hciN>/name`, `address` (left out while unknown, never empty), `status` (`up` / `down`
   from `HCI_UP`, `unknown` when the ioctl failed), `device_class` (`HCI Controller`),
   `last_online` (only while up); a controller gone from sysfs is simply not restated, so
   neither a removal, a stop nor a `kill -9` leaves a field behind. The same sweep keeps the
   adapter view: `Panels.reconcile` binds `gui/bluetooth/bluetooth.json` (placement from
   `gui/manifest.json`, the runner's document shape) to every controller the kernel answered
   for (up or down) and publishes it RETAINED at `APK.audio/System/Gui/Panels/bluetooth-<hciN>`
   only when it changed; a controller gone or unanswered has its panel emptied. Panels of ours
   read back on `Gui/Panels/+` that no controller claims (left by a kill) are emptied too.
5. `SIGTERM` (`docker stop`, turned into `SystemExit`) or `KeyboardInterrupt`: every published
   panel emptied, `Scan/State = idle`, awaited, disconnect.

## On the bus (what the code publishes)

| Topic under `APK.audio/System/Protocols/bluetooth` | Retained | What |
|---|---|---|
| `Scan/State` | yes | `scanning`; `idle` on a stop; `error` (last will) on a death |
| `Scan/Log` | no | one line per connect |
| `Device/<hciN>/{name,address,status,device_class,last_online}` | no (restated every sweep) | one entry per selected host controller; stops arriving when it leaves sysfs, on stop and on a kill |
| `incoming/api` (via `apk_plugin_api`) | yes | the plugin's self-description, as every plugin |
| `APK.audio/System/Gui/Panels/bluetooth-<hciN>` | yes | the adapter panel (name, BD address, status, class, last online), placement `Device_Consoles`; emptied when the controller goes and on stop |

## Runtime

`Docker/docker-compose.yml`: service `bluetooth`, container `Plugin-BLUETOOTH`, extends
`plugin-host` from `DISCOVERY.Engine/Docker/plugin-base.yml`, host network, no capabilities
(the base's `cap_drop: [ALL]`) and no D-Bus socket, profiles `baremetal` and `discovery`, command
`python3 /app/SRC/apkaudio_bluetooth.py`. Marked `x-apk-standalone`: the shared
`apk-plugins:local` image has no `python3`, so it is **stand-alone** and the engine does not
include it.
