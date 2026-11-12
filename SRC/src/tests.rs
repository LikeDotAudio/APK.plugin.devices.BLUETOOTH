// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! Unit tests for the crate root (`lib.rs`) and its controller, peer and agent modules.

use super::*;
use std::collections::BTreeMap;

/// The manifest the binary compiles in parses, declares the loopback port
/// and lists every key of config.ini's [bluetooth] as read (ROAD-3478).
#[test]
fn the_compiled_in_manifest_parses_and_reads_every_config_key() {
    let manifest = apkaudio_contracts::embedded_manifest!().expect("agent.toml parses");
    assert_eq!(manifest.name, "bluetooth");
    assert_eq!(manifest.telemetry_port, 8195);
    let config = apk_plugin_runner::ini_to_json(include_str!("../config.ini"));
    let keys: Vec<&str> = config["bluetooth"].as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(manifest.unread_config_keys(keys), Some(0), "a [bluetooth] key nothing reads");
}

/// ROAD-3437: the id a peer is said gone under is the id it was seen under,
/// whichever adapter heard it, or presence would keep it online for ever.
#[test]
fn a_peer_is_gone_under_the_id_it_was_seen_under() {
    let view = |adapter: &str| PeerView {
        address: "AA:BB:CC:DD:EE:FF".into(),
        adapter: adapter.into(),
        bluez: None,
        raw: None,
        last_seen: 0,
        online_since: 0,
        oui_vendor: None,
    };
    let seen = peer_sighting(&view("hci0")).device_id();
    assert_eq!(seen, peer_sighting(&view("hci1")).device_id());
    assert_eq!(seen, peer_gone_id("AA:BB:CC:DD:EE:FF"));
    assert_eq!(peer_sighting(&view("hci0")).protocol, "bluetooth");
}
/// ROAD-3437 step 3: a controller's and a peer's record extra is their
/// private leaves verbatim, keyed by the segment they are filed under;
/// a controller is said gone under the id it was sighted under; nothing
/// in a peer's record moves with its RSSI.
#[test]
fn the_record_extras_are_the_leaves_verbatim() {
    let v = |l: &[(String, String)], k: &str| l.iter().find(|(t, _)| t.ends_with(&format!("/{k}"))).map(|(_, v)| v.clone());
    let c = hci::Controller {
        info: Some(hci::DevInfo { bus: "USB", err_rx: 1, err_tx: 2, ..Default::default() }),
        ..hci::Controller { adapter: "hci0".into(), address: "AA:BB:CC:DD:EE:FF".into(), up: Some(true), info: None }
    };
    let a = bluez::Adapter { adapter: "hci0".into(), alias: "bench".into(), powered: Some(true), discovering: Some(false), ..Default::default() };
    let cl = controller_leaves(&c, Some(&a), None, 3, &[]);
    let s = controller_sighting(&c, &cl);
    let x = s.extra.as_ref().and_then(|e| e.bluetooth_controller.clone()).expect("bluetoothController");
    assert_eq!(x.key, "bluetooth_AA_BB_CC_DD_EE_FF");
    assert_eq!(cl[0].0, format!("Device/{}/last_online", x.key));
    for (got, k) in [
        (&x.adapter, "adapter"), (&x.name, "name"), (&x.address, "address"), (&x.status, "status"), (&x.powered, "powered"),
        (&x.discovering, "discovering"), (&x.bus, "bus"), (&x.bluez, "bluez"), (&x.errors, "errors"),
    ] {
        assert_eq!(got, &v(&cl, k), "bluetoothController.{k}");
    }
    assert_eq!((x.name.as_deref(), x.powered.as_deref(), x.errors.as_deref()), (Some("bench (hci0)"), Some("true"), Some("1/2")));
    assert_eq!((s.device_class.as_str(), s.model.as_str()), ("Bluetooth Controller", MODEL));
    assert_eq!(s.device_id(), peer_gone_id("AA:BB:CC:DD:EE:FF"), "gone names the id the controller was sighted under");
    // More peers heard is not a new record.
    assert_eq!(serde_json::to_value(&controller_sighting(&c, &controller_leaves(&c, Some(&a), None, 9, &[])).extra).unwrap(), serde_json::to_value(&s.extra).unwrap());

    let mut b = peer(Some(-60), Some(true));
    b.name = "Keys".into();
    b.address_type = "public".into();
    b.icon = "input-keyboard".into();
    b.paired = Some(true);
    b.manufacturer = vec![(0x004c, vec![1, 2])];
    let view = PeerView { address: b.address.clone(), adapter: "hci0".into(), bluez: Some(b.clone()), raw: None, last_seen: 5, online_since: 1, oui_vendor: None };
    let pl = peer_leaves(&view);
    let ps = peer_sighting(&view);
    let y = ps.extra.clone().and_then(|e| e.bluetooth_peer).expect("bluetoothPeer");
    assert_eq!(y.key, "bluetooth_11_22_33_44_55_66");
    assert!(pl[0].0.starts_with(&format!("Peer/{}/", y.key)));
    for (got, k) in [
        (&y.name, "name"), (&y.address, "address"), (&y.address_type, "address_type"), (&y.icon, "icon"),
        (&y.paired, "paired"), (&y.connected, "connected"), (&y.source, "source"), (&y.adapter, "adapter"),
    ] {
        assert_eq!(got, &v(&pl, k), "bluetoothPeer.{k}");
    }
    assert_eq!((y.source.as_deref(), y.connected.as_deref(), y.manufacturer.as_deref()), (Some("bluez"), Some("true"), Some("Apple, Inc. (0x004c)")));
    // The SIG registry names the company: a leaf of its own and the record's make.
    assert_eq!((v(&pl, "company_id").as_deref(), v(&pl, "company").as_deref()), (Some("0x004c"), Some("Apple, Inc.")));
    assert_eq!((ps.make.as_str(), ps.model.as_str()), ("Apple, Inc.", "Keys"));
    // ROAD-3461: rotated manufacturer data from the same company is not a
    // new record (the raw map stays on the Peer/… leaf).
    let mut rotated = b.clone();
    rotated.manufacturer = vec![(0x004c, vec![9, 9, 9])];
    let rs = peer_sighting(&PeerView { bluez: Some(rotated), ..view.clone() });
    assert_eq!(serde_json::to_value(&rs.extra).unwrap(), serde_json::to_value(&ps.extra).unwrap());
    let mut louder = b;
    louder.rssi = Some(-41);
    let later = peer_sighting(&PeerView { bluez: Some(louder), last_seen: 9, online_since: 1, ..view });
    assert_eq!((serde_json::to_value(&later.extra).unwrap(), later.notes.clone(), later.model.clone()), (serde_json::to_value(&ps.extra).unwrap(), ps.notes.clone(), ps.model.clone()));
}

use apk_plugin_runner::panels;

const KEY: &str = "bluetooth_AA_BB_CC_DD_EE_FF";
const ROOT: &str = "APK.audio/System/Gui/Panels";

fn base() -> String {
    format!("{}/Device/{KEY}", topic_root())
}

fn up() -> hci::Controller {
    hci::Controller { adapter: "hci0".into(), address: "AA:BB:CC:DD:EE:FF".into(), up: Some(true), info: None }
}

fn swept(c: &hci::Controller) -> Vec<(String, String)> {
    controller_leaves(c, None, None, 0, &[]).into_iter().map(|(t, p)| (format!("{}/{t}", topic_root()), p)).collect()
}

fn template() -> panels::Template {
    panels::parse_template(
        TOKEN,
        include_str!("../gui/manifest.json"),
        include_str!("../gui/bluetooth/bluetooth.json"),
    )
    .expect("gui/ parses as the runner's template")
}

fn book() -> panels::Book {
    panels::Book::new(TOKEN, vec![template()], panels::expire_after_from_config(&apk_plugin_runner::ini_to_json(CONFIG_INI), TOKEN))
}

fn feed(b: &mut panels::Book, sent: &[(String, String)], now: Instant) -> Vec<(String, String)> {
    sent.iter().flat_map(|(t, p)| b.observe(t, p, now)).collect()
}

#[test]
fn the_compiled_in_config_parses() {
    let s = Settings::from_ini(CONFIG_INI).unwrap();
    assert_eq!(s.adapter, None);
    assert_eq!(s.scan_interval, Duration::from_secs(5));
    assert!(s.discover && s.raw_monitor);
}

#[test]
fn the_environment_is_laid_over_the_file() {
    let s = Settings::from_ini_with(CONFIG_INI, |v| match v {
        "APK_BT_ADAPTER" => Some("hci1, hci2".into()),
        "APK_BT_SCAN_INTERVAL" => Some("7".into()),
        _ => None,
    })
    .unwrap();
    assert_eq!(s.adapter, Some(vec!["hci1".to_string(), "hci2".to_string()]));
    assert_eq!(s.scan_interval, Duration::from_secs(7));
    let blank = Settings::from_ini_with(CONFIG_INI, |_| Some("  ".into())).unwrap();
    assert_eq!(blank.scan_interval, Duration::from_secs(5));
}

#[test]
fn a_missing_or_wrong_tunable_is_named_not_guessed() {
    assert!(Settings::from_ini("[bluetooth]\n").unwrap_err().contains("adapter"));
    let bad = CONFIG_INI.replace("scan_interval_s = 5", "scan_interval_s = soon");
    assert!(Settings::from_ini(&bad).unwrap_err().contains("scan_interval_s"));
    let zero = CONFIG_INI.replace("scan_interval_s = 5", "scan_interval_s = 0");
    assert!(Settings::from_ini(&zero).is_err());
    let short = CONFIG_INI.replace("scan_interval_s = 5", "scan_interval_s = 60");
    assert!(Settings::from_ini(&short).unwrap_err().contains("panels_expire_after_s"));
    let switch = CONFIG_INI.replace("discover = on", "discover = maybe");
    assert!(Settings::from_ini(&switch).unwrap_err().contains("discover"));
}

#[test]
fn the_key_is_the_contract_device_id_of_the_bd_address() {
    assert_eq!(device_key("hci0", "AA:BB:CC:DD:EE:FF"), KEY);
    assert_eq!(device_key("hci1", ""), "hci1");
    assert_eq!(device_key("hci1", "00:00:00:00:00:00"), "hci1");
}

#[test]
fn a_sweep_files_fields_under_the_identity_and_names_the_index() {
    let sent = swept(&up());
    assert_eq!(sent[0], (format!("{}/last_online", base()), "-1".to_string()));
    assert!(sent.contains(&(format!("{}/adapter", base()), "hci0".into())));
    assert!(sent.contains(&(format!("{}/address", base()), "AA:BB:CC:DD:EE:FF".into())));
    assert!(sent.contains(&(format!("{}/bluez", base()), "absent".into())));
    assert!(!sent.iter().any(|(t, _)| t.contains("/Device/hci0/")));
}

#[test]
fn an_up_controller_presents_its_panel_bound_to_its_fields() {
    let out = feed(&mut book(), &swept(&up()), Instant::now());
    let (topic, payload) = out.last().expect("a panel");
    assert_eq!(topic, &format!("{ROOT}/bluetooth-{KEY}"));
    let doc: Value = serde_json::from_str(payload).unwrap();
    assert_eq!(doc["source"], "plugin:bluetooth");
    assert_eq!(doc["placements"][0]["at"], "Device_Consoles");
    let content = &doc["placements"][0]["frames"][0]["content"];
    let fields = &content["Bluetooth_Adapter"]["blocks"]["Adapter"]["fields"];
    assert_eq!(fields["status"]["topic"], format!("{}/status", base()));
    assert_eq!(fields["powered"]["topic"], format!("{}/powered", base()));
    assert!(!content.to_string().contains("${"));
}

#[test]
fn a_down_controller_keeps_a_panel_and_an_unknown_one_has_none() {
    let down = feed(&mut book(), &swept(&hci::Controller { up: Some(false), ..up() }), Instant::now());
    assert!(down.last().is_some_and(|(_, p)| !p.is_empty()));
    let unknown = feed(&mut book(), &swept(&hci::Controller { up: None, ..up() }), Instant::now());
    assert!(unknown.iter().all(|(_, p)| p.is_empty()));
}

#[test]
fn a_controller_that_falls_silent_is_emptied_after_the_configured_expiry() {
    let mut b = book();
    let t0 = Instant::now();
    feed(&mut b, &swept(&up()), t0);
    assert!(b.expire(t0 + Duration::from_secs(10)).is_empty());
    assert_eq!(b.expire(t0 + Duration::from_secs(31)), vec![(format!("{ROOT}/bluetooth-{KEY}"), String::new())]);
}

#[test]
fn peers_present_no_panel() {
    let v = PeerView { address: "AA:BB:CC:DD:EE:FF".into(), adapter: "hci0".into(), ..Default::default() };
    let sent: Vec<_> = peer_leaves(&v).into_iter().map(|(t, p)| (format!("{}/{t}", topic_root()), p)).collect();
    assert!(feed(&mut book(), &sent, Instant::now()).is_empty());
    assert!(sent.iter().all(|(t, _)| t.contains(&format!("/Peer/{KEY}/"))));
}

/// ROAD-3634: the wedge is power-cycled once, after the configured wait,
/// never while discovering or while anything is connected.
#[test]
fn a_stuck_adapter_is_power_cycled_once_and_only_when_nothing_is_connected() {
    let t0 = Instant::now();
    let after = Settings::from_ini(CONFIG_INI).unwrap().discovery_unstick;
    assert_eq!(after, Duration::from_secs(60));
    let at = |s: u64| t0 + Duration::from_secs(s);
    assert!(!unstick_due(t0, at(59), after, Some(false), false, false), "not before the wait");
    assert!(unstick_due(t0, at(60), after, Some(false), false, false));
    assert!(unstick_due(t0, at(60), after, None, false, false));
    assert!(!unstick_due(t0, at(600), after, Some(true), false, false), "discovering is not stuck");
    assert!(!unstick_due(t0, at(600), after, Some(false), true, false), "a connected peer is never dropped");
    assert!(!unstick_due(t0, at(600), after, Some(false), false, true), "once per episode");
    assert!(!unstick_due(t0, at(600), Duration::ZERO, Some(false), false, false), "0 = never");
    assert!(is_in_progress("org.bluez.Error.InProgress: Operation already in progress"));
    assert!(!is_in_progress("org.bluez.Error.NotReady"));
}

/// ROAD-3663 / ROAD-3636: a Fitbit-shaped peer carries its services named,
/// in its leaves and on its record; an Apple peer its Continuity types; a
/// public address its OUI's maker, a random one never.
#[test]
fn a_peer_says_what_it_offers_and_who_made_it() {
    let fitbit = bluez::Peer {
        address: "5A:A6:53:81:89:A2".into(),
        address_type: "random".into(),
        name: "Charge 6".into(),
        uuids: vec!["0000180d-0000-1000-8000-00805f9b34fb".into(), "0000fd62-0000-1000-8000-00805f9b34fb".into()],
        ..Default::default()
    };
    let v = PeerView { address: fitbit.address.clone(), adapter: "hci0".into(), bluez: Some(fitbit), oui_vendor: Some("Nobody".into()), ..Default::default() };
    let leaves = peer_leaves(&v);
    assert_eq!(leaf(&leaves, "services").as_deref(), Some("0x180d Heart Rate · 0xfd62 Google LLC"));
    assert_eq!(leaf(&leaves, "oui_vendor"), None, "a random address has no OUI");
    let rec = serde_json::to_value(peer_sighting(&v).record(0).unwrap()).unwrap();
    // The field rides the record when the contracts carry it (the monorepo's).
    let services = &rec["extra"]["bluetoothPeer"]["services"];
    assert!(services.is_null() || services == "0x180d Heart Rate · 0xfd62 Google LLC");

    let apple = bluez::Peer {
        address: "B0:F2:F6:00:00:01".into(),
        address_type: "public".into(),
        manufacturer: vec![(0x004c, vec![0x10, 0x02, 0x1b, 0x04])],
        service_data: vec![("0000fe2c-0000-1000-8000-00805f9b34fb".into(), vec![1, 2, 3])],
        ..Default::default()
    };
    let v = PeerView { address: apple.address.clone(), adapter: "hci0".into(), bluez: Some(apple), oui_vendor: Some("Samsung Electronics Co.,Ltd".into()), ..Default::default() };
    let leaves = peer_leaves(&v);
    assert_eq!(leaf(&leaves, "apple_continuity").as_deref(), Some("Nearby Info (0x10)"));
    assert_eq!(leaf(&leaves, "fast_pair").as_deref(), Some("model 0x010203"));
    assert_eq!(leaf(&leaves, "oui_vendor").as_deref(), Some("Samsung Electronics Co.,Ltd"));
    assert_eq!(leaf(&leaves, "company").as_deref(), Some("Apple, Inc."));
    let raw_only = PeerView { address: "B0:F2:F6:00:00:02".into(), adapter: "hci0".into(), oui_vendor: Some("Samsung".into()),
        raw: Some(hci::RawAdv { adapter: "hci0".into(), address: "B0:F2:F6:00:00:02".into(), address_type: "public", rssi: -70, event_type: 0,
            data: "05030d1862fd".into(), count: 1, seen: Instant::now() }), ..Default::default() };
    let r = peer_sighting(&raw_only).record(0).unwrap();
    assert_eq!(r.make, "Samsung", "no company id: the OUI's maker of a public address");
    assert_eq!(leaf(&peer_leaves(&raw_only), "services").as_deref(), Some("0x180d Heart Rate · 0xfd62 Google LLC"));
}

fn peer(rssi: Option<i16>, connected: Option<bool>) -> bluez::Peer {
    bluez::Peer {
        path: "/org/bluez/hci0/dev_11_22_33_44_55_66".into(),
        adapter: "hci0".into(),
        address: "11:22:33:44:55:66".into(),
        rssi,
        connected,
        ..Default::default()
    }
}

#[test]
fn a_cached_bluez_object_is_not_a_sighting() {
    let mut heard = Heard::default();
    let t0 = Instant::now();
    let none = BTreeMap::new();
    heard.update(&[peer(None, Some(false))], &none, t0);
    assert!(heard.fresh("11:22:33:44:55:66", t0, Duration::from_secs(60)).is_none());
    heard.update(&[peer(Some(-70), None)], &none, t0);
    assert!(heard.fresh("11:22:33:44:55:66", t0, Duration::from_secs(60)).is_some());
    // The same RSSI a minute later is a stale cache, not a sighting.
    let t1 = t0 + Duration::from_secs(61);
    heard.update(&[peer(Some(-70), None)], &none, t1);
    assert!(heard.fresh("11:22:33:44:55:66", t1, Duration::from_secs(60)).is_none());
    heard.update(&[peer(Some(-70), Some(true))], &none, t1);
    assert!(heard.fresh("11:22:33:44:55:66", t1, Duration::from_secs(60)).is_some());
}

#[test]
fn a_raw_only_peer_is_published_with_its_report() {
    let now = Instant::now();
    let mut adv = BTreeMap::new();
    adv.insert(
        "11:22:33:44:55:66".to_string(),
        hci::RawAdv {
            adapter: "hci0".into(),
            address: "11:22:33:44:55:66".into(),
            address_type: "random",
            rssi: -55,
            event_type: 0,
            data: "020106".into(),
            count: 3,
            seen: now,
        },
    );
    let mut heard = Heard::default();
    heard.update(&[], &adv, now);
    let views = peer_views(None, &adv, &heard, &[up()], now, Duration::from_secs(60));
    assert_eq!(views.len(), 1);
    let leaves = peer_leaves(&views[0]);
    let get = |f: &str| leaves.iter().find(|(t, _)| t.ends_with(&format!("/{f}"))).map(|(_, p)| p.as_str());
    assert_eq!(get("source"), Some("raw"));
    assert_eq!(get("raw_adv"), Some("020106"));
    assert_eq!(get("address_type"), Some("random"));
    // A controller the filter left out hears nothing.
    let other = hci::Controller { adapter: "hci9".into(), ..up() };
    assert!(peer_views(None, &adv, &heard, &[other], now, Duration::from_secs(60)).is_empty());
}

#[test]
fn only_retained_non_empty_device_and_peer_fields_are_stale() {
    let r = topic_root();
    assert!(is_stale_retained(&r, &format!("{r}/Device/x/name"), true, b"a"));
    assert!(is_stale_retained(&r, &format!("{r}/Peer/x/rssi"), true, b"-1"));
    assert!(!is_stale_retained(&r, &format!("{r}/Peer/x/rssi"), false, b"-1"));
    assert!(!is_stale_retained(&r, &format!("{r}/Peer/x/rssi"), true, b""));
    assert!(!is_stale_retained(&r, &format!("{r}/Scan/State"), true, b"idle"));
}
