# 🔍 Architecture audit — PLUGIN.BLUETOOTH (2026-10-30)

Audited against the APK.audio multi-repo architecture standard: coupling, boundaries, duplication, contracts.
> **Superseded scope (2026-10-31):** this audit is of the Python build (`apkaudio_bluetooth.py`). The plugin is now the Rust crate `apkaudio-bluetooth` with BlueZ, the monitor channel and commands — see [ARCHITECTURE.md](../%F0%9F%A7%A9Manual%20and%20Artifacts/ARCHITECTURE.md). Kept as the record of what was audited.

← [Audits](INDEX.md) · Improvements: [🛣Roadmap/IMPROVEMENTS.md](../%F0%9F%9B%A3Roadmap/IMPROVEMENTS.md)

## Bounded context
Lists this host's Bluetooth *controllers* (`hci*`) on the bus from sysfs + the `HCIGETDEVINFO` ioctl, and presents one adapter panel per controller. No BlueZ, no D-Bus, no peripheral scan, no commands. Python, `SRC/apkaudio_bluetooth.py` (505 lines) on `apk_plugin_runner` (Python twin), plus a 54-line panel test. Everything tracked was read.

## Context map
| Talks to | How (topic / endpoint / file / import) | Relationship |
|---|---|---|
| DISCOVERY.Engine | compose `extends: ../../../DISCOVERY.Engine/Docker/plugin-base.yml` service `plugin-host-python` (`Docker/docker-compose.yml:14-15`); image `apk-plugins-python:local` mirrors the checkout under `/src`; `command` runs `/src/PODS/POD.THICK/PLUGINS/PLUGIN.BLUETOOTH/SRC/apkaudio_bluetooth.py` (`:25`) | Customer–Supplier (Engine supplies image + runtime) |
| apk_plugin_runner (Python) | `import apk_plugin_runner` after `sys.path.insert` of `APK_PLUGIN_RUNNER_PATH` or `../../../DISCOVERY.Engine/SRC/RUNNER/python` (`SRC/apkaudio_bluetooth.py:86-90`); CI checks out `APK.plugin.SDK` `runner/python` unpinned | Shared Kernel (unversioned at run time) |
| Linux kernel | `/sys/class/bluetooth/hci*`; `AF_BLUETOOTH` HCI socket ioctl (`SRC/apkaudio_bluetooth.py:139-160`) | Anti-Corruption Layer (`hci_dev_info`, `discover_sysfs_adapters`) |
| MQTT bus | `APK.audio/System/Protocols/bluetooth/{Scan/State,Scan/Log,Device/<hciN>/<field>}`; runner's `config`/`status`/`incoming/*`; panels `APK.audio/System/Gui/Panels/bluetooth-<hciN>` (retained) | Published Language |
| OS "Device Consoles" display | renders the panel from `SRC/gui/bluetooth/bluetooth.json` | Customer–Supplier |

## Scorecard
| Category | Score (0–3) | Finding |
|---|---|---|
| Coupling & Cohesion | 2 | No runtime path into another repository; runner and contracts from PYTHONPATH. The compose `extends` and the image's `/src` checkout path are the house pattern for Python plugins (PRINCIPLES.md). |
| Boundary Integrity | 3 | Kernel access isolated in small functions; the panel document is the runner's (`apk_plugin_panels`). |
| Duplication Control | 3 | No local panel builder; topic roots from `runner.module_topic`. |
| Testing & Contracts | 3 | 12 tests: panels through the runner's `Book`, identity keys, every `Device/<key>/<field>` address; container running and healthy (smoke container ✅). |
| Change management | 3 | `PLUGIN_VERSION` real; CI's SDK checkout pinned at `sdk-v0.5`. |
Score key: 3 meets the standard · 2 minor gaps · 1 significant gaps · 0 absent / violated.

## Findings
1. **Good — honest scope and least privilege.** Compose keeps the base's `cap_drop: [ALL]` and no D-Bus socket; README states exactly what it does not do.
2. **Good — unkept device fields.** Fields are restated every sweep and never retained; leftovers are cleared (`is_stale_retained`).

Delivered items are recorded in [🌍Publishing/DELIVERY.md](../%F0%9F%8C%8DPublishing/DELIVERY.md).
