# APK:plugin:BLUETOOTH

Bluetooth & BLE BareMetal peripheral scanner, signal monitor, and GATT service inspector.

| | |
|---|---|
| **Recipe** | `Docker/docker-compose.yml` — service `bluetooth`, container `Plugin-BLUETOOTH`, profile `baremetal` |
| **Entry point** | `apkaudio-bluetooth` daemon — connects to Linux BlueZ via D-Bus / HCI sockets and sweeps BLE advertisements & connected devices |
| **Profile** | `baremetal`, `discovery` |
| **Talks to** | the MQTT broker only (`APK.audio/System/Protocols/bluetooth/#`) and local BlueZ daemon |

## How it is discovered

The daemon reads Linux BlueZ DBus objects (`org.bluez`) on the system bus (`/var/run/dbus/system_bus_socket`), inspecting active adapters (`hci0`, `hci1`), scanned BLE beacons, and paired Bluetooth Classic/LE peripherals.

## On the bus

| Topic | Retained | What |
|---|---|---|
| `APK.audio/System/Protocols/bluetooth/Scan/State` | yes | `idle` / `scanning` / `error` |
| `APK.audio/System/Protocols/bluetooth/Scan/Log` | no | Real-time scan log telemetry lines |
| `APK.audio/System/Protocols/bluetooth/Device/<address>/<field>` | yes | Individual device attributes (`name`, `alias`, `rssi`, `services`, `connected`, `paired`) |
| `APK.audio/System/Protocols/bluetooth/Device/<address>/Control/<verb>` | no | Control verbs: `Connect`, `Disconnect`, `Pair` |
| `APK.audio/System/Protocols/bluetooth/Device/Rescan` | no | Command: trigger discovery sweep |
| `APK.audio/System/Protocols/bluetooth/Device/Clear` | no | Command: flush stale device cache |

---

*© 2026 — Written & Maintained by Anthony P. Kuzub. MIT Licence.*

<!-- wiki:smoke -->
**Smoke test** — ❌ FAIL 1/2 since 2026-10-30 16:00 EDT — [results](Documentation/%F0%9F%A7%A9Manual%20and%20Artifacts/SMOKE.md)
<!-- /wiki:smoke -->
