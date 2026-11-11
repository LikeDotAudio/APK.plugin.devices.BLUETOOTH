// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! `apk-bluetooth-list` — what the plugin would publish, printed and done: the
//! controllers' leaves and every peer BlueZ holds with an RSSI. No broker, no
//! discovery started (it lists what an already-running scan has heard).
//! `--self-test` prints the device-depth self test instead.

use std::time::Instant;

use apkaudio_bluetooth::{Heard, SYSFS, bluez, controller_leaves, hci, peer_leaves, peer_views};

fn main() {
    if std::env::args().any(|a| a == "--self-test") {
        println!("{}", apkaudio_bluetooth::self_test::self_test_json("device"));
        return;
    }
    let settings = match apkaudio_bluetooth::Settings::load() {
        Ok(s) => s,
        Err(why) => {
            eprintln!("🛑 {why}");
            std::process::exit(2);
        }
    };
    if let Err(why) = apkaudio_bluetooth::companies::install(settings.company_ids_file.as_deref()) {
        eprintln!("⚠️  company_ids_file: {why}");
    }
    if let Err(why) = apkaudio_bluetooth::uuids::install(settings.uuids_file.as_deref()) {
        eprintln!("⚠️  uuids_file: {why}");
    }
    let controllers = hci::controllers(settings.adapter.as_deref(), SYSFS);
    let snap = match bluez::Bluez::connect().and_then(|b| b.snapshot()) {
        Ok(s) => Some(s),
        Err(why) => {
            eprintln!("⚠️  BlueZ: {why}");
            None
        }
    };
    let now = Instant::now();
    let mut heard = Heard::default();
    let none = Default::default();
    heard.update(snap.as_ref().map(|s| s.peers.as_slice()).unwrap_or_default(), &none, now);
    let views = peer_views(snap.as_ref(), &none, &heard, &controllers, now, settings.peer_expire);
    let mut out = serde_json::Map::new();
    for c in &controllers {
        let adapter = snap.as_ref().and_then(|s| s.adapters.iter().find(|a| a.adapter == c.adapter));
        let heard_here = views.iter().filter(|v| v.adapter == c.adapter).count();
        for (topic, payload) in controller_leaves(c, adapter, None, heard_here, &[]) {
            out.insert(topic, payload.into());
        }
    }
    for v in &views {
        for (topic, payload) in peer_leaves(v) {
            out.insert(topic, payload.into());
        }
    }
    println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
}
