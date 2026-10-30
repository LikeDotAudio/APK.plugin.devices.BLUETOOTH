#!/usr/bin/env python3
"""
apkaudio-bluetooth — BareMetal Bluetooth / BLE Discovery & Telemetry Daemon
Part of the APK.audio ecosystem — http://APK.audio — made by Anthony Kuzub
MIT Licence. Free, for everyone, for ever.

Lists this host's Bluetooth CONTROLLERS (/sys/class/bluetooth/hci*) and
publishes each one to the APK.audio MQTT bus. It does not talk to BlueZ or
D-Bus, scan for peripherals, read GATT or take any command:
    APK.audio/System/Protocols/bluetooth/Device/<hciN>/<field>   (retained)
    APK.audio/System/Protocols/bluetooth/Scan/State              (retained)
    APK.audio/System/Protocols/bluetooth/Scan/Log

UNREACHABLE IS DEAD: a controller that leaves sysfs has its retained fields
cleared on the next sweep, and a stop (SIGTERM from `docker stop`, or ^C)
clears them all and says `Scan/State = idle`. A death says `error` through the
last will, so nothing claims `scanning` for a process that is gone.
"""

import os
import sys
import time
import json
import logging
import signal

logging.basicConfig(level=logging.INFO, format="%(asctime)s [%(levelname)s] %(message)s")
log = logging.getLogger("apkaudio-bluetooth")

MQTT_HOST = os.environ.get("MQTT_HOST", "127.0.0.1")
MQTT_PORT = int(os.environ.get("MQTT_PORT", 1883))
BT_ADAPTER = os.environ.get("APK_BT_ADAPTER", "hci0")
SCAN_INTERVAL = int(os.environ.get("APK_BT_SCAN_INTERVAL", 5))

TOPIC_ROOT = "APK.audio/System/Protocols/bluetooth"
TOPIC_DEVICE = f"{TOPIC_ROOT}/Device"
TOPIC_SCAN_STATE = f"{TOPIC_ROOT}/Scan/State"
TOPIC_SCAN_LOG = f"{TOPIC_ROOT}/Scan/Log"
TOKEN = "bluetooth"
# Every retained field one controller owns; cleared together when it goes.
ADAPTER_FIELDS = ("name", "address", "status", "device_class", "last_online")
PLUGIN_VERSION = "0.1.0"


def _load_plugin_api():
    """`apk_plugin_api`, the shared Python half of `incoming/api` (PLAN-3402.01).

    The same document every Rust plugin publishes through apk-plugin-runner, so
    GET /plugins on the node lists this plugin too. Looked for at
    APK_PLUGIN_API_PATH, then in the source tree beside this file. Not found is
    a warning, not a crash: the API describes the scanner, it is not the scan.
    """
    here = os.path.dirname(os.path.abspath(__file__))
    for path in (os.environ.get("APK_PLUGIN_API_PATH"),
                 os.path.join(here, "..", "..", "..", "DISCOVERY.Engine", "SRC", "RUNNER", "python")):
        if path and os.path.isdir(path) and path not in sys.path:
            sys.path.insert(0, path)
    try:
        import apk_plugin_api
        return apk_plugin_api
    except ImportError as e:
        log.warning(f"apk_plugin_api not found ({e}); no incoming/api document will be published")
        return None

def discover_sysfs_adapters():
    """Inspect /sys/class/bluetooth for adapters on Linux."""
    adapters = []
    base = "/sys/class/bluetooth"
    if os.path.exists(base):
        for entry in os.listdir(base):
            if entry.startswith("hci"):
                addr_file = os.path.join(base, entry, "address")
                addr = ""
                if os.path.exists(addr_file):
                    try:
                        with open(addr_file, "r") as f:
                            addr = f.read().strip()
                    except Exception:
                        pass
                adapters.append({"adapter": entry, "address": addr})
    return adapters

def main():
    log.info("Starting apkaudio-bluetooth BareMetal discovery daemon...")
    adapters = discover_sysfs_adapters()
    log.info(f"Detected Bluetooth adapters in sysfs: {adapters}")

    plugin_api = _load_plugin_api()
    api = None
    if plugin_api:
        api = plugin_api.PluginApi(
            TOKEN,
            config={"adapter": BT_ADAPTER, "scan_interval_s": SCAN_INTERVAL},
            config_source="environment",
            broker_host=MQTT_HOST,
            broker_port=MQTT_PORT,
            authenticated=bool(os.environ.get("APK_MQTT_USERNAME")),
            plugin_crate="apkaudio-bluetooth",
            plugin_version=PLUGIN_VERSION,
        )

    def api_fields():
        return {"agents": ["sysfs_scan"], "presence_online": len(discover_sysfs_adapters())}

    def on_connect(client, userdata, flags, rc, *rest):
        # EVERY connect: the subscription does not survive a clean session,
        # and the broker may have lost the retained document.
        # `scanning` on every connect, after the will a reconnect re-arms.
        client.publish(TOPIC_SCAN_STATE, "scanning", qos=1, retain=True)
        client.publish(TOPIC_SCAN_LOG, f"Bluetooth controller sweep active, every {SCAN_INTERVAL}s")
        if api:
            api.attach(client)
            api.publish(client, **api_fields())

    def on_message(client, userdata, message):
        if api:
            api.handle(message, **api_fields())

    try:
        import paho.mqtt.client as mqtt
        client = mqtt.Client(client_id="apkaudio-bluetooth")
        user = os.environ.get("APK_MQTT_USERNAME")
        if user:
            client.username_pw_set(user, os.environ.get("APK_MQTT_PASSWORD") or None)
        # A process that dies cannot say it stopped: the broker says it for it.
        client.will_set(TOPIC_SCAN_STATE, "error", qos=1, retain=True)
        client.on_connect = on_connect
        client.on_message = on_message
        client.connect(MQTT_HOST, MQTT_PORT, 60)
        client.loop_start()
        log.info(f"Connected to MQTT broker at {MQTT_HOST}:{MQTT_PORT}")
    except Exception as e:
        log.warning(f"MQTT client not available or connection refused ({e}). Running in standalone mode.")
        client = None

    # `docker stop` sends SIGTERM, which Python does not turn into an exception
    # by itself; without this the process died mid-sleep and left `scanning`
    # and every controller's `online` retained for ever.
    def on_term(signum, frame):
        raise SystemExit(0)
    signal.signal(signal.SIGTERM, on_term)

    published = set()
    try:
        while True:
            published = sweep(client, published)
            time.sleep(SCAN_INTERVAL)
    except (KeyboardInterrupt, SystemExit):
        log.info("Stopping Bluetooth discovery daemon.")
    finally:
        if client:
            # Nothing is vouched for once the scanner stops: clear every
            # controller it published, then say it is idle.
            infos = [clear_adapter(client, key) for key in sorted(published)]
            infos.append([client.publish(TOPIC_SCAN_STATE, "idle", qos=1, retain=True)])
            for info in (i for group in infos for i in group):
                info.wait_for_publish(timeout=2)
            client.disconnect()
            client.loop_stop()


def clear_adapter(client, key):
    """Delete one controller's retained fields (an empty retained payload)."""
    return [client.publish(f"{TOPIC_DEVICE}/{key}/{field}", b"", qos=1, retain=True)
            for field in ADAPTER_FIELDS]


def sweep(client, published):
    """Publish every controller sysfs lists now; clear those it no longer does.

    Returns the set of controller names now on the bus.
    """
    adapters = discover_sysfs_adapters()
    present = {ad["adapter"] for ad in adapters}
    if client:
        for key in sorted(published - present):
            log.info(f"{key} left sysfs; clearing its retained fields")
            clear_adapter(client, key)
        for ad in adapters:
            key = ad["adapter"]
            client.publish(f"{TOPIC_DEVICE}/{key}/name", f"Bluetooth Host Controller ({key})", retain=True)
            client.publish(f"{TOPIC_DEVICE}/{key}/address", ad["address"], retain=True)
            client.publish(f"{TOPIC_DEVICE}/{key}/status", "online", retain=True)
            client.publish(f"{TOPIC_DEVICE}/{key}/device_class", "HCI Controller", retain=True)
            client.publish(f"{TOPIC_DEVICE}/{key}/last_online", time.strftime("%Y-%m-%d %H:%M:%S"), retain=True)
        return present
    return set()

if __name__ == "__main__":
    main()
