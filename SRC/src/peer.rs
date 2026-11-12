// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! One peer a controller heard: the sweep's view of it, its leaves under
//! `Peer/<key>/`, its presence sighting, and when it was last HEARD.
//! Split out of `lib.rs` (ROAD-3758).

use super::*;
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use apkaudio_contracts::device_publish::Sighting;
use apkaudio_contracts::device_record::{DeviceRecordExtra, DeviceRecordExtraBluetoothPeer};
use serde_json::{Value, json};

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
pub(crate) fn decoded_leaves(p: &PeerView) -> Vec<(&'static str, String)> {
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
pub(crate) fn peer_extra(fields: &[(&str, Option<String>)]) -> Option<DeviceRecordExtraBluetoothPeer> {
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
