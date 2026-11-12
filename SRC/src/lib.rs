// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! apkaudio-bluetooth — this host's Bluetooth radios and everything they can
//! hear, on the bus. Was `apkaudio_bluetooth.py` on the Python runner; the
//! controller contract it published is kept leaf for leaf.
//!
//! ```text
//! APK.audio/System/Protocols/bluetooth/
//!   Scan/State                 retained   scanning | idle (idle is also the last will)
//!   Scan/Log                   —          one line on each connect
//!   Device/<key>/<field>       —          one per controller, restated every sweep
//!   Peer/<key>/<field>         —          one per peer heard within peer_expire_s
//!   outgoing/command           —          the verbs (src/command.rs)
//!   incoming/reply             —          their answers
//! APK.audio/System/Gui/Panels/bluetooth-<key>   the runner's adapter panel
//! ```
//!
//! THREE SOURCES, ANY OF WHICH MAY BE MISSING. The kernel (sysfs +
//! HCIGETDEVINFO, src/hci.rs) is always asked and decides which controllers
//! exist. BlueZ (src/bluez.rs, the host system bus) adds each controller's
//! state and the peers it has heard, and holds a discovery session open. The
//! HCI monitor channel (CAP_NET_RAW) adds per-controller frame counts and the
//! last raw advertising report of every LE peer — including ones BlueZ
//! filters out. `incoming/detail` says which of the three this process has.
//!
//! UNREACHABLE IS DEAD. Nothing under Device/ or Peer/ is retained: a
//! controller that leaves sysfs, a peer not heard for `peer_expire_s`, a stop
//! and a kill -9 all leave nothing behind — the fields stop arriving. BlueZ
//! keeps device objects long after the device left (every bond, forever), so
//! an object alone is not a sighting: a peer is heard when its RSSI moves, it
//! is connected, or the monitor caught one of its advertisements.
//! Retained fields an older build left are cleared on connect.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use apkaudio_contracts::device_publish::Sighting;
use apkaudio_contracts::device_record::{DeviceRecordExtra, DeviceRecordExtraBluetoothController, DeviceRecordExtraBluetoothPeer};
use apkaudio_contracts::presence::{ONLINE_NOW, Presence};
use rumqttc::{Event, LastWill, Packet, QoS};
use serde_json::{Value, json};

pub mod adverts;
pub mod bluez;
pub mod command;
pub mod companies;
pub mod hci;
pub mod refresh;
pub mod self_test;
pub mod uuids;

/// The compiled-in config.ini — a self test and the agent read the same text.
pub const CONFIG_INI: &str = include_str!("../config.ini");
/// The bus token, the `{proto}` in `APK.audio/System/Protocols/{proto}`.
pub const TOKEN: &str = "bluetooth";
/// What a controller is, as the panel's `${model}`.
pub const MODEL: &str = "HCI Controller";
/// What a peer is, as its `model` when BlueZ gives no icon.
pub const PEER_MODEL: &str = "Bluetooth Peer";
/// Where the kernel lists controllers. `/sys` is the host's in any container.
pub const SYSFS: &str = "/sys/class/bluetooth";
/// How often the agent state is restated (the template's restate_s).
const RESTATE: Duration = Duration::from_secs(30);

/// Every tunable this agent reads, from `[bluetooth]` with the environment over it.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// `None` = every hci*.
    pub adapter: Option<Vec<String>>,
    pub scan_interval: Duration,
    pub discover: bool,
    pub peer_expire: Duration,
    pub raw_monitor: bool,
    /// A company-id TSV laid over the compiled-in SIG registry (src/companies.rs); `None` = the seed only.
    pub company_ids_file: Option<String>,
    /// A 16-bit UUID TSV laid over the compiled-in one (src/uuids.rs); `None` = the seed only.
    pub uuids_file: Option<String>,
    /// The SIG Assigned Numbers base URL the two files are refreshed from (src/refresh.rs).
    pub registry_source: String,
    /// How old a refreshed file may get; zero = never refresh.
    pub registry_refresh: Duration,
    /// How long BlueZ may refuse StartDiscovery with InProgress, not
    /// discovering and nothing connected, before the adapter is power-cycled
    /// once (ROAD-3634); zero = never.
    pub discovery_unstick: Duration,
}

fn switch(key: &str, value: &str) -> Result<bool, String> {
    match value {
        "on" | "true" | "yes" | "1" => Ok(true),
        "off" | "false" | "no" | "0" => Ok(false),
        other => Err(format!("{key} = {other} is not on/off")),
    }
}

fn seconds(key: &str, value: Option<&String>) -> Result<u64, String> {
    let value = value.ok_or_else(|| format!("config.ini declares no {key}"))?;
    value.parse::<u64>().map_err(|_| format!("{key} = {value} is not whole seconds"))
}

impl Settings {
    /// Parse `[bluetooth]`, then lay `env("APK_BT_ADAPTER")` and
    /// `env("APK_BT_SCAN_INTERVAL")` over it when set and not blank. A missing
    /// or malformed key is named rather than a value guessed.
    pub fn from_ini_with(text: &str, env: impl Fn(&str) -> Option<String>) -> Result<Settings, String> {
        let config = apk_plugin_runner::ini_to_json(text);
        let section = config.get(TOKEN).and_then(Value::as_object).ok_or("config.ini has no [bluetooth]")?;
        let mut keys: HashMap<String, String> =
            section.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string()))).collect();
        for (variable, key) in [("APK_BT_ADAPTER", "adapter"), ("APK_BT_SCAN_INTERVAL", "scan_interval_s")] {
            if let Some(value) = env(variable).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) {
                keys.insert(key.to_string(), value);
            }
        }
        let adapter = keys.get("adapter").ok_or("config.ini declares no adapter")?;
        let interval = seconds("scan_interval_s", keys.get("scan_interval_s"))?;
        if interval == 0 {
            return Err("scan_interval_s must be at least 1 — 0 would sweep in a busy loop".into());
        }
        if let Some(expire) = keys.get("panels_expire_after_s").and_then(|e| e.parse::<u64>().ok())
            && expire > 0
            && expire <= interval
        {
            return Err(format!(
                "panels_expire_after_s = {expire} is not longer than scan_interval_s = {interval}: every panel would expire between two sweeps"
            ));
        }
        let peer_expire = seconds("peer_expire_s", keys.get("peer_expire_s"))?;
        if peer_expire <= interval {
            return Err(format!("peer_expire_s = {peer_expire} is not longer than scan_interval_s = {interval}"));
        }
        Ok(Settings {
            adapter: hci::adapter_filter(adapter),
            scan_interval: Duration::from_secs(interval),
            discover: switch("discover", keys.get("discover").ok_or("config.ini declares no discover")?)?,
            peer_expire: Duration::from_secs(peer_expire),
            raw_monitor: switch("raw_monitor", keys.get("raw_monitor").ok_or("config.ini declares no raw_monitor")?)?,
            company_ids_file: keys.get("company_ids_file").map(|p| p.trim().to_string()).filter(|p| !p.is_empty()),
            uuids_file: keys.get("uuids_file").map(|p| p.trim().to_string()).filter(|p| !p.is_empty()),
            registry_source: keys.get("registry_source").map(|p| p.trim().to_string()).unwrap_or_default(),
            registry_refresh: Duration::from_secs(86400 * seconds("registry_refresh_days", keys.get("registry_refresh_days"))?),
            discovery_unstick: Duration::from_secs(seconds("discovery_unstick_s", keys.get("discovery_unstick_s"))?),
        })
    }

    pub fn from_ini(text: &str) -> Result<Settings, String> {
        Self::from_ini_with(text, |_| None)
    }

    /// What the running agent uses: the compiled-in file (or APK_PLUGIN_CONFIG,
    /// as the runner reads it) with the environment laid over.
    pub fn load() -> Result<Settings, String> {
        let text = std::env::var("APK_PLUGIN_CONFIG")
            .ok()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_else(|| CONFIG_INI.to_string());
        Self::from_ini_with(&text, |v| std::env::var(v).ok())
    }
}

/// `APK.audio/System/Protocols/bluetooth` — the runner's own module topic.
pub fn topic_root() -> String {
    apk_plugin_runner::module_topic(&apk_plugin_runner::ini_to_json(CONFIG_INI), TOKEN)
}

/// The topic level a controller or a peer is filed under: the D2 identity of
/// its BD address (`bluetooth_AA_BB_CC_DD_EE_FF`). With no address there is no
/// identity, so the kernel index stands in (controllers only).
pub fn device_key(adapter: &str, address: &str) -> String {
    if address.is_empty() || address.eq_ignore_ascii_case(hci::NO_ADDRESS) {
        return adapter.to_string();
    }
    apkaudio_contracts::topics::sanitize_segment(&apkaudio_contracts::identity::device_id_for(
        TOKEN,
        None,
        Some(address),
        None,
        None,
    ))
}

fn yes(b: bool) -> String {
    if b { "true" } else { "false" }.to_string()
}

fn hex(raw: &[u8]) -> String {
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

/// One controller's leaves, relative to the module root, presence FIRST so
/// the runner's panel book knows whether the controller stands before any
/// other leaf would present its panel:
///   up      → `last_online = -1`
///   down    → not said: the kernel answers for it, so its panel stays and `status` says `down`
///   unknown → `last_online = ""`: nothing verified, the runner empties its panel
pub fn controller_leaves(
    c: &hci::Controller,
    adapter: Option<&bluez::Adapter>,
    tally: Option<&hci::Tally>,
    peers_heard: usize,
    bonds: &[String],
) -> Vec<(String, String)> {
    let key = device_key(&c.adapter, &c.address);
    let mut out: Vec<(String, String)> = Vec::new();
    let mut put = |field: &str, value: String| out.push((format!("Device/{key}/{field}"), value));
    match c.up {
        Some(true) => put("last_online", ONLINE_NOW.to_string()),
        None => put("last_online", String::new()),
        Some(false) => {}
    }
    put("model", MODEL.to_string());
    let alias = adapter.map(|a| a.alias.as_str()).filter(|a| !a.is_empty());
    put(
        "name",
        match alias {
            Some(alias) => format!("{alias} ({})", c.adapter),
            None => format!("Bluetooth Host Controller ({})", c.adapter),
        },
    );
    // The kernel index is a fact about this boot, not the identity.
    put("adapter", c.adapter.clone());
    // Unknown is left out, never published empty: an empty payload reads as
    // "cleared", and an all-zero one as an identity.
    if !c.address.is_empty() {
        put("address", c.address.clone());
    }
    put("status", hci::status_word(c.up).to_string());
    put("device_class", MODEL.to_string());
    if let Some(info) = &c.info {
        put("bus", info.bus.to_string());
        put("errors", format!("{}/{}", info.err_rx, info.err_tx));
        for (field, value) in [
            ("err_rx", info.err_rx),
            ("err_tx", info.err_tx),
            ("cmd_tx", info.cmd_tx),
            ("evt_rx", info.evt_rx),
            ("acl_tx", info.acl_tx),
            ("acl_rx", info.acl_rx),
            ("sco_tx", info.sco_tx),
            ("sco_rx", info.sco_rx),
            ("byte_rx", info.byte_rx),
            ("byte_tx", info.byte_tx),
        ] {
            put(field, value.to_string());
        }
        put("acl_mtu", info.acl_mtu.to_string());
        put("sco_mtu", info.sco_mtu.to_string());
    }
    put("bluez", if adapter.is_some() { "present" } else { "absent" }.to_string());
    if let Some(a) = adapter {
        for (field, value) in [
            ("powered", a.powered),
            ("discovering", a.discovering),
            ("discoverable", a.discoverable),
            ("pairable", a.pairable),
        ] {
            if let Some(v) = value {
                put(field, yes(v));
            }
        }
        if !a.alias.is_empty() {
            put("alias", a.alias.clone());
        }
        if !a.name.is_empty() {
            put("bluez_name", a.name.clone());
        }
        if !a.address_type.is_empty() {
            put("address_type", a.address_type.clone());
        }
        if let Some(class) = a.class {
            put("class", format!("0x{class:06x}"));
        }
        put("uuids", json!(a.uuids).to_string());
        put("paired", json!(bonds).to_string());
    }
    put("peers", peers_heard.to_string());
    if let Some(t) = tally {
        put("raw_commands", t.commands.to_string());
        put("raw_events", t.events.to_string());
        put("raw_acl", t.acl.to_string());
        put("raw_sco", t.sco.to_string());
        put("raw_iso", t.iso.to_string());
        put("raw_adv_reports", t.adv_reports.to_string());
    }
    out
}

/// A peer as this sweep knows it: BlueZ's object, the monitor's report, or both.
#[derive(Debug, Clone, Default)]
pub struct PeerView {
    pub address: String,
    pub adapter: String,
    pub bluez: Option<bluez::Peer>,
    pub raw: Option<hci::RawAdv>,
    /// Unix seconds it was last heard.
    pub last_seen: u64,
    /// Unix seconds it arrived in this spell (presence's `online_since`).
    pub online_since: u64,
    /// The OUI's maker (LIB.MAC_LOOKUP) — a public address only: a random
    /// address's first three bytes are nobody's block (ROAD-3636).
    pub oui_vendor: Option<String>,
}

/// Is this a public (IEEE-assigned) BD address, as BlueZ or the monitor says?
pub fn is_public(p: &PeerView) -> bool {
    let t = p.bluez.as_ref().map(|b| b.address_type.as_str()).filter(|t| !t.is_empty()).or(p.raw.as_ref().map(|r| r.address_type));
    t == Some("public")
}

/// Every 16-bit UUID the peer advertises: BlueZ's UUIDs on the Bluetooth
/// Base, its service-data keys, and the raw report's UUID lists and service
/// data (ROAD-3663). Ascending, once each.
pub fn advertised_uuids(p: &PeerView) -> Vec<u16> {
    let mut ids = std::collections::BTreeSet::new();
    if let Some(b) = &p.bluez {
        ids.extend(b.uuids.iter().filter_map(|u| uuids::short(u)));
        ids.extend(b.service_data.iter().filter_map(|(u, _)| uuids::short(u)));
    }
    if let Some(r) = &p.raw {
        ids.extend(uuids::from_adv(&uuids::unhex(&r.data)));
    }
    ids.into_iter().collect()
}

/// What a peer's maker-specific bytes say in a published format (src/adverts.rs).
fn decoded_leaves(p: &PeerView) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let Some(b) = &p.bluez else { return out };
    if let Some((_, d)) = b.manufacturer.iter().find(|(id, _)| *id == adverts::APPLE) {
        if let Some(v) = adverts::apple_continuity(d) {
            out.push(("apple_continuity", v));
        }
        if let Some(v) = adverts::ibeacon(d) {
            out.push(("ibeacon", v));
        }
    }
    if let Some((_, d)) = b.service_data.iter().find(|(u, _)| uuids::short(u) == Some(adverts::FAST_PAIR)) {
        out.push(("fast_pair", adverts::fast_pair(d)));
    }
    out
}

/// The value of the leaf named `leaf` (the last topic segment) in a leaf
/// list — so a record's extra carries exactly what the private leaf says.
fn leaf(leaves: &[(String, String)], leaf: &str) -> Option<String> {
    leaves.iter().find(|(t, _)| t.rsplit('/').next() == Some(leaf)).map(|(_, v)| v.clone())
}

/// The topic segment a leaf list is filed under (`{Device|Peer}/{key}/{field}`).
fn filed_under(leaves: &[(String, String)]) -> String {
    leaves.first().and_then(|(t, _)| t.rsplit('/').nth(1)).unwrap_or_default().to_string()
}

/// A controller as the runner's presence (ROAD-3437 step 3): identity is its
/// BD address carried as the serial (the kernel index when it has none),
/// `extra.bluetoothController` its leaves verbatim — `leaves` are
/// [`controller_leaves`] for it this sweep. The frame counters and `peers`
/// are left out so the record does not tick every sweep.
pub fn controller_sighting(c: &hci::Controller, leaves: &[(String, String)]) -> Sighting {
    let get = |k: &str| leaf(leaves, k);
    let extra = DeviceRecordExtraBluetoothController {
        key: filed_under(leaves),
        adapter: get("adapter"),
        name: get("name"),
        address: get("address"),
        status: get("status"),
        powered: get("powered"),
        discovering: get("discovering"),
        bus: get("bus"),
        bluez: get("bluez"),
        errors: get("errors"),
    };
    let address = if c.address.is_empty() || c.address.eq_ignore_ascii_case(hci::NO_ADDRESS) { c.adapter.as_str() } else { c.address.as_str() };
    let serial = if address == c.adapter { "" } else { address };
    Sighting::new(TOKEN, address)
        .class("Bluetooth Controller")
        .made_by("", &get("model").unwrap_or_default())
        .serial(serial)
        .extra(DeviceRecordExtra { bluetooth_controller: Some(extra), ..Default::default() })
}

/// A heard peer as the runner's presence (contracts/DISCOVERY-LIFECYCLE.md):
/// identity is its BD address, carried as the serial so the D2 id never moves
/// with the adapter. The engine learns of the peer here, not from `Peer/…`:
/// `extra.bluetoothPeer` is its leaves verbatim (rssi, tx_power and the raw
/// report left out — they move every sweep). Notes and model carry no RSSI.
pub fn peer_sighting(p: &PeerView) -> Sighting {
    let leaves = peer_leaves(p);
    let get = |k: &str| leaf(&leaves, k);
    // The company id only: the raw manufacturer data rotates on many
    // peers (Apple Continuity every few minutes), and in the record it
    // would republish /record on every change (ROAD-3461). The raw map
    // stays on the plugin's own Peer/…/manufacturer leaf.
    // Said as `Apple, Inc. (0x004c)` — the SIG registry's name with the
    // id beside it (src/companies.rs); the bare id when the registry has
    // no such company.
    let manufacturer = p.bluez.as_ref().and_then(|b| b.manufacturer.first()).map(|(id, _)| companies::label(*id));
    let extra = peer_extra(&[
        ("key", Some(filed_under(&leaves))),
        ("name", get("name")),
        ("address", get("address")),
        ("addressType", get("address_type")),
        ("icon", get("icon")),
        ("manufacturer", manufacturer),
        ("paired", get("paired")),
        ("connected", get("connected")),
        ("source", get("source")),
        ("adapter", get("adapter")),
        // ROAD-3663: what it advertises it offers, named.
        ("services", get("services")),
    ]);
    let mut s = Sighting::new("bluetooth", &p.address)
        .class("Bluetooth peer")
        .serial(&p.address)
        .notes(&format!("heard on {}", p.adapter))
        .extra(DeviceRecordExtra { bluetooth_peer: extra, ..Default::default() });
    // The SIG company the advertisement names, else the OUI's maker of a
    // public address (ROAD-3636). Neither is guessed for a random address.
    let make = get("company").or_else(|| get("oui_vendor")).unwrap_or_default();
    let name = p.bluez.as_ref().map(|b| if b.alias.is_empty() { b.name.clone() } else { b.alias.clone() }).unwrap_or_default();
    if !make.is_empty() || !name.is_empty() {
        s = s.made_by(&make, &name);
    }
    s
}

/// The record's `extra.bluetoothPeer` from its fields (contract names).
/// Built through JSON, not a struct literal, so the crate compiles against a
/// contracts release with or without a field (`services` arrived in the
/// monorepo's contracts after sdk-v2.3): a field the release does not know
/// is dropped, as any unknown key is.
fn peer_extra(fields: &[(&str, Option<String>)]) -> Option<DeviceRecordExtraBluetoothPeer> {
    let o: serde_json::Map<String, Value> =
        fields.iter().filter_map(|(k, v)| v.as_ref().map(|v| (k.to_string(), Value::String(v.clone())))).collect();
    serde_json::from_value(Value::Object(o)).ok()
}

/// The D2 id of a peer that is no longer heard, from its address alone.
pub fn peer_gone_id(address: &str) -> String {
    Sighting::new("bluetooth", "").serial(address).device_id()
}

/// One peer's leaves, relative to the module root. Only what is known is said.
pub fn peer_leaves(p: &PeerView) -> Vec<(String, String)> {
    let key = device_key(&p.adapter, &p.address);
    let mut out: Vec<(String, String)> = Vec::new();
    let mut put = |field: &str, value: String| out.push((format!("Peer/{key}/{field}"), value));
    put("last_online", ONLINE_NOW.to_string());
    put("online_since", p.online_since.to_string());
    put("last_seen", p.last_seen.to_string());
    put("address", p.address.clone());
    put("adapter", p.adapter.clone());
    put(
        "source",
        match (&p.bluez, &p.raw) {
            (Some(_), Some(_)) => "bluez+raw",
            (Some(_), None) => "bluez",
            _ => "raw",
        }
        .to_string(),
    );
    let mut model = PEER_MODEL.to_string();
    if let Some(b) = &p.bluez {
        let mut text = |field: &str, v: &str| {
            if !v.is_empty() {
                put(field, v.to_string());
            }
        };
        text("address_type", &b.address_type);
        text("name", &b.name);
        text("alias", &b.alias);
        text("icon", &b.icon);
        if !b.icon.is_empty() {
            model = b.icon.clone();
        }
        if let Some(v) = b.rssi {
            put("rssi", v.to_string());
        }
        if let Some(v) = b.tx_power {
            put("tx_power", v.to_string());
        }
        if let Some(v) = b.appearance {
            put("appearance", format!("0x{v:04x}"));
        }
        if let Some(v) = b.class {
            put("class", format!("0x{v:06x}"));
        }
        if !b.uuids.is_empty() {
            put("uuids", json!(b.uuids).to_string());
        }
        if let Some((company, _)) = b.manufacturer.first() {
            put("company_id", format!("0x{company:04x}"));
            if let Some(name) = companies::name(*company) {
                put("company", name);
            }
        }
        if !b.manufacturer.is_empty() {
            let m: BTreeMap<String, String> = b.manufacturer.iter().map(|(id, d)| (format!("0x{id:04x}"), hex(d))).collect();
            put("manufacturer", json!(m).to_string());
        }
        if !b.service_data.is_empty() {
            let s: BTreeMap<String, String> = b.service_data.iter().map(|(u, d)| (u.clone(), hex(d))).collect();
            put("service_data", json!(s).to_string());
        }
        for (field, value) in [
            ("paired", b.paired),
            ("bonded", b.bonded),
            ("trusted", b.trusted),
            ("connected", b.connected),
            ("blocked", b.blocked),
            ("services_resolved", b.services_resolved),
            ("legacy_pairing", b.legacy_pairing),
        ] {
            if let Some(v) = value {
                put(field, yes(v));
            }
        }
    }
    for (field, value) in decoded_leaves(p) {
        put(field, value);
    }
    let ids = advertised_uuids(p);
    if !ids.is_empty() {
        put("services", uuids::label(ids));
    }
    if let Some(v) = p.oui_vendor.as_ref().filter(|v| !v.is_empty() && is_public(p)) {
        put("oui_vendor", v.clone());
    }
    if let Some(r) = &p.raw {
        if p.bluez.is_none() {
            put("address_type", r.address_type.to_string());
        }
        put("raw_adv", r.data.clone());
        put("raw_rssi", r.rssi.to_string());
        put("raw_event_type", format!("0x{:04x}", r.event_type));
        put("raw_count", r.count.to_string());
    }
    put("model", model);
    put("device_class", PEER_MODEL.to_string());
    out
}

/// When each peer was last HEARD — not merely listed by BlueZ.
#[derive(Default)]
pub struct Heard {
    rssi: HashMap<String, Option<i16>>,
    seen: HashMap<String, Instant>,
}

impl Heard {
    /// Account one sweep. A BlueZ peer is heard when it is connected or its
    /// RSSI is new or moved; a raw report is heard when the monitor caught it.
    pub fn update(&mut self, peers: &[bluez::Peer], raw: &BTreeMap<String, hci::RawAdv>, now: Instant) {
        for p in peers {
            let before = self.rssi.insert(p.address.clone(), p.rssi);
            let moved = p.rssi.is_some() && before.flatten() != p.rssi;
            if p.connected == Some(true) || moved {
                self.seen.insert(p.address.clone(), now);
            }
        }
        for (address, r) in raw {
            let at = self.seen.entry(address.clone()).or_insert(r.seen);
            if r.seen > *at {
                *at = r.seen;
            }
        }
    }

    /// When `address` was last heard, if within `expire` of `now`.
    pub fn fresh(&self, address: &str, now: Instant, expire: Duration) -> Option<Instant> {
        self.seen.get(address).copied().filter(|t| now.saturating_duration_since(*t) <= expire)
    }

    /// Drop everything not heard within `expire`.
    pub fn prune(&mut self, now: Instant, expire: Duration) {
        self.seen.retain(|_, t| now.saturating_duration_since(*t) <= expire);
        let seen = &self.seen;
        self.rssi.retain(|a, r| r.is_some() || seen.contains_key(a));
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
}

/// The peers heard within `expire`, on the wanted controllers.
pub fn peer_views(
    snap: Option<&bluez::Snapshot>,
    raw: &BTreeMap<String, hci::RawAdv>,
    heard: &Heard,
    controllers: &[hci::Controller],
    now: Instant,
    expire: Duration,
) -> Vec<PeerView> {
    let wanted = |adapter: &str| controllers.iter().any(|c| c.adapter == adapter);
    let unix = unix_now();
    let mut views: BTreeMap<String, PeerView> = BTreeMap::new();
    for p in snap.map(|s| s.peers.as_slice()).unwrap_or_default() {
        if wanted(&p.adapter) && heard.fresh(&p.address, now, expire).is_some() {
            views.insert(
                p.address.clone(),
                PeerView { address: p.address.clone(), adapter: p.adapter.clone(), bluez: Some(p.clone()), ..Default::default() },
            );
        }
    }
    for (address, r) in raw {
        if wanted(&r.adapter) && now.saturating_duration_since(r.seen) <= expire {
            let v = views.entry(address.clone()).or_insert_with(|| PeerView {
                address: address.clone(),
                adapter: r.adapter.clone(),
                ..Default::default()
            });
            v.raw = Some(r.clone());
        }
    }
    for v in views.values_mut() {
        let at = heard.fresh(&v.address, now, expire).unwrap_or(now);
        v.last_seen = unix.saturating_sub(now.saturating_duration_since(at).as_secs());
    }
    views.into_values().collect()
}

/// ROAD-3634. BlueZ can wedge refusing every StartDiscovery with
/// `org.bluez.Error.InProgress` while the adapter says it is not discovering
/// (seen 2026-11-07 after the container was recreated mid-scan; even
/// `bluetoothctl scan on` failed). Power-cycling the adapter clears it. Due
/// when the refusal has lasted `after`, the adapter is still not discovering,
/// no peer on it is connected (a power cycle drops every link) and this
/// episode has not been cycled already — once, never in a loop.
pub fn unstick_due(since: Instant, now: Instant, after: Duration, discovering: Option<bool>, connected: bool, already: bool) -> bool {
    !after.is_zero() && !already && !connected && discovering != Some(true) && now.saturating_duration_since(since) >= after
}

/// Is a StartDiscovery refusal the wedge [`unstick_due`] is about?
pub fn is_in_progress(why: &str) -> bool {
    why.contains("org.bluez.Error.InProgress")
}

/// Is this a retained, non-empty field under Device/ or Peer/ — left by an
/// older build or a killed one?
pub fn is_stale_retained(root: &str, topic: &str, retained: bool, payload: &[u8]) -> bool {
    retained
        && !payload.is_empty()
        && (topic.starts_with(&format!("{root}/Device/")) || topic.starts_with(&format!("{root}/Peer/")))
}

/// The raw monitor: open it, feed the book, say how it went.
fn start_monitor(book: Arc<Mutex<hci::RawBook>>, state: Arc<Mutex<String>>) {
    std::thread::spawn(move || {
        let monitor = match hci::Monitor::open() {
            Ok(m) => m,
            Err(why) => {
                apk_plugin_runner::elog!(warn, "⚠️  [bluetooth] raw monitor off: {why}");
                *state.lock().unwrap_or_else(|e| e.into_inner()) = format!("off: {why}");
                return;
            }
        };
        *state.lock().unwrap_or_else(|e| e.into_inner()) = "on".into();
        let mut buf = vec![0u8; 65536];
        loop {
            match monitor.next(&mut buf) {
                Ok((op, index, len)) => {
                    // TRAFFIC, counted for the loopback telemetry (ROAD-3478):
                    // one frame off the kernel's HCI monitor channel.
                    apk_plugin_runner::loopback::packet_received();
                    book.lock().unwrap_or_else(|e| e.into_inner()).observe(op, index, &buf[..len], Instant::now())
                }
                Err(why) => {
                    *state.lock().unwrap_or_else(|e| e.into_inner()) = format!("stopped: {why}");
                    return;
                }
            }
        }
    });
}

/// (topic, payload, retain) — the agent-state publications, kept to replay on reconnect.
type Retained = (String, Vec<u8>, bool);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The agent: blocking, run on its own thread by the runner.
pub fn run_bluetooth_agent(mqtt_host: &str, mqtt_port: u16) {
    let settings = match Settings::load() {
        Ok(s) => s,
        Err(why) => {
            apk_plugin_runner::elog!(error, "🛑 [bluetooth] {why}");
            apk_plugin_runner::loopback::fatal(why);
            return;
        }
    };
    if let Err(why) = companies::install(settings.company_ids_file.as_deref()) {
        apk_plugin_runner::elog!(warn, "⚠️  [bluetooth] company_ids_file not read, the compiled-in SIG registry stands: {why}");
    }
    if let Err(why) = uuids::install(settings.uuids_file.as_deref()) {
        apk_plugin_runner::elog!(warn, "⚠️  [bluetooth] uuids_file not read, the compiled-in SIG UUIDs stand: {why}");
    }
    // ROAD-3635: the two registry files are refreshed by the plugin itself.
    let registry_status = Arc::new(Mutex::new(String::new()));
    refresh::start(
        settings.registry_source.clone(),
        settings.company_ids_file.clone(),
        settings.uuids_file.clone(),
        settings.registry_refresh,
        registry_status.clone(),
    );
    // ROAD-3636: the maker of a PUBLIC address's OUI. Non-blocking: a name
    // appears a sweep or two after the peer does (LIB.MAC_LOOKUP's budget).
    let vendors = apkaudio_maclookup::MacVendors::start();
    let root = topic_root();
    let scan_state = format!("{root}/Scan/State");
    let command_topic = format!("{root}/outgoing/command");
    let reply_topic = format!("{root}/incoming/reply");

    let raw = Arc::new(Mutex::new(hci::RawBook::default()));
    let monitor_state = Arc::new(Mutex::new(String::from("off (raw_monitor = off)")));
    if settings.raw_monitor {
        *lock(&monitor_state) = "opening".into();
        start_monitor(raw.clone(), monitor_state.clone());
    }

    let mut options = rumqttc::MqttOptions::new(format!("apkaudio-bluetooth-{}", std::process::id()), mqtt_host, mqtt_port);
    options.set_keep_alive(Duration::from_secs(30));
    // A process that dies cannot say it stopped: the broker says it for it.
    // `idle`, the scan-episode word; the death itself is the runner's
    // `incoming/state = unavailable`.
    options.set_last_will(LastWill::new(scan_state.clone(), "idle", QoS::AtLeastOnce, true));
    if let Some((username, password)) = apkaudio_contracts::broker_auth::credentials() {
        options.set_credentials(username, password);
    }
    let (client, mut connection) = rumqttc::Client::new(options, 1024);

    let bus: Arc<Mutex<Option<bluez::Bluez>>> = Arc::new(Mutex::new(None));
    let discovery = Arc::new(Mutex::new(command::Discovery::default()));
    let agent_state: Arc<Mutex<Vec<Retained>>> = Arc::new(Mutex::new(Vec::new()));

    {
        let client = client.clone();
        let root = root.clone();
        let scan_state = scan_state.clone();
        let bus = bus.clone();
        let discovery = discovery.clone();
        let agent_state = agent_state.clone();
        let interval = settings.scan_interval.as_secs();
        std::thread::spawn(move || {
            apkaudio_contracts::broker_backoff::drain(
                self_test::MODULE,
                connection.iter(),
                |e| matches!(e, rumqttc::ConnectionError::ConnectionRefused(_)),
                |event| match event {
                    Event::Incoming(Packet::ConnAck(_)) => {
                        // `scanning` on every connect, after the will a reconnect re-arms.
                        apk_plugin_runner::loopback::published(client.try_publish(scan_state.clone(), QoS::AtLeastOnce, true, "scanning").is_ok());
                        apk_plugin_runner::loopback::published(client.try_publish(
                            format!("{root}/Scan/Log"),
                            QoS::AtMostOnce,
                            false,
                            format!("Bluetooth sweep active, every {interval}s"),
                        ).is_ok());
                        for (topic, payload, retain) in lock(&agent_state).iter() {
                            apk_plugin_runner::loopback::published(client.try_publish(topic.clone(), QoS::AtLeastOnce, *retain, payload.clone()).is_ok());
                        }
                        // The broker replays anything retained under these;
                        // the handler below clears it.
                        let _ = client.try_subscribe(format!("{root}/Device/+/+"), QoS::AtLeastOnce);
                        let _ = client.try_subscribe(format!("{root}/Peer/+/+"), QoS::AtLeastOnce);
                        let _ = client.try_subscribe(command_topic.clone(), QoS::AtLeastOnce);
                    }
                    Event::Incoming(Packet::Publish(p)) => {
                        if is_stale_retained(&root, &p.topic, p.retain, &p.payload) {
                            eprintln!("🧹 [bluetooth] clearing stale retained {}", p.topic);
                            apk_plugin_runner::loopback::published(client.try_publish(p.topic.clone(), QoS::AtLeastOnce, true, Vec::<u8>::new()).is_ok());
                        } else if p.topic == command_topic && !p.retain {
                            let client = client.clone();
                            let reply_topic = reply_topic.clone();
                            let bus = bus.clone();
                            let discovery = discovery.clone();
                            // Its own thread: a pairing can take seconds and the
                            // event loop must keep draining.
                            std::thread::spawn(move || {
                                let answer = match command::parse(&p.payload) {
                                    Err(why) => command::reply(None, None, false, &why),
                                    Ok(cmd) => {
                                        let bz = lock(&bus).clone();
                                        match bz {
                                            None => command::reply(Some(&cmd), None, false, "BlueZ is not reachable on this host"),
                                            Some(bz) => match command::execute(&bz, &cmd, &discovery) {
                                                Ok((adapter, detail)) => command::reply(Some(&cmd), Some(&adapter), true, &detail),
                                                Err(why) => command::reply(Some(&cmd), None, false, &why),
                                            },
                                        }
                                    }
                                };
                                apk_plugin_runner::loopback::published(client.publish(reply_topic, QoS::AtLeastOnce, false, answer.to_string()).is_ok());
                            });
                        }
                    }
                    _ => {}
                },
            );
        });
    }

    {
        let client = client.clone();
        let bus = bus.clone();
        let discovery = discovery.clone();
        apk_plugin_runner::at_stop("bluetooth", move || {
            // Discovery this process opened is closed; fields were never
            // retained, so only the retained state needs saying.
            if let Some(bz) = lock(&bus).clone() {
                for path in lock(&discovery).started.drain() {
                    let _ = bz.stop_discovery(&path);
                }
            }
            apk_plugin_runner::loopback::published(client.publish(scan_state, QoS::AtLeastOnce, true, "idle").is_ok());
            std::thread::sleep(Duration::from_millis(300));
            let _ = client.disconnect();
        });
    }

    let mut heard = Heard::default();
    let mut controllers_known: HashSet<String> = HashSet::new();
    let mut presence = Presence::new();
    let mut said: Option<(String, Instant)> = None;
    let mut bluez_why = String::new();
    let mut discovery_errors: HashMap<String, String> = HashMap::new();
    // ROAD-3634: since when each adapter has refused with InProgress, which
    // were power-cycled this episode, and the last such cycle in words.
    let mut stuck_since: HashMap<String, Instant> = HashMap::new();
    let mut unstuck: HashSet<String> = HashSet::new();
    let mut unstick_note = String::new();
    loop {
        let now = Instant::now();
        let controllers = hci::controllers(settings.adapter.as_deref(), SYSFS);

        // BlueZ: (re)connect, then one snapshot. Either failing is "absent",
        // said once in the detail, retried every sweep.
        if lock(&bus).is_none() {
            match bluez::Bluez::connect() {
                Ok(bz) => *lock(&bus) = Some(bz),
                Err(why) => bluez_why = format!("no system bus: {why}"),
            }
        }
        let bz = lock(&bus).clone();
        let snap = match bz.as_ref().map(|b| b.snapshot()) {
            Some(Ok(s)) => {
                // TRAFFIC (ROAD-3478): BlueZ answered this sweep's snapshot.
                apk_plugin_runner::loopback::packet_received();
                bluez_why.clear();
                Some(s)
            }
            Some(Err(why)) => {
                bluez_why = format!("BlueZ: {why}");
                *lock(&bus) = None;
                None
            }
            None => None,
        };

        // Hold discovery open where it is wanted and the controller is powered.
        if let (Some(bz), Some(snap)) = (&bz, &snap) {
            let mut d = lock(&discovery);
            for a in snap.adapters.iter().filter(|a| controllers.iter().any(|c| c.adapter == a.adapter)) {
                if a.discovering == Some(true) {
                    stuck_since.remove(&a.adapter);
                    unstuck.remove(&a.adapter);
                }
                let want = d.wanted.get(&a.adapter).copied().unwrap_or(settings.discover);
                if want && a.powered == Some(true) && a.discovering != Some(true) {
                    match bz.start_discovery(&a.path) {
                        Ok(()) => {
                            d.started.insert(a.path.clone());
                            discovery_errors.remove(&a.adapter);
                            stuck_since.remove(&a.adapter);
                            unstuck.remove(&a.adapter);
                        }
                        Err(why) => {
                            if discovery_errors.get(&a.adapter) != Some(&why) {
                                apk_plugin_runner::elog!(warn, "⚠️  [bluetooth] {}: discovery not started: {why}", a.adapter);
                            }
                            if is_in_progress(&why) {
                                let since = *stuck_since.entry(a.adapter.clone()).or_insert(now);
                                let connected = snap.peers.iter().any(|p| p.adapter == a.adapter && p.connected == Some(true));
                                if unstick_due(since, now, settings.discovery_unstick, a.discovering, connected, unstuck.contains(&a.adapter)) {
                                    let off = bz.set_powered(&a.path, false);
                                    std::thread::sleep(Duration::from_secs(1));
                                    let on = bz.set_powered(&a.path, true);
                                    let waited = now.saturating_duration_since(since).as_secs();
                                    unstick_note = match (off, on) {
                                        (Ok(()), Ok(())) => format!(
                                            "{} power-cycled at unix {} after {waited}s of InProgress, nothing connected",
                                            a.adapter,
                                            unix_now()
                                        ),
                                        (off, on) => format!(
                                            "{} power cycle after {waited}s of InProgress failed: off {}, on {}",
                                            a.adapter,
                                            off.err().unwrap_or_else(|| "ok".into()),
                                            on.err().unwrap_or_else(|| "ok".into())
                                        ),
                                    };
                                    eprintln!("🔁 [bluetooth] {unstick_note}");
                                    d.started.remove(&a.path);
                                    unstuck.insert(a.adapter.clone());
                                }
                            } else {
                                stuck_since.remove(&a.adapter);
                            }
                            discovery_errors.insert(a.adapter.clone(), why);
                        }
                    }
                } else if !want && d.started.contains(&a.path) && a.discovering == Some(true) {
                    let _ = bz.stop_discovery(&a.path);
                    d.started.remove(&a.path);
                }
            }
        }

        let (tally, adv) = {
            let mut book = lock(&raw);
            book.prune(now, settings.peer_expire);
            (book.tally.clone(), book.adv.clone())
        };
        heard.update(snap.as_ref().map(|s| s.peers.as_slice()).unwrap_or_default(), &adv, now);
        heard.prune(now, settings.peer_expire);
        let mut views = peer_views(snap.as_ref(), &adv, &heard, &controllers, now, settings.peer_expire);
        for v in views.iter_mut().filter(|v| is_public(v)) {
            v.oui_vendor = vendors.vendor(&v.address);
        }
        let unix = unix_now();
        let live: Vec<String> = views.iter().map(|v| v.address.clone()).collect();
        for v in &mut views {
            v.online_since = presence.since(&v.address, unix);
        }
        let known: Vec<String> = snap.as_ref().map(|s| s.peers.iter().map(|p| p.address.clone()).collect()).unwrap_or_default();
        // The runner's presence (ROAD-3437): seen for every peer heard this
        // sweep, gone for one that stopped. No detail prefix: nothing under
        // Peer/ is retained here (UNREACHABLE IS DEAD, above).
        // A peer at one of this box's own controller addresses (hci1 hearing
        // hci0) would share the controller's id; the controller is the record.
        let own = |a: &str| controllers.iter().any(|c| c.address.eq_ignore_ascii_case(a));
        for v in views.iter().filter(|v| !own(&v.address)) {
            apk_plugin_runner::presence::seen(&peer_sighting(v), None);
        }
        for gone in known.iter().chain(adv.keys()).filter(|a| !live.contains(a)) {
            if presence.knows(gone) && !own(gone) {
                apk_plugin_runner::presence::gone(&peer_gone_id(gone));
            }
            presence.forget(gone);
        }

        let mut leaves = Vec::new();
        let mut controllers_now: HashSet<String> = HashSet::new();
        for c in &controllers {
            let adapter = snap.as_ref().and_then(|s| s.adapters.iter().find(|a| a.adapter == c.adapter));
            let bonds: Vec<String> = snap
                .as_ref()
                .map(|s| {
                    s.peers
                        .iter()
                        .filter(|p| p.adapter == c.adapter && (p.paired == Some(true) || p.bonded == Some(true)))
                        .map(|p| p.address.clone())
                        .collect()
                })
                .unwrap_or_default();
            let heard_here = views.iter().filter(|v| v.adapter == c.adapter).count();
            let these = controller_leaves(c, adapter, tally.get(&c.adapter), heard_here, &bonds);
            // Every controller the kernel answers for (up or down) is sighted
            // each sweep (ROAD-3437 step 3); unknown is not verified, so not.
            if c.up.is_some() {
                let sighting = controller_sighting(c, &these);
                apk_plugin_runner::presence::seen(&sighting, None);
                controllers_now.insert(sighting.device_id());
            }
            leaves.extend(these);
        }
        for gone in controllers_known.difference(&controllers_now) {
            apk_plugin_runner::presence::gone(gone);
        }
        controllers_known = controllers_now;
        for v in &views {
            leaves.extend(peer_leaves(v));
        }
        for (topic, payload) in leaves {
            apk_plugin_runner::loopback::published(client.publish(format!("{root}/{topic}"), QoS::AtMostOnce, false, payload).is_ok());
        }

        // The agent state, restated every RESTATE or when it changes.
        let up = controllers.iter().filter(|c| c.up == Some(true)).count();
        let bluez_word = if snap.is_some() { "bluez present".to_string() } else { bluez_why.clone() };
        let stuck: Vec<String> = stuck_since
            .iter()
            .map(|(a, t)| format!("{a} refused discovery (InProgress) for {}s", now.saturating_duration_since(*t).as_secs()))
            .collect();
        let registry = lock(&registry_status).clone();
        let detail = format!(
            "{} controller(s), {up} up; {}; raw monitor {}; {} peer(s) heard; sweep every {}s; SIG registry {} companies, {} UUIDs{}{}{}",
            controllers.len(),
            bluez_word,
            lock(&monitor_state),
            views.len(),
            settings.scan_interval.as_secs(),
            companies::len(),
            uuids::len(),
            if registry.is_empty() { String::new() } else { format!(" ({registry})") },
            if stuck.is_empty() { String::new() } else { format!("; {}", stuck.join(", ")) },
            if unstick_note.is_empty() { String::new() } else { format!("; {unstick_note}") },
        );
        let due = said.as_ref().is_none_or(|(d, at)| *d != detail || at.elapsed() >= RESTATE);
        if due {
            let report = if snap.is_some() {
                apkaudio_contracts::agent_state::AgentReport::listening(self_test::MODULE, &detail)
            } else {
                apkaudio_contracts::agent_state::AgentReport::partial(self_test::MODULE, &detail)
            };
            match report.and_then(|r| r.on(controllers.iter().map(|c| c.adapter.clone())).publications()) {
                Ok(entries) => {
                    for (topic, payload, retain) in &entries {
                        apk_plugin_runner::loopback::published(client.publish(topic.clone(), QoS::AtLeastOnce, *retain, payload.clone()).is_ok());
                    }
                    *lock(&agent_state) = entries;
                }
                Err(e) => apk_plugin_runner::elog!(warn, "⚠️  [bluetooth] agent state not publishable: {e:?}"),
            }
            said = Some((detail, Instant::now()));
        }

        apk_plugin_runner::tick();
        std::thread::sleep(settings.scan_interval);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
