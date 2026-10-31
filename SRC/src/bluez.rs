// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! BlueZ over the host's system bus — adapters, the peers it has heard, and
//! the few verbs a person asks of them.
//!
//! Owns: the D-Bus names and the conversion of BlueZ's property maps into
//! plain structs. Must not: publish anything — `lib.rs` turns these into
//! topics. A host with no bluetoothd (or no socket mounted) gets an `Err` from
//! [`Bluez::connect`] or [`Bluez::snapshot`], and the agent carries on with
//! the kernel's view alone.
//!
//! THE SOCKET. Compose mounts the host's `/run/dbus/system_bus_socket`; zbus
//! finds it at the default system-bus address. BlueZ's bus policy admits
//! root (and the host's `bluetooth` group), which is why the compose file runs
//! this container as uid 0 — still with every capability dropped but NET_RAW.

use std::collections::HashMap;
use std::time::Duration;

use zbus::blocking::Connection;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

const SERVICE: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// Long enough for a Just Works pairing; short enough that a wedged bluetoothd
/// is a reply on `incoming/reply`, not a thread gone for good.
const METHOD_TIMEOUT: Duration = Duration::from_secs(30);

type Props = HashMap<String, OwnedValue>;
type Objects = HashMap<OwnedObjectPath, HashMap<String, Props>>;

/// One BlueZ adapter (`/org/bluez/hci0`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Adapter {
    pub path: String,
    /// `hci0`, the last path segment.
    pub adapter: String,
    pub address: String,
    pub address_type: String,
    pub name: String,
    pub alias: String,
    pub class: Option<u32>,
    pub powered: Option<bool>,
    pub discovering: Option<bool>,
    pub discoverable: Option<bool>,
    pub pairable: Option<bool>,
    pub uuids: Vec<String>,
}

/// One BlueZ device object (`/org/bluez/hci0/dev_AA_BB_…`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Peer {
    pub path: String,
    /// The controller that knows it, `hci0`.
    pub adapter: String,
    pub address: String,
    pub address_type: String,
    pub name: String,
    pub alias: String,
    pub rssi: Option<i16>,
    pub tx_power: Option<i16>,
    pub appearance: Option<u16>,
    pub icon: String,
    pub class: Option<u32>,
    pub uuids: Vec<String>,
    /// (company id, data) per ManufacturerData entry.
    pub manufacturer: Vec<(u16, Vec<u8>)>,
    /// (service UUID, data) per ServiceData entry.
    pub service_data: Vec<(String, Vec<u8>)>,
    pub paired: Option<bool>,
    pub bonded: Option<bool>,
    pub trusted: Option<bool>,
    pub connected: Option<bool>,
    pub blocked: Option<bool>,
    pub services_resolved: Option<bool>,
    pub legacy_pairing: Option<bool>,
}

/// Everything BlueZ holds right now.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub adapters: Vec<Adapter>,
    pub peers: Vec<Peer>,
}

fn plain<'a>(v: &'a Value<'a>) -> &'a Value<'a> {
    match v {
        Value::Value(inner) => plain(inner),
        other => other,
    }
}

fn text(p: &Props, key: &str) -> String {
    match p.get(key).map(|v| plain(v)) {
        Some(Value::Str(s)) => s.to_string(),
        Some(Value::ObjectPath(s)) => s.to_string(),
        _ => String::new(),
    }
}

fn flag(p: &Props, key: &str) -> Option<bool> {
    match p.get(key).map(|v| plain(v)) {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    }
}

fn int(p: &Props, key: &str) -> Option<i64> {
    match p.get(key).map(|v| plain(v)) {
        Some(Value::I16(n)) => Some(*n as i64),
        Some(Value::U16(n)) => Some(*n as i64),
        Some(Value::U32(n)) => Some(*n as i64),
        Some(Value::I32(n)) => Some(*n as i64),
        Some(Value::U8(n)) => Some(*n as i64),
        _ => None,
    }
}

fn bytes(v: &Value) -> Vec<u8> {
    match plain(v) {
        Value::Array(a) => a.inner().iter().filter_map(|b| if let Value::U8(b) = plain(b) { Some(*b) } else { None }).collect(),
        _ => Vec::new(),
    }
}

fn strings(p: &Props, key: &str) -> Vec<String> {
    match p.get(key).map(|v| plain(v)) {
        Some(Value::Array(a)) => a.inner().iter().filter_map(|s| if let Value::Str(s) = plain(s) { Some(s.to_string()) } else { None }).collect(),
        _ => Vec::new(),
    }
}

fn manufacturer(p: &Props) -> Vec<(u16, Vec<u8>)> {
    match p.get("ManufacturerData").map(|v| plain(v)) {
        Some(Value::Dict(d)) => d
            .iter()
            .filter_map(|(k, v)| if let Value::U16(id) = plain(k) { Some((*id, bytes(v))) } else { None })
            .collect(),
        _ => Vec::new(),
    }
}

fn service_data(p: &Props) -> Vec<(String, Vec<u8>)> {
    match p.get("ServiceData").map(|v| plain(v)) {
        Some(Value::Dict(d)) => d
            .iter()
            .filter_map(|(k, v)| if let Value::Str(u) = plain(k) { Some((u.to_string(), bytes(v))) } else { None })
            .collect(),
        _ => Vec::new(),
    }
}

fn last_segment(path: &str) -> String {
    path.rsplit('/').next().unwrap_or_default().to_string()
}

/// The adapter segment of a device path: `/org/bluez/hci0/dev_…` → `hci0`.
fn adapter_of(path: &str) -> String {
    path.split('/').nth(3).unwrap_or_default().to_string()
}

/// BlueZ's property maps → plain structs. Public for the tests.
pub fn adapter_from(path: &str, p: &Props) -> Adapter {
    Adapter {
        path: path.to_string(),
        adapter: last_segment(path),
        address: text(p, "Address").to_ascii_uppercase(),
        address_type: text(p, "AddressType"),
        name: text(p, "Name"),
        alias: text(p, "Alias"),
        class: int(p, "Class").map(|n| n as u32),
        powered: flag(p, "Powered"),
        discovering: flag(p, "Discovering"),
        discoverable: flag(p, "Discoverable"),
        pairable: flag(p, "Pairable"),
        uuids: strings(p, "UUIDs"),
    }
}

/// See [`adapter_from`].
pub fn peer_from(path: &str, p: &Props) -> Peer {
    Peer {
        path: path.to_string(),
        adapter: adapter_of(path),
        address: text(p, "Address").to_ascii_uppercase(),
        address_type: text(p, "AddressType"),
        name: text(p, "Name"),
        alias: text(p, "Alias"),
        rssi: int(p, "RSSI").map(|n| n as i16),
        tx_power: int(p, "TxPower").map(|n| n as i16),
        appearance: int(p, "Appearance").map(|n| n as u16),
        icon: text(p, "Icon"),
        class: int(p, "Class").map(|n| n as u32),
        uuids: strings(p, "UUIDs"),
        manufacturer: manufacturer(p),
        service_data: service_data(p),
        paired: flag(p, "Paired"),
        bonded: flag(p, "Bonded"),
        trusted: flag(p, "Trusted"),
        connected: flag(p, "Connected"),
        blocked: flag(p, "Blocked"),
        services_resolved: flag(p, "ServicesResolved"),
        legacy_pairing: flag(p, "LegacyPairing"),
    }
}

/// A connection to the system bus, shared by the sweep and the command threads.
#[derive(Clone)]
pub struct Bluez {
    conn: Connection,
}

fn why(e: zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, detail, _) => {
            format!("{}{}", name.as_str(), detail.map(|d| format!(": {d}")).unwrap_or_default())
        }
        other => other.to_string(),
    }
}

impl Bluez {
    pub fn connect() -> Result<Bluez, String> {
        let conn = zbus::blocking::connection::Builder::system()
            .map_err(why)?
            .method_timeout(METHOD_TIMEOUT)
            .build()
            .map_err(why)?;
        Ok(Bluez { conn })
    }

    /// Every adapter and device object BlueZ exports.
    pub fn snapshot(&self) -> Result<Snapshot, String> {
        let reply = self
            .conn
            .call_method(Some(SERVICE), "/", Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &())
            .map_err(why)?;
        let objects: Objects = reply.body().deserialize().map_err(why)?;
        let mut snap = Snapshot::default();
        for (path, interfaces) in &objects {
            if let Some(p) = interfaces.get(ADAPTER) {
                snap.adapters.push(adapter_from(path.as_str(), p));
            }
            if let Some(p) = interfaces.get(DEVICE) {
                snap.peers.push(peer_from(path.as_str(), p));
            }
        }
        snap.adapters.sort_by(|a, b| a.adapter.cmp(&b.adapter));
        snap.peers.sort_by(|a, b| a.address.cmp(&b.address));
        Ok(snap)
    }

    fn call(&self, path: &str, iface: &str, method: &str) -> Result<(), String> {
        self.conn.call_method(Some(SERVICE), path, Some(iface), method, &()).map(|_| ()).map_err(why)
    }

    fn set(&self, path: &str, iface: &str, prop: &str, value: bool) -> Result<(), String> {
        self.conn
            .call_method(Some(SERVICE), path, Some(PROPERTIES), "Set", &(iface, prop, Value::from(value)))
            .map(|_| ())
            .map_err(why)
    }

    pub fn set_powered(&self, adapter: &str, on: bool) -> Result<(), String> {
        self.set(adapter, ADAPTER, "Powered", on)
    }

    pub fn set_discoverable(&self, adapter: &str, on: bool) -> Result<(), String> {
        self.set(adapter, ADAPTER, "Discoverable", on)
    }

    /// Hear everything: classic and LE, every advertisement, not one per device.
    pub fn start_discovery(&self, adapter: &str) -> Result<(), String> {
        let mut filter: HashMap<&str, Value> = HashMap::new();
        filter.insert("Transport", Value::from("auto"));
        filter.insert("DuplicateData", Value::from(true));
        self.conn
            .call_method(Some(SERVICE), adapter, Some(ADAPTER), "SetDiscoveryFilter", &filter)
            .map_err(why)?;
        self.call(adapter, ADAPTER, "StartDiscovery")
    }

    pub fn stop_discovery(&self, adapter: &str) -> Result<(), String> {
        self.call(adapter, ADAPTER, "StopDiscovery")
    }

    pub fn device(&self, path: &str, method: &str) -> Result<(), String> {
        self.call(path, DEVICE, method)
    }

    pub fn set_trusted(&self, path: &str, on: bool) -> Result<(), String> {
        self.set(path, DEVICE, "Trusted", on)
    }

    pub fn set_blocked(&self, path: &str, on: bool) -> Result<(), String> {
        self.set(path, DEVICE, "Blocked", on)
    }

    /// Forget a device (and its bond) on the adapter that holds it.
    pub fn remove(&self, adapter: &str, device: &str) -> Result<(), String> {
        let device = ObjectPath::try_from(device).map_err(|e| e.to_string())?;
        self.conn
            .call_method(Some(SERVICE), adapter, Some(ADAPTER), "RemoveDevice", &device)
            .map(|_| ())
            .map_err(why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{Array, Dict, Signature};

    fn owned(v: Value) -> OwnedValue {
        OwnedValue::try_from(v).unwrap()
    }

    #[test]
    fn a_device_property_map_becomes_a_peer() {
        let mut p: Props = HashMap::new();
        p.insert("Address".into(), owned(Value::from("aa:bb:cc:dd:ee:ff")));
        p.insert("AddressType".into(), owned(Value::from("random")));
        p.insert("RSSI".into(), owned(Value::from(-61i16)));
        p.insert("Paired".into(), owned(Value::from(false)));
        p.insert("UUIDs".into(), owned(Value::from(vec!["0000180f-0000-1000-8000-00805f9b34fb"])));
        let mut md = Dict::new(&Signature::U16, &Signature::Variant);
        md.append(Value::from(0x004cu16), Value::Value(Box::new(Value::from(Array::from(vec![1u8, 2, 3]))))).unwrap();
        p.insert("ManufacturerData".into(), owned(Value::Dict(md)));
        let peer = peer_from("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF", &p);
        assert_eq!(peer.adapter, "hci0");
        assert_eq!(peer.address, "AA:BB:CC:DD:EE:FF");
        assert_eq!(peer.rssi, Some(-61));
        assert_eq!(peer.paired, Some(false));
        assert_eq!(peer.connected, None);
        assert_eq!(peer.uuids.len(), 1);
        assert_eq!(peer.manufacturer, vec![(0x004c, vec![1, 2, 3])]);
    }

    #[test]
    fn an_adapter_property_map_becomes_an_adapter() {
        let mut p: Props = HashMap::new();
        p.insert("Address".into(), owned(Value::from("00:1A:7D:DA:71:13")));
        p.insert("Powered".into(), owned(Value::from(true)));
        p.insert("Class".into(), owned(Value::from(0x6c010cu32)));
        let a = adapter_from("/org/bluez/hci1", &p);
        assert_eq!((a.adapter.as_str(), a.powered, a.class), ("hci1", Some(true), Some(0x6c010c)));
    }
}
