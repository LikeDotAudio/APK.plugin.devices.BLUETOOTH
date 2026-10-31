#!/usr/bin/env python3
"""
apkaudio-bluetooth — BareMetal Bluetooth / BLE Discovery & Telemetry Daemon
Part of the APK.audio ecosystem — http://APK.audio — made by Anthony Kuzub
MIT Licence. Free, for everyone, for ever.

Lists this host's Bluetooth CONTROLLERS (/sys/class/bluetooth/hci*) and
publishes each one to the APK.audio MQTT bus; the runner presents an adapter
panel per controller the kernel answers for (`panels=["bluetooth"]`). It does
not talk to BlueZ or D-Bus, scan for peripherals, read GATT or take any command:
    APK.audio/System/Protocols/bluetooth/Device/<key>/<field>    (NOT retained,
                                                                  restated every sweep)
    APK.audio/System/Protocols/bluetooth/Scan/State              (retained)
    APK.audio/System/Protocols/bluetooth/Scan/Log
    APK.audio/System/Gui/Panels/bluetooth-<key>                  (retained while listed)

`<key>` is the D2 identity (guidelines D2, `identity.device_id_for`): the
controller's BD address, `bluetooth_AA_BB_CC_DD_EE_FF` as a topic level. The
kernel index `hciN` is a boot-order accident (plug a dongle in and hci0 may be
another controller), so it is a field (`adapter`), and the key only when the
kernel will not tell us the address.

`adapter` in config.ini ([bluetooth], APK_BT_ADAPTER over it) picks the
controllers: `*` (the default) or empty lists every hci* in sysfs; `hci0` or
`hci0,hci2` lists only those. `scan_interval_s` (APK_BT_SCAN_INTERVAL) paces it.

ON apk_plugin_runner (LOOSE-bluetooth-no-runtime): the Python twin of
apk-plugin-runner owns the plugin-level half — `bluetooth/config` and
`/status` retained, `incoming/state = unavailable` as the last will,
`incoming/telemetry`, the self test (`self_test` below), `incoming/api`, the
device panels at Gui/Panels/bluetooth-<key> (apk_plugin_panels), the
health file and the stall watchdog this agent's `tick()` arms. Runs in
apk-plugins-python:local (DISCOVERY.Engine/Docker/Dockerfile.python).

UNREACHABLE IS DEAD: controller fields are restated every sweep and never
retained, so a controller that leaves sysfs, a stop, AND a kill -9 all leave
nothing behind — the fields just stop arriving. A stop says
`Scan/State = idle`, and so does a death, through the last will: `scanning`
and `idle` are the scan-episode words (OS/Midi/scan/scan-episode.js), and the
death itself is the runner's `incoming/state = unavailable`. Retained
controller fields from an older build (or a killed one) are cleared on connect.
"""

import os
import sys
import time
import logging
import socket
import struct

logging.basicConfig(level=logging.INFO, format="%(asctime)s [%(levelname)s] %(message)s")
log = logging.getLogger("apkaudio-bluetooth")

HERE = os.path.dirname(os.path.abspath(__file__))
CONFIG_INI = os.path.join(HERE, "config.ini")

TOKEN = "bluetooth"
PLUGIN_CRATE = "apkaudio-bluetooth"
PLUGIN_VERSION = "0.2.0"
# How often the agent state is restated (the Rust template's restate_s).
RESTATE_S = 30
# Every field one controller owns.
ADAPTER_FIELDS = ("name", "model", "adapter", "address", "status", "device_class", "last_online")
# What a controller is, as the panel's `${model}`.
MODEL = "HCI Controller"



def adapter_filter(value):
    """`adapter` as a set of controller names, or None for "all".

    `*` or empty means every hci* sysfs lists; otherwise a comma-separated list.
    """
    names = {n.strip() for n in (value or "").split(",") if n.strip()}
    return None if not names or "*" in names else names


def _load_runner():
    """`apk_plugin_runner`, the Python twin of apk-plugin-runner (LOOSE-bluetooth-no-runtime).

    FROM PYTHONPATH (apk-plugins-python:local sets it) or APK_PLUGIN_RUNNER_PATH
    (the bench, CI) — never a path climbed out of this repository into
    DISCOVERY.Engine's (audit 2026-10-30): cloned alone, that path is not there,
    and a fallback that names another repo's layout is a coupling nobody sees.
    REQUIRED: the runner publishes the config, the will, the self test and
    incoming/api, and a plugin without them is not a plugin.
    """
    path = os.environ.get("APK_PLUGIN_RUNNER_PATH")
    if path and os.path.isdir(path) and path not in sys.path:
        sys.path.insert(0, path)
    import apk_plugin_runner
    return apk_plugin_runner


runner = _load_runner()


def _load_contracts():
    """`apkaudio_contracts` (contracts/python): from PYTHONPATH
    (apk-plugins-python:local) or APK_CONTRACTS_PYTHON_PATH — the same rule as
    the runner, no climb through the checkout."""
    path = os.environ.get("APK_CONTRACTS_PYTHON_PATH")
    if path and os.path.isdir(path) and path not in sys.path:
        sys.path.insert(0, path)
    from apkaudio_contracts import identity, segments
    return identity, segments


identity, segments = _load_contracts()


def _read(path):
    with open(path, encoding="utf-8") as handle:
        return handle.read()


# THE TOPIC ROOTS FROM THE RUNNER (audit 2026-10-30): `module_topic` reads the
# `topic` key of this plugin's own config.ini (none here, so the runner's
# default `APK.audio/System/Protocols/bluetooth`) — the same root the runner
# publishes `config` / `status` / `incoming/*` under, never a second spelling.
TOPIC_ROOT = runner.module_topic(runner.ini_to_json(_read(CONFIG_INI)), TOKEN)
TOPIC_DEVICE = f"{TOPIC_ROOT}/Device"
TOPIC_SCAN_STATE = f"{TOPIC_ROOT}/Scan/State"
TOPIC_SCAN_LOG = f"{TOPIC_ROOT}/Scan/Log"


def device_key(adapter, address):
    """The topic level one controller is filed under: the D2 identity.

    `identity.device_id_for("bluetooth", None, <BD address>)` as one legal
    level (`segments.sanitize_segment`, as PLUGIN.TRENDNET files its switches).
    With no address (the kernel never brought it up, or could not be asked)
    there is no identity to file it under, so the kernel index stands in.
    """
    if not address or address.upper() == NO_ADDRESS:
        return adapter
    return segments.sanitize_segment(identity.device_id_for(TOKEN, None, address))


def overlay_environment(config):
    """APK_BT_ADAPTER / APK_BT_SCAN_INTERVAL over `[bluetooth]`, when set and not blank.

    Laid over BEFORE the runner publishes, so `bluetooth/config` and
    incoming/api say what this process scans with, not what the file said.
    """
    section = config.setdefault(TOKEN, {})
    for variable, key in (("APK_BT_ADAPTER", "adapter"), ("APK_BT_SCAN_INTERVAL", "scan_interval_s")):
        value = (os.environ.get(variable) or "").strip()
        if value:
            section[key] = value
    return config


def settings(config):
    """(wanted, scan_interval_s) from `[bluetooth]`; a missing or bad key is named."""
    section = config.get(TOKEN, {})
    if "adapter" not in section:
        raise ValueError("config.ini declares no adapter")
    try:
        interval = int(section.get("scan_interval_s", ""))
    except ValueError:
        raise ValueError(f"scan_interval_s = {section.get('scan_interval_s')!r} is not whole seconds")
    if interval <= 0:
        raise ValueError("scan_interval_s must be at least 1 — 0 would sweep in a busy loop")
    expire = section.get("panels_expire_after_s", "").strip()
    if expire and expire.lstrip("-").isdigit() and 0 < int(expire) <= interval:
        raise ValueError(f"panels_expire_after_s = {expire} is not longer than scan_interval_s = {interval}:"
                         " every panel would expire between two sweeps")
    return adapter_filter(section["adapter"]), interval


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
# The runner does it (`panels=["bluetooth"]` in `main`, apk_plugin_panels, the
# twin of apk-plugin-runner's panels.rs): it reads gui/manifest.json +
# gui/bluetooth/bluetooth.json, watches Device/<key>/… and keeps a panel
# RETAINED at Gui/Panels/bluetooth-<key> for each controller. This agent only
# publishes the leaves; `last_online` says which controllers stand:
#   up       -> `-1` (presence::ONLINE_NOW: the kernel answers and it is usable)
#   down     -> not said: the kernel answers for it, so its panel stays and
#               `status` says `down`
#   unknown  -> `` (empty): HCIGETDEVINFO could not be asked, so nothing is
#               verified and the runner empties its panel
# A controller that leaves sysfs falls silent and its panel goes after
# `panels_expire_after_s` (config.ini); one an earlier process left goes after
# the runner's adopt grace.
ONLINE_NOW = "-1"


def run_sysfs_scan(mqtt_host, mqtt_port):
    """The agent: restate every wanted controller every scan_interval_s, for ever.

    Its own session — the runner's carries `incoming/state`'s will, answers
    the self test and keeps the panels — whose last will is
    `Scan/State = idle`; `idle` on a clean stop is the runner's stop hook. Ticks every
    sweep, so a wedged sweep is a stall the runner exits on, not a container
    that reads healthy and scans nothing.
    """
    wanted, interval = settings(runner.config())
    log.info(f"Detected Bluetooth adapters in sysfs: {discover_sysfs_adapters(wanted)}")

    def on_connect(client, userdata, flags, rc, *rest):
        # `scanning` on every connect, after the will a reconnect re-arms.
        client.publish(TOPIC_SCAN_STATE, "scanning", qos=1, retain=True)
        say_listening(client)
        client.publish(TOPIC_SCAN_LOG, f"Bluetooth controller sweep active, every {interval}s")
        # Controller fields are never retained now; anything retained under
        # Device/ is left by an older build or a killed one. The broker replays
        # it to this subscription and on_message clears it.
        client.subscribe(f"{TOPIC_DEVICE}/+/+", qos=1)

    def on_message(client, userdata, message):
        if is_stale_retained(message):
            log.info(f"clearing stale retained {message.topic}")
            client.publish(message.topic, b"", qos=1, retain=True)

    def say_listening(client):
        # The agent state every plugin reports, over the runner's will
        # (`unavailable`) a previous death left retained, and over the
        # `under_test` a self-test release leaves until the agent says again.
        for topic, text, retain in runner.agent_state_publications(
                TOKEN, "listening", f"sysfs sweep of Bluetooth controllers every {interval}s"):
            client.publish(topic, text, qos=1, retain=retain)

    client = runner.agent_client(TOKEN, "scan")
    # A process that dies cannot say it stopped: the broker says it for it.
    # `idle`, the scan-episode word — not `error`, which is no state word
    # (contracts/tokens/state.json); the death is `incoming/state = unavailable`.
    client.will_set(TOPIC_SCAN_STATE, "idle", qos=1, retain=True)
    client.on_connect = on_connect
    client.on_message = on_message
    runner.start_agent_client(client)

    def say_stopped():
        # Controller fields were never retained, so they simply stop arriving;
        # only the retained state needs saying.
        client.publish(TOPIC_SCAN_STATE, "idle", qos=1, retain=True).wait_for_publish(timeout=1.5)
        client.disconnect()
    runner.at_stop(say_stopped)

    restated = time.monotonic()
    while True:
        sweep(client, wanted)
        runner.tick()
        if time.monotonic() - restated >= RESTATE_S:
            say_listening(client)
            restated = time.monotonic()
        time.sleep(interval)


def self_test(depth_word):
    """The self test every plugin answers on `outgoing/selftest_run`."""
    def run(depth):
        report = runner.Report(TOKEN, depth)
        report.record(runner.Check.of(
            "config_ini_parses", "self", "adapter and scan_interval_s read from [bluetooth]",
            lambda: settings(runner.ini_to_json(_read(CONFIG_INI)))))
        report.record(runner.Check.of(
            "adapter_filter_reads_a_list", "self", "`*` is every controller, ` hci0, hci1 ` two",
            lambda: _expect(adapter_filter("*") is None and adapter_filter(" hci0, hci1 ") == {"hci0", "hci1"})))
        # struct hci_dev_info for an UP controller at AA:BB:CC:DD:EE:FF.
        frame = bytes(10) + bytes([0xFF, 0xEE, 0xDD, 0xCC, 0xBB, 0xAA]) + struct.pack("<I", 1) + bytes(72)
        report.record(runner.Check.of(
            "hci_dev_info_decodes", "self", "address reversed out of bdaddr_t, HCI_UP read off flags",
            lambda: _expect(parse_dev_info(frame) == ("AA:BB:CC:DD:EE:FF", True))))
        report.record(runner.Check.of(
            "panel_template_binds", "self", "gui/bluetooth/bluetooth.json parses as the runner's template",
            lambda: _expect(panel_template().family == TOKEN)))
        base = "/sys/class/bluetooth"
        if os.path.isdir(base):
            found = discover_sysfs_adapters(None, base)
            report.record(runner.Check.pass_(
                "sysfs_lists_controllers", "device",
                ", ".join(f"{a['adapter']} {adapter_status(a['up'])}" for a in found)
                or "no hci* — no controller on this host"))
        else:
            report.record(runner.Check.skipped("sysfs_lists_controllers", "device",
                                               f"{base} does not exist on this host"))
        return report
    return runner.run_as_json(TOKEN, depth_word, run)


def _expect(condition):
    if not condition:
        raise AssertionError("not as expected")


def panel_template():
    """gui/ parsed by the runner's own rule (apk_plugin_panels.parse_template)."""
    import apk_plugin_panels
    gui = os.path.join(HERE, "gui")
    return apk_plugin_panels.parse_template(
        TOKEN, _read(os.path.join(gui, "manifest.json")), _read(os.path.join(gui, TOKEN, f"{TOKEN}.json")))


def main():
    runner.main(token=TOKEN, config_ini=CONFIG_INI, self_test=self_test, run=[run_sysfs_scan],
                plugin_crate=PLUGIN_CRATE, plugin_version=PLUGIN_VERSION,
                config_overlay=overlay_environment, panels=[TOKEN])


def is_stale_retained(message):
    """A retained, non-empty controller field: left by an older build or a kill."""
    return (bool(message.retain) and bool(message.payload)
            and message.topic.startswith(f"{TOPIC_DEVICE}/"))


def sweep(client, wanted=None):
    """Restate every wanted controller sysfs lists now (unretained).

    A controller that leaves sysfs is simply not restated: there is nothing
    retained to clear, and the runner's panel book lets its panel expire.
    Returns the set of kernel indexes published.
    """
    adapters = discover_sysfs_adapters(wanted)
    if client:
        for ad in adapters:
            adapter = ad["adapter"]
            key = device_key(adapter, ad["address"])
            # Presence FIRST, so the runner's panel book knows whether the
            # controller stands before any other leaf would present its panel.
            # Only a controller seen up is online at this instant (presence's
            # `-1`); one the kernel could not be asked about is unverified, and
            # the empty `last_online` keeps it panel-less (see the adapter view).
            if ad["up"]:
                client.publish(f"{TOPIC_DEVICE}/{key}/last_online", ONLINE_NOW)
            elif ad["up"] is None:
                client.publish(f"{TOPIC_DEVICE}/{key}/last_online", "")
            client.publish(f"{TOPIC_DEVICE}/{key}/model", MODEL)
            client.publish(f"{TOPIC_DEVICE}/{key}/name", f"Bluetooth Host Controller ({adapter})")
            # The kernel index is a fact about this boot, not the identity.
            client.publish(f"{TOPIC_DEVICE}/{key}/adapter", adapter)
            # Unknown is left out, never published empty: an empty payload
            # on the bus reads as "cleared", and an all-zero one as an identity.
            if ad["address"]:
                client.publish(f"{TOPIC_DEVICE}/{key}/address", ad["address"])
            # up/down is the kernel's HCI_UP flag, not presence in sysfs: a
            # controller that never finished initialising is listed but DOWN.
            client.publish(f"{TOPIC_DEVICE}/{key}/status", adapter_status(ad["up"]))
            client.publish(f"{TOPIC_DEVICE}/{key}/device_class", MODEL)
    return {ad["adapter"] for ad in adapters}

if __name__ == "__main__":
    main()
