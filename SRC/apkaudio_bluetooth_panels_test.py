"""The adapter view (LOOSE-device-panel-gaps): python3 apkaudio_bluetooth_panels_test.py"""
import json
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import apkaudio_bluetooth as bt  # noqa: E402

ROOT = "APK.audio/System/Gui/Panels"


class AdapterPanel(unittest.TestCase):
    def setUp(self):
        self.template = bt.load_panel_template()

    def test_the_template_lands_in_device_consoles_bound_to_the_controller(self):
        self.assertEqual(self.template[0], "Device_Consoles")
        doc = bt.panel_document(self.template, "hci0")
        self.assertEqual(doc["source"], "plugin:bluetooth")
        content = doc["placements"][0]["frames"][0]["content"]
        fields = content["Bluetooth_Adapter"]["blocks"]["Adapter"]["fields"]
        self.assertEqual(fields["status"]["topic"], "APK.audio/System/Protocols/bluetooth/Device/hci0/status")
        self.assertNotIn("${", json.dumps(content))

    def test_only_changes_are_sent_and_a_gone_controller_is_emptied(self):
        panels = bt.Panels(self.template)
        first = panels.reconcile(["hci0"])
        self.assertEqual([t for t, _ in first], [f"{ROOT}/bluetooth-hci0"])
        self.assertTrue(first[0][1])
        self.assertEqual(panels.reconcile(["hci0"]), [])
        self.assertEqual(panels.reconcile([]), [(f"{ROOT}/bluetooth-hci0", "")])

    def test_a_panel_an_earlier_process_left_is_emptied_and_others_are_not(self):
        panels = bt.Panels(self.template)
        panels.read_back(f"{ROOT}/bluetooth-hci7", json.dumps({"source": "plugin:bluetooth"}))
        panels.read_back(f"{ROOT}/chromecast-x", json.dumps({"source": "plugin:chromecast"}))
        out = panels.reconcile(["hci0"])
        self.assertIn((f"{ROOT}/bluetooth-hci7", ""), out)
        self.assertFalse(any("chromecast" in t for t, _ in out))

    def test_no_template_means_no_panel_and_no_crash(self):
        self.assertIsNone(bt.load_panel_template(gui_dir="/nonexistent"))
        self.assertEqual(bt.Panels(None).reconcile(["hci0"]), [])

    def test_stop_empties_every_held_panel(self):
        panels = bt.Panels(self.template)
        panels.reconcile(["hci0", "hci1"])
        self.assertEqual(sorted(panels.clear_all()),
                         [(f"{ROOT}/bluetooth-hci0", ""), (f"{ROOT}/bluetooth-hci1", "")])


class Identity(unittest.TestCase):
    """PP-07: a controller is keyed by the D2 identity, never by hciN alone."""

    def test_the_key_is_the_contract_device_id_of_the_bd_address(self):
        from apkaudio_contracts.identity import device_id_for
        from apkaudio_contracts.segments import sanitize_segment
        key = bt.device_key("hci0", "AA:BB:CC:DD:EE:FF")
        self.assertEqual(key, sanitize_segment(device_id_for("bluetooth", None, "AA:BB:CC:DD:EE:FF")))
        self.assertEqual(key, "bluetooth_AA_BB_CC_DD_EE_FF")

    def test_the_kernel_index_stands_in_only_without_an_address(self):
        self.assertEqual(bt.device_key("hci1", ""), "hci1")
        self.assertEqual(bt.device_key("hci1", "00:00:00:00:00:00"), "hci1")

    def test_a_sweep_files_fields_under_the_identity_and_names_the_index(self):
        sent = []

        class Client:
            def publish(self, topic, payload, **kw):
                sent.append((topic, payload))

        real = bt.discover_sysfs_adapters
        bt.discover_sysfs_adapters = lambda wanted=None: [
            {"adapter": "hci0", "address": "AA:BB:CC:DD:EE:FF", "up": True}]
        try:
            bt.sweep(Client(), None, bt.Panels(bt.load_panel_template()))
        finally:
            bt.discover_sysfs_adapters = real
        base = "APK.audio/System/Protocols/bluetooth/Device/bluetooth_AA_BB_CC_DD_EE_FF"
        self.assertIn((f"{base}/adapter", "hci0"), sent)
        self.assertIn((f"{base}/address", "AA:BB:CC:DD:EE:FF"), sent)
        self.assertIn(f"{ROOT}/bluetooth-bluetooth_AA_BB_CC_DD_EE_FF", [t for t, _ in sent])
        self.assertFalse(any("/Device/hci0/" in t for t, _ in sent))

    def test_the_panel_binds_to_the_identity_key(self):
        doc = bt.panel_document(bt.load_panel_template(), "hci0", "bluetooth_AA_BB_CC_DD_EE_FF")
        content = doc["placements"][0]["frames"][0]["content"]
        fields = content["Bluetooth_Adapter"]["blocks"]["Adapter"]["fields"]
        self.assertTrue(fields["status"]["topic"].endswith("/Device/bluetooth_AA_BB_CC_DD_EE_FF/status"))


class StateWords(unittest.TestCase):
    """CC-02: Scan/State says only the scan-episode words, `scanning` / `idle`."""

    def test_no_will_or_publish_says_error(self):
        with open(bt.__file__, encoding="utf-8") as f:
            source = f.read()
        self.assertNotIn('"error"', source)
        self.assertIn('will_set(TOPIC_SCAN_STATE, "idle"', source)


if __name__ == "__main__":
    unittest.main()
