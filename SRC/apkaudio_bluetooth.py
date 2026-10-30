#!/usr/bin/env python3
"""
apkaudio-bluetooth — BareMetal Bluetooth / BLE Discovery & Telemetry Daemon
Part of the APK.audio ecosystem — http://APK.audio — made by Anthony Kuzub
MIT Licence. Free, for everyone, for ever.

Lists this host's Bluetooth CONTROLLERS (/sys/class/bluetooth/hci*) and
publishes each one to the APK.audio MQTT bus, with an adapter panel per
controller the kernel answers for. It does not talk to BlueZ or D-Bus, scan for
peripherals, read GATT or take any command:
    APK.audio/System/Protocols/bluetooth/Device/<hciN>/<field>   (NOT retained,
                                                                  restated every sweep)
    APK.audio/System/Protocols/bluetooth/Scan/State              (retained)
    APK.audio/System/Protocols/bluetooth/Scan/Log
    APK.audio/System/Gui/Panels/bluetooth-<hciN>                 (retained while listed)

APK_BT_ADAPTER picks the controllers: `*` (the default) or empty lists every
hci* in sysfs; `hci0` or `hci0,hci2` lists only those.

UNREACHABLE IS DEAD: controller fields are restated every sweep and never
retained, so a controller that leaves sysfs, a stop, AND a kill -9 all leave
nothing behind — the fields just stop arriving. A stop says
`Scan/State = idle`; a death says `error` through the last will. Retained
controller fields from an older build (or a killed one) are cleared on connect.
"""

import os
import sys
import time
import json
import logging
import signal
import socket
import struct

logging.basicConfig(level=logging.INFO, format="%(asctime)s [%(levelname)s] %(message)s")
log = logging.getLogger("apkaudio-bluetooth")

MQTT_HOST = os.environ.get("MQTT_HOST", "127.0.0.1")
MQTT_PORT = int(os.environ.get("MQTT_PORT", 1883))
BT_ADAPTER = os.environ.get("APK_BT_ADAPTER", "*")
SCAN_INTERVAL = int(os.environ.get("APK_BT_SCAN_INTERVAL", 5))

TOPIC_ROOT = "APK.audio/System/Protocols/bluetooth"
TOPIC_DEVICE = f"{TOPIC_ROOT}/Device"
TOPIC_SCAN_STATE = f"{TOPIC_ROOT}/Scan/State"
TOPIC_SCAN_LOG = f"{TOPIC_ROOT}/Scan/Log"
TOKEN = "bluetooth"
# Every field one controller owns.
ADAPTER_FIELDS = ("name", "address", "status", "device_class", "last_online")


# Where every device panel is retained — apk-plugin-runner's PANELS_TOPIC_ROOT
# and the shell's OS.PANELS_TOPIC_ROOT say the same (LOOSE-device-panel-gaps).
PANELS_TOPIC_ROOT = "APK.audio/System/Gui/Panels"
GUI_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "gui")
DEVICE_CONTROL_LEAF = "Control"


def adapter_filter(value):
    """`APK_BT_ADAPTER` as a set of controller names, or None for "all".

    `*` or empty means every hci* sysfs lists; otherwise a comma-separated list.
    """
    names = {n.strip() for n in (value or "").split(",") if n.strip()}
    return None if not names or "*" in names else names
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

# HCIGETDEVINFO = _IOR('H', 211, int): the kernel's own answer for one
# controller, struct hci_dev_info { u16 dev_id; char name[8]; bdaddr_t bdaddr;
# ... }. sysfs has no `address` file for hci* on current kernels, so this is
# where the controller's identity is read. It needs no capability (the base's
# cap_drop: [ALL] stays) but does need the host's network namespace, which the
# recipe already has (network_mode: host). Wire constants, not tunables.
HCIGETDEVINFO = 0x800448D3
HCI_DEV_INFO_SIZE = 92
NO_ADDRESS = "00:00:00:00:00:00"
# hci_dev_info.flags (u32 at offset 16) bit HCI_UP (enum hci_state, = 0).
HCI_FLAGS_OFFSET = 16
HCI_UP = 1 << 0


def hci_dev_info(dev_id):
    """(address, up) from HCIGETDEVINFO; ("", None) when the kernel can't be asked.

    `address` is "" when unknown: a controller that never came up reports
    00:00:00:00:00:00, which is "not known", not an address. `up` is the
    HCI_UP flag — the controller is initialised and usable — not mere
    presence in sysfs (a USB controller that failed to initialise is listed
    there, DOWN, with an all-zero address). Any failure (no AF_BLUETOOTH, a
    container outside the host netns, a controller that just left) is
    ("", None): unverified, so never reported up.
    """
    try:
        import fcntl
        with socket.socket(socket.AF_BLUETOOTH, socket.SOCK_RAW, socket.BTPROTO_HCI) as s:
            buf = bytearray(struct.pack("<H", dev_id) + bytes(HCI_DEV_INFO_SIZE - 2))
            fcntl.ioctl(s, HCIGETDEVINFO, buf)
    except (OSError, AttributeError, ValueError):
        return "", None
    return parse_dev_info(bytes(buf))


def parse_dev_info(raw):
    """struct hci_dev_info bytes -> (address, up)."""
    flags = struct.unpack_from("<I", raw, HCI_FLAGS_OFFSET)[0]
    return bdaddr_text(raw[10:16]), bool(flags & HCI_UP)


def hci_address(dev_id):
    """The controller's BD address from HCIGETDEVINFO, or "" when it is unknown."""
    return hci_dev_info(dev_id)[0]


def adapter_status(up):
    """`up` / `down` from HCI_UP; `unknown` when HCIGETDEVINFO could not be asked."""
    return "unknown" if up is None else ("up" if up else "down")


def bdaddr_text(raw):
    """bdaddr_t (6 bytes, little-endian) as AA:BB:CC:DD:EE:FF; "" for all-zero."""
    text = ":".join(f"{b:02X}" for b in reversed(raw))
    return "" if text == NO_ADDRESS else text


def discover_sysfs_adapters(wanted=None, base="/sys/class/bluetooth"):
    """Inspect /sys/class/bluetooth for adapters on Linux.

    `wanted` is `adapter_filter(APK_BT_ADAPTER)`: None lists every hci*.
    The address comes from a sysfs `address` file when a kernel has one, else
    from HCIGETDEVINFO; "" when neither knows it (the field is then left out).
    `up` is HCIGETDEVINFO's HCI_UP flag (None when it could not be read):
    being listed in sysfs says only that the controller exists.
    """
    adapters = []
    if os.path.exists(base):
        for entry in sorted(os.listdir(base)):
            if entry.startswith("hci") and (wanted is None or entry in wanted):
                addr_file = os.path.join(base, entry, "address")
                addr = ""
                if os.path.exists(addr_file):
                    try:
                        with open(addr_file, "r") as f:
                            addr = f.read().strip()
                    except Exception:
                        pass
                if addr.upper() == NO_ADDRESS:
                    addr = ""
                up = None
                if entry[3:].isdigit():
                    info_addr, up = hci_dev_info(int(entry[3:]))
                    addr = addr or info_addr
                adapters.append({"adapter": entry, "address": addr, "up": up})
    return adapters

# ── The adapter view: each controller presents its own panel ───────────────
# The Rust plugins get this from apk-plugin-runner (`panels = [...]`); this one
# is Python, so it does the same thing here in the runner's document shape:
# gui/manifest.json + gui/bluetooth/bluetooth.json, bound per controller and
# kept RETAINED at Gui/Panels/bluetooth-<hciN> while HCIGETDEVINFO answers for
# the controller (up or down — `status` says which). Gone from sysfs, the
# kernel not answering, or the plugin stopped: the panel is emptied.

def placement_of(tree):
    """`7_Device_Consoles` -> `Device_Consoles` (the runner's rule)."""
    n, sep, rest = tree.partition("_")
    return rest if sep and n.isdigit() else tree


def load_panel_template(gui_dir=GUI_DIR, family=TOKEN):
    """(placement, body) from gui/, or None when there is no usable template.

    A broken template must not stop the sweep: it is logged and no panel is
    presented, as in the runner.
    """
    try:
        with open(os.path.join(gui_dir, "manifest.json"), encoding="utf-8") as f:
            entry = json.load(f)[family]
        with open(os.path.join(gui_dir, family, f"{family}.json"), encoding="utf-8") as f:
            body = json.load(f)
    except (OSError, ValueError, KeyError) as e:
        log.warning(f"no {family} panel template in {gui_dir} ({e}); no panel will be presented")
        return None
    return placement_of(entry.get("tree", "Instruments")), body


def _substitute(node, marks):
    if isinstance(node, str):
        for mark, value in marks.items():
            node = node.replace("${" + mark + "}", value)
        return node
    if isinstance(node, list):
        return [_substitute(v, marks) for v in node]
    if isinstance(node, dict):
        return {k: _substitute(v, marks) for k, v in node.items()}
    return node


def _bind(node, base):
    """`device_state` -> `<base>/<field>`, `device_control` -> `<base>/Control/<Verb>`."""
    if isinstance(node, dict):
        if isinstance(node.get("device_state"), str):
            node["topic"] = f"{base}/{node['device_state']}"
        if isinstance(node.get("device_control"), str):
            node["topic"] = f"{base}/{DEVICE_CONTROL_LEAF}/{node['device_control']}"
        for v in node.values():
            _bind(v, base)
    elif isinstance(node, list):
        for v in node:
            _bind(v, base)


def panel_key(adapter):
    return f"{TOKEN}-{adapter}"


def panel_document(template, adapter):
    """The runner's `{key, folder, device, source, placements}` for one controller."""
    at, body = template
    base = f"{TOPIC_DEVICE}/{adapter}"
    key = panel_key(adapter)
    name = f"Bluetooth Host Controller ({adapter})"
    marks = {"model": "HCI Controller", "name": name, "family": TOKEN,
             "slug": key, "resource": base}
    content = _substitute(body, marks)
    _bind(content, base)
    return {
        "key": key,
        "folder": f"{adapter}_{TOKEN}",
        "device": {"type": TOKEN, "model": "HCI Controller", "resource": base,
                   "write_topic": f"{base}/{DEVICE_CONTROL_LEAF}", "serial": None},
        "source": f"plugin:{TOKEN}",
        "placements": [{"at": at, "frames": [{"path": f"{TOKEN}.json", "content": content}]}],
    }


class Panels:
    """Which panels this process holds on the broker, so only changes are sent.

    `inherited` is every retained panel of ours an earlier process left (read
    back from Gui/Panels/+); the next sweep, which sees every controller at
    once, empties each one it did not present.
    """

    def __init__(self, template):
        self.template = template
        self.ledger = {}
        self.inherited = set()

    def read_back(self, topic, payload):
        key = topic[len(PANELS_TOPIC_ROOT) + 1:]
        if not payload or key in self.ledger:
            self.inherited.discard(key)
            return
        try:
            source = json.loads(payload).get("source")
        except (ValueError, AttributeError):
            return
        if source == f"plugin:{TOKEN}":
            self.inherited.add(key)

    def reconcile(self, up_adapters):
        """[(topic, payload)] that bring the broker to exactly `up_adapters`' panels."""
        out = []
        wanted = {}
        if self.template:
            for adapter in up_adapters:
                wanted[panel_key(adapter)] = json.dumps(
                    panel_document(self.template, adapter), separators=(",", ":"), sort_keys=True)
        for key, text in wanted.items():
            if self.ledger.get(key) != text:
                out.append((f"{PANELS_TOPIC_ROOT}/{key}", text))
            self.ledger[key] = text
            self.inherited.discard(key)
        for key in sorted((set(self.ledger) - set(wanted)) | self.inherited):
            out.append((f"{PANELS_TOPIC_ROOT}/{key}", ""))
            self.ledger.pop(key, None)
        self.inherited.clear()
        return out

    def restate(self):
        """Every held panel again — after a reconnect the broker may have lost them."""
        return [(f"{PANELS_TOPIC_ROOT}/{k}", t) for k, t in sorted(self.ledger.items())]

    def clear_all(self):
        out = [(f"{PANELS_TOPIC_ROOT}/{k}", "") for k in sorted(self.ledger)]
        self.ledger.clear()
        return out


def main():
    log.info("Starting apkaudio-bluetooth BareMetal discovery daemon...")
    wanted = adapter_filter(BT_ADAPTER)
    adapters = discover_sysfs_adapters(wanted)
    log.info(f"Detected Bluetooth adapters in sysfs (APK_BT_ADAPTER={BT_ADAPTER!r}): {adapters}")

    panels = Panels(load_panel_template())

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
        return {"agents": ["sysfs_scan"], "presence_online": sum(1 for a in discover_sysfs_adapters(wanted) if a["up"])}

    def on_connect(client, userdata, flags, rc, *rest):
        # EVERY connect: the subscription does not survive a clean session,
        # and the broker may have lost the retained document.
        # `scanning` on every connect, after the will a reconnect re-arms.
        client.publish(TOPIC_SCAN_STATE, "scanning", qos=1, retain=True)
        client.publish(TOPIC_SCAN_LOG, f"Bluetooth controller sweep active, every {SCAN_INTERVAL}s")
        # Controller fields are never retained now; anything retained under
        # Device/ is left by an older build or a killed one. The broker replays
        # it to this subscription and on_message clears it.
        client.subscribe(f"{TOPIC_DEVICE}/+/+", qos=1)
        # Panels an earlier process left (a kill cannot empty them) are read
        # back and emptied by the next sweep unless a controller claims them.
        client.subscribe(f"{PANELS_TOPIC_ROOT}/+", qos=1)
        for topic, text in panels.restate():
            client.publish(topic, text, qos=1, retain=True)
        if api:
            api.attach(client)
            api.publish(client, **api_fields())

    def on_message(client, userdata, message):
        if message.topic.startswith(f"{PANELS_TOPIC_ROOT}/"):
            panels.read_back(message.topic, message.payload.decode("utf-8", "replace"))
            return
        if is_stale_retained(message):
            log.info(f"clearing stale retained {message.topic}")
            client.publish(message.topic, b"", qos=1, retain=True)
            return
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

    try:
        while True:
            sweep(client, wanted, panels)
            time.sleep(SCAN_INTERVAL)
    except (KeyboardInterrupt, SystemExit):
        log.info("Stopping Bluetooth discovery daemon.")
    finally:
        if client:
            # Controller fields were never retained, so they simply stop
            # arriving; only the retained state needs saying.
            for topic, text in panels.clear_all():
                client.publish(topic, text, qos=1, retain=True)
            client.publish(TOPIC_SCAN_STATE, "idle", qos=1, retain=True).wait_for_publish(timeout=2)
            client.disconnect()
            client.loop_stop()


def is_stale_retained(message):
    """A retained, non-empty controller field: left by an older build or a kill."""
    return (bool(message.retain) and bool(message.payload)
            and message.topic.startswith(f"{TOPIC_DEVICE}/"))


def sweep(client, wanted=None, panels=None):
    """Restate every wanted controller sysfs lists now (unretained).

    A controller that leaves sysfs is simply not restated: there is nothing
    retained to clear but its panel, which `panels` empties along with the
    panel of any controller the kernel no longer answers for. Returns the set of
    controller names published.
    """
    adapters = discover_sysfs_adapters(wanted)
    if client and panels is not None:
        # Up OR down: the kernel answered for it, so the controller is there
        # and its status is a fact worth showing. Unknown (the ioctl failed)
        # is unverified and gets no panel.
        for topic, text in panels.reconcile([ad["adapter"] for ad in adapters if ad["up"] is not None]):
            client.publish(topic, text, qos=1, retain=True)
    if client:
        for ad in adapters:
            key = ad["adapter"]
            client.publish(f"{TOPIC_DEVICE}/{key}/name", f"Bluetooth Host Controller ({key})")
            # Unknown is left out, never published empty: an empty payload
            # on the bus reads as "cleared", and an all-zero one as an identity.
            if ad["address"]:
                client.publish(f"{TOPIC_DEVICE}/{key}/address", ad["address"])
            # up/down is the kernel's HCI_UP flag, not presence in sysfs: a
            # controller that never finished initialising is listed but DOWN.
            client.publish(f"{TOPIC_DEVICE}/{key}/status", adapter_status(ad["up"]))
            client.publish(f"{TOPIC_DEVICE}/{key}/device_class", "HCI Controller")
            # Only a controller seen up was online at this instant.
            if ad["up"]:
                client.publish(f"{TOPIC_DEVICE}/{key}/last_online", time.strftime("%Y-%m-%d %H:%M:%S"))
    return {ad["adapter"] for ad in adapters}

if __name__ == "__main__":
    main()
