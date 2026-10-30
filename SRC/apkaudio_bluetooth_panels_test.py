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


if __name__ == "__main__":
    unittest.main()
