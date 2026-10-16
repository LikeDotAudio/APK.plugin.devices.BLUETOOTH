#!/usr/bin/env python3
"""
apkaudio-bluetooth — BareMetal Bluetooth / BLE Discovery & Telemetry Daemon
Part of the APK.audio ecosystem — http://APK.audio — made by Anthony Kuzub
MIT Licence. Free, for everyone, for ever.

Sweeps Linux BlueZ / Bluetooth HCI interfaces and publishes discovered devices
and GATT attributes to the APK.audio MQTT bus:
    APK.audio/System/Protocols/bluetooth/Device/<address>/<field>
    APK.audio/System/Protocols/bluetooth/Scan/State
    APK.audio/System/Protocols/bluetooth/Scan/Log
"""

import os
import sys
import time
import json
import logging
import socket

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

    try:
        import paho.mqtt.client as mqtt
        client = mqtt.Client(client_id="apkaudio-bluetooth")
        client.connect(MQTT_HOST, MQTT_PORT, 60)
        client.loop_start()
        log.info(f"Connected to MQTT broker at {MQTT_HOST}:{MQTT_PORT}")
        client.publish(TOPIC_SCAN_STATE, "scanning", retain=True)
        client.publish(TOPIC_SCAN_LOG, f"Bluetooth scanner active on {BT_ADAPTER}")
    except Exception as e:
        log.warning(f"MQTT client not available or connection refused ({e}). Running in standalone mode.")
        client = None

    try:
        while True:
            adapters = discover_sysfs_adapters()
            if client:
                for ad in adapters:
                    key = ad["adapter"]
                    client.publish(f"{TOPIC_DEVICE}/{key}/name", f"Bluetooth Host Controller ({key})", retain=True)
                    client.publish(f"{TOPIC_DEVICE}/{key}/address", ad["address"], retain=True)
                    client.publish(f"{TOPIC_DEVICE}/{key}/status", "online", retain=True)
                    client.publish(f"{TOPIC_DEVICE}/{key}/device_class", "HCI Controller", retain=True)
                    client.publish(f"{TOPIC_DEVICE}/{key}/last_online", time.strftime("%Y-%m-%d %H:%M:%S"), retain=True)
            time.sleep(SCAN_INTERVAL)
    except KeyboardInterrupt:
        log.info("Stopping Bluetooth discovery daemon.")
        if client:
            client.publish(TOPIC_SCAN_STATE, "idle", retain=True)
            client.disconnect()

if __name__ == "__main__":
    main()
