"""The adapter view and the controller identity: python3 apkaudio_bluetooth_panels_test.py

The panels are the runner's (apk_plugin_panels, `panels=["bluetooth"]`), so
these tests drive the runner's own Book with this plugin's gui/ template and
the leaves `sweep` publishes — what the running plugin does, end to end.
"""
import json
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import apkaudio_bluetooth as bt  # noqa: E402
import apk_plugin_panels  # noqa: E402  (on sys.path through bt's _load_runner)

ROOT = "APK.audio/System/Gui/Panels"
KEY = "bluetooth_AA_BB_CC_DD_EE_FF"
BASE = f"APK.audio/System/Protocols/bluetooth/Device/{KEY}"


class Client:
    def __init__(self):
        self.sent = []

    def publish(self, topic, payload, **kw):
        self.sent.append((topic, payload))


def swept(adapters):
    """The leaves one sweep publishes for these sysfs adapters."""
    real = bt.discover_sysfs_adapters
    bt.discover_sysfs_adapters = lambda wanted=None: adapters
    try:
        client = Client()
        bt.sweep(client)
        return client.sent
    finally:
        bt.discover_sysfs_adapters = real


def book():
    return apk_plugin_panels.Book(bt.TOKEN, [bt.panel_template()], 30.0)


def feed(b, sent, now=0.0):
    out = []
    for topic, payload in sent:
        out.extend(b.observe(topic, payload, now))
    return out


UP = {"adapter": "hci0", "address": "AA:BB:CC:DD:EE:FF", "up": True}


class AdapterPanel(unittest.TestCase):
    """RP-15: the runner presents the panel; the plugin only publishes leaves."""

    def test_main_registers_the_template_with_the_runner(self):
        with open(bt.__file__, encoding="utf-8") as f:
            source = f.read()
        self.assertIn("panels=[TOKEN]", source)
        self.assertNotIn("Gui/Panels\"", source)
        self.assertFalse(hasattr(bt, "Panels"))

    def test_an_up_controller_presents_its_panel_bound_to_its_fields(self):
        out = feed(book(), swept([UP]))
        self.assertEqual([t for t, _ in out][-1], f"{ROOT}/bluetooth-{KEY}")
        doc = json.loads(out[-1][1])
        self.assertEqual(doc["source"], "plugin:bluetooth")
        self.assertEqual(doc["placements"][0]["at"], "Device_Consoles")
        content = doc["placements"][0]["frames"][0]["content"]
        fields = content["Bluetooth_Adapter"]["blocks"]["Adapter"]["fields"]
        self.assertEqual(fields["status"]["topic"], f"{BASE}/status")
        self.assertNotIn("${", json.dumps(content))

    def test_a_down_controller_keeps_a_panel_and_an_unknown_one_has_none(self):
        down = feed(book(), swept([dict(UP, up=False)]))
        self.assertTrue(down and down[-1][1])
        unknown = feed(book(), swept([dict(UP, up=None)]))
        self.assertFalse([p for _, p in unknown if p])

    def test_a_controller_that_falls_silent_is_emptied_after_the_configured_expiry(self):
        b = book()
        feed(b, swept([UP]), now=0.0)
        self.assertEqual(b.expire(10.0), [])
        self.assertEqual(b.expire(31.0), [(f"{ROOT}/bluetooth-{KEY}", "")])

    def test_config_declares_an_expiry_longer_than_a_sweep(self):
        config = bt.runner.ini_to_json(bt._read(bt.CONFIG_INI))
        self.assertEqual(apk_plugin_panels.expire_after_from_config(config, bt.TOKEN), 30.0)
        with self.assertRaises(ValueError):
            bt.settings({"bluetooth": {"adapter": "*", "scan_interval_s": "60", "panels_expire_after_s": "30"}})


class Identity(unittest.TestCase):
    """PP-07: a controller is keyed by the D2 identity, never by hciN alone."""

    def test_the_key_is_the_contract_device_id_of_the_bd_address(self):
        from apkaudio_contracts.identity import device_id_for
        from apkaudio_contracts.segments import sanitize_segment
        key = bt.device_key("hci0", "AA:BB:CC:DD:EE:FF")
        self.assertEqual(key, sanitize_segment(device_id_for("bluetooth", None, "AA:BB:CC:DD:EE:FF")))
        self.assertEqual(key, KEY)

    def test_the_kernel_index_stands_in_only_without_an_address(self):
        self.assertEqual(bt.device_key("hci1", ""), "hci1")
        self.assertEqual(bt.device_key("hci1", "00:00:00:00:00:00"), "hci1")

    def test_a_sweep_files_fields_under_the_identity_and_names_the_index(self):
        sent = swept([UP])
        self.assertIn((f"{BASE}/adapter", "hci0"), sent)
        self.assertIn((f"{BASE}/address", "AA:BB:CC:DD:EE:FF"), sent)
        self.assertIn((f"{BASE}/last_online", "-1"), sent)
        self.assertFalse(any("/Device/hci0/" in t for t, _ in sent))


class Addresses(unittest.TestCase):
    """The device-field addresses: `{module_topic}/Device/<key>/<field>`, nothing else."""

    def test_the_roots_are_the_runner_s_module_topic(self):
        config = bt.runner.ini_to_json(bt._read(bt.CONFIG_INI))
        self.assertEqual(bt.TOPIC_ROOT, bt.runner.module_topic(config, bt.TOKEN))
        self.assertEqual(bt.TOPIC_ROOT, "APK.audio/System/Protocols/bluetooth")
        self.assertEqual(bt.TOPIC_SCAN_STATE, f"{bt.TOPIC_ROOT}/Scan/State")

    def test_every_leaf_a_sweep_says_is_a_declared_field_under_its_key(self):
        sent = swept([UP, {"adapter": "hci1", "address": "", "up": None}])
        self.assertTrue(sent)
        for topic, _ in sent:
            head, key, field = topic.rsplit("/", 2)
            self.assertEqual(head, bt.TOPIC_DEVICE, topic)
            self.assertIn(key, (KEY, "hci1"), topic)
            self.assertIn(field, bt.ADAPTER_FIELDS, topic)

    def test_no_path_climbs_into_another_repository(self):
        with open(bt.__file__, encoding="utf-8") as f:
            source = f.read()
        self.assertNotIn('"DISCOVERY.Engine", "SRC"', source)
        self.assertNotIn('os.path.join(HERE, ".."', source)
        self.assertNotIn("_parents(", source)


class StateWords(unittest.TestCase):
    """CC-02: Scan/State says only the scan-episode words, `scanning` / `idle`."""

    def test_no_will_or_publish_says_error(self):
        with open(bt.__file__, encoding="utf-8") as f:
            source = f.read()
        self.assertNotIn('"error"', source)
        self.assertIn('will_set(TOPIC_SCAN_STATE, "idle"', source)


if __name__ == "__main__":
    unittest.main()
