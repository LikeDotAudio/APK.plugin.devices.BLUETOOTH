// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! One HCI controller as the bus hears it: its leaves under `Device/<key>/`
//! and its presence sighting. Split out of `lib.rs` (ROAD-3758).

use super::*;
use apkaudio_contracts::device_publish::Sighting;
use apkaudio_contracts::device_record::{DeviceRecordExtra, DeviceRecordExtraBluetoothController};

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
