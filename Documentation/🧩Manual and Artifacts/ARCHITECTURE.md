# PLUGIN.BLUETOOTH architecture

One Python script, `SRC/apkaudio_bluetooth.py` (`apkaudio-bluetooth` 0.2.0, token `bluetooth`),
on `apk_plugin_runner` (`DISCOVERY.Engine/SRC/RUNNER/python`, the Python twin of the runner
crate): an agent that lists the host's Bluetooth controllers and publishes them to the MQTT bus. Not a Rust
crate and not a member of the `DISCOVERY.Engine/SRC` workspace — `plugin-includes.sh` finds no
`Cargo.toml` here and leaves it out by detection.

← [Manual and Artifacts](INDEX.md) · [Repo README](../../README.md)

## Use

```sh
# on the host, from the checkout root: the runner and contracts come from PYTHONPATH (or
# APK_PLUGIN_RUNNER_PATH / APK_CONTRACTS_PYTHON_PATH), never from a path climbed out of this repo
export PYTHONPATH=PODS/POD.THICK/DISCOVERY.Engine/SRC/RUNNER/python:contracts/python
pip install paho-mqtt   # or apt install python3-paho-mqtt
MQTT_HOST=127.0.0.1 python3 PODS/POD.THICK/PLUGINS/PLUGIN.BLUETOOTH/SRC/apkaudio_bluetooth.py
mosquitto_sub -t 'APK.audio/System/Protocols/bluetooth/#' -v
```

## Flow

0. `runner.main` reads `SRC/config.ini` (`APK_PLUGIN_CONFIG` instead, if set), lays
   `APK_BT_ADAPTER` / `APK_BT_SCAN_INTERVAL` over `[bluetooth]` (`overlay_environment`), and
   starts its own session: last will `incoming/state = unavailable`, `config`/`status`/`host` and
   `incoming/api` retained on every connect, `outgoing/#` for the self test and `api_get`,
   `incoming/telemetry` and the health file every 15 s. `run_sysfs_scan` runs on its own thread;
   it returning, raising or not ticking for 120 s exits the process (70 / 101 / 75).
1. `discover_sysfs_adapters` lists `/sys/class/bluetooth/hci*` — narrowed to the names in
   `adapter` (`settings` → `adapter_filter`; `*` or empty = all, the default) — and reads each controller's address:
   a sysfs `address` file where the kernel has one, else the `HCIGETDEVINFO` ioctl on an HCI
   socket (`hci_dev_info`, read-only, no capability). `00:00:00:00:00:00` (a controller that
   never came up) counts as unknown. The same ioctl's `HCI_UP` flag is the controller's `up`
   (None when the ioctl cannot be asked): listed in sysfs means only that it exists.
2. `_load_runner` imports `apk_plugin_runner` from `APK_PLUGIN_RUNNER_PATH` or PYTHONPATH (the
   image sets it); `_load_contracts` the same with `APK_CONTRACTS_PYTHON_PATH`. No fallback path into
   DISCOVERY.Engine. Required. Topic roots come from `runner.module_topic(config, "bluetooth")`.
3. The agent's own session (`runner.agent_client`, credentials from `APK_MQTT_USERNAME` /
   `APK_MQTT_PASSWORD` when set). On every connect: `Scan/State = scanning` (retained), the
   agent state `listening` (`incoming/state`, `Agent/*`, retained; restated every 30 s), one
   `Scan/Log` line, and subscribes to `Device/+/+`: any retained non-empty field replayed there (left by an
   older build or a killed one) is cleared with an empty retained payload (`is_stale_retained`).
   The last will is `Scan/State = idle` (retained): `scanning`/`idle` are the scan-episode words, and the death is the runner's `incoming/state = unavailable`.
4. Every `scan_interval_s` seconds (default 5) `sweep` re-lists the adapters and publishes,
   NOT retained, `Device/<key>/last_online` first (`-1`, presence's ONLINE_NOW, while up;
   empty when the ioctl failed, so nothing unverified stands; not said while down), then
   `model`, `name`, `adapter` (the kernel index), `address` (left out while unknown, never
   empty), `status` (`up` / `down` from `HCI_UP`, `unknown` when the ioctl failed) and
   `device_class` (`HCI Controller`); a controller gone from sysfs is simply not restated, so
   neither a removal, a stop nor a `kill -9` leaves a field behind.
5. The adapter view is the RUNNER's (`panels=["bluetooth"]` in `main`; `apk_plugin_panels`,
   the Python twin of apk-plugin-runner's `panels.rs`). Its panel book reads those leaves
   (`device_depth: 1` in `gui/manifest.json`), binds `gui/bluetooth/bluetooth.json` and keeps
   it RETAINED at `APK.audio/System/Gui/Panels/bluetooth-<key>`: emptied at once when
   `last_online` stops saying online, after `panels_expire_after_s` (config.ini, 30 s) of
   silence, and — for a panel an earlier process left that no controller claims — after the
   runner's adopt grace. The plugin publishes no panel itself.
6. `SIGTERM` (`docker stop`) or `SIGINT`: the runner calls `say_stopped` (registered with
   `runner.at_stop`) — `Scan/State = idle`, awaited, disconnect — and exits 143; its
   session's will then says `incoming/state = unavailable`.

## On the bus (what the code publishes)

| Topic under `APK.audio/System/Protocols/bluetooth` | Retained | What |
|---|---|---|
| `Scan/State` | yes | `scanning`; `idle` on a stop; `idle` (last will) on a death |
| `Scan/Log` | no | one line per connect |
| `Device/<key>/{last_online,model,name,adapter,address,status,device_class}` | no (restated every sweep) | one entry per selected host controller; stops arriving when it leaves sysfs, on stop and on a kill |
| `config`, `status`, `host` | yes | the runner's, on every connect |
| `incoming/state`, `incoming/detail`, `incoming/interface`, `Agent/*` | yes | `listening` (agent), `unavailable` (runner's will), `under_test` (withdrawn) |
| `incoming/selftest`, `selftest_result`, `selftest_report` | yes | the self test (`self_test`: config, `adapter_filter`, `hci_dev_info` decode, panel template; `device`: sysfs lists controllers) |
| `incoming/telemetry` | no | the runner's 15 s sample |
| `incoming/api` | yes | the plugin's self-description, as every plugin |
| `APK.audio/System/Gui/Panels/bluetooth-<key>` | yes | the adapter panel (name, BD address, status, class, last online), placement `Device_Consoles`; published by the runner's panel book, emptied when the controller goes |

## Runtime

`Docker/docker-compose.yml`: service `bluetooth`, container `Plugin-BLUETOOTH`, extends
`plugin-host-python` from `DISCOVERY.Engine/Docker/plugin-base.yml` (image
`apk-plugins-python:local`, `DISCOVERY.Engine/Docker/Dockerfile.python`), host network, no
capabilities (the base's `cap_drop: [ALL]`) and no D-Bus socket, profiles `baremetal` and
`discovery`, command `python3 /src/PODS/POD.THICK/PLUGINS/PLUGIN.BLUETOOTH/SRC/apkaudio_bluetooth.py`
(the image mirrors the checkout under `/src`). Marked `x-apk-plugin: true` and include:d by the
engine's compose file.
