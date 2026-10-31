// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! `apk-bluetooth` — this host's Bluetooth radios and everything they hear, as
//! its own container (`Plugin-BLUETOOTH`). The runner connects with a last
//! will, publishes config.ini and `incoming/api` retained, answers
//! `outgoing/selftest_run`, keeps the health file and stops cleanly on
//! SIGTERM; `panels = [bluetooth]`: every controller presents its own panel,
//! retained at `APK.audio/System/Gui/Panels/bluetooth-<key>` (`device_depth: 1`).

apk_plugin_runner::main!(token = "bluetooth", lib = apkaudio_bluetooth, run = [run_bluetooth_agent], panels = [bluetooth]);
