# PLUGIN.BLUETOOTH manual

This manual uses ASD-STE100 Simplified Technical English.

## Purpose

The plugin shows the Bluetooth controllers of this host and the devices that they hear. It can pair, connect and remove a device.

## Before you start

- The host must have a Bluetooth controller.
- For pairing and discovery, `bluetoothd` must run on the host.
- You must have the APK.audio monorepo, Docker and a broker.

WARNING: The container runs as user 0 and uses the system bus. Start it only on a host that you control.

## Start the plugin

1. Go to the repository root.
2. Run `COMPOSE_PROFILES=discovery docker compose -f PODS/POD.THICK/PLUGINS/PLUGIN.BLUETOOTH/Docker/docker-compose.yml up -d --build`.
3. Read `APK.audio/System/Protocols/bluetooth/incoming/detail`.
4. Check that it names your controller count, BlueZ and the raw monitor.

## The panel

Each controller has its own panel. The picture shows the shipped template with no device. A dash is a value that no device filled.

![The controller panel template: name, address, status and counters](../%F0%9F%93%B8Shots/panel.png)

*The Touch Panel Builder draws the template. The header says that the panel sends nothing.*

## Control a controller or a device

1. Publish a message to `APK.audio/System/Protocols/bluetooth/outgoing/command`. Do not set the retain flag.
2. Read the answer on `incoming/reply`.
3. For a controller, use `power`, `discoverable` or `discovery` with `on`.
4. For a device, use `pair`, `connect`, `trust`, `block` or `remove` with `address`.

CAUTION: `remove` deletes the bond of the device. You must pair it again.

## See what the plugin would publish

1. Go to `PODS/POD.THICK/DISCOVERY.Engine/SRC`.
2. Run `cargo run -q -p apkaudio-bluetooth --bin apk-bluetooth-list`.

## Troubleshooting

| Problem | Cause | Action |
|---|---|---|
| The state is `partial`. | BlueZ is not reachable. | Start `bluetoothd` and check the socket. |
| The detail says `raw monitor off`. | The container has no `NET_RAW`. | Keep `cap_add: [NET_RAW]`. |
| Pairing fails. | The device wants a PIN. | Pair it with the host tools. |
| No devices show. | Discovery is off. | Send `discovery` with `on` true. |
| Discovery does not start. | BlueZ answers `InProgress`. | Wait 60 seconds. The plugin turns the adapter off and on. |
| A company shows as a number. | The registry does not have the id. | Check the registry age in `incoming/detail`. |

## Limits

- Device and peer topics are not retained.
- The plugin uses no pairing agent of its own.
- A peer disappears 60 seconds after the last time that it is heard.
