// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! `outgoing/command` — the verbs a person asks of a controller or a peer.
//!
//! ```text
//! APK.audio/System/Protocols/bluetooth/outgoing/command   (NOT retained — a retained one is ignored)
//!   {"id": "a1", "action": "pair", "address": "AA:BB:CC:DD:EE:FF"}
//!   {"action": "power", "adapter": "hci0", "on": false}
//! APK.audio/System/Protocols/bluetooth/incoming/reply     (NOT retained)
//!   {"id": "a1", "action": "pair", "address": "AA:…", "adapter": "hci0", "ok": true, "detail": "paired"}
//! ```
//!
//! Controller verbs (`adapter` = `hci0`, the controller's BD address or its
//! topic key; absent = the first controller BlueZ lists): `power`,
//! `discoverable`, `discovery` — each with `on`. Peer verbs (`address`
//! required; `adapter` only to pick among several that know it): `pair`,
//! `cancel_pair`, `connect`, `disconnect`, `trust`, `untrust`, `block`,
//! `unblock`, `remove`. Pairing uses no agent of ours: Just Works and
//! already-confirmed pairings complete; one that wants a PIN fails, and the
//! reply says BlueZ's reason.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::bluez::{Bluez, Snapshot};

/// One parsed request.
#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub id: Option<String>,
    pub action: String,
    pub adapter: Option<String>,
    pub address: Option<String>,
    pub on: Option<bool>,
}

const ADAPTER_VERBS: &[&str] = &["power", "discoverable", "discovery"];
const PEER_VERBS: &[&str] = &["pair", "cancel_pair", "connect", "disconnect", "trust", "untrust", "block", "unblock", "remove"];

/// Every verb, for incoming/api and the self test.
pub fn verbs() -> Vec<&'static str> {
    ADAPTER_VERBS.iter().chain(PEER_VERBS).copied().collect()
}

fn word(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// Read a request; the error is the reply's `detail`.
pub fn parse(payload: &[u8]) -> Result<Command, String> {
    let v: Value = serde_json::from_slice(payload).map_err(|e| format!("not JSON: {e}"))?;
    let action = word(&v, "action").ok_or("no `action`")?.to_ascii_lowercase();
    let on = match v.get("on") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::String(s)) if matches!(s.as_str(), "on" | "true" | "1") => Some(true),
        Some(Value::String(s)) if matches!(s.as_str(), "off" | "false" | "0") => Some(false),
        Some(other) => return Err(format!("`on` = {other} is not a switch")),
    };
    let cmd = Command {
        id: v.get("id").map(|i| i.as_str().map(str::to_string).unwrap_or_else(|| i.to_string())),
        action,
        adapter: word(&v, "adapter"),
        address: word(&v, "address").map(|a| a.to_ascii_uppercase()),
        on,
    };
    if ADAPTER_VERBS.contains(&cmd.action.as_str()) {
        if cmd.on.is_none() {
            return Err(format!("`{}` needs `on`", cmd.action));
        }
    } else if PEER_VERBS.contains(&cmd.action.as_str()) {
        if cmd.address.is_none() {
            return Err(format!("`{}` needs `address`", cmd.action));
        }
    } else {
        return Err(format!("unknown action `{}` — one of {}", cmd.action, verbs().join(", ")));
    }
    Ok(cmd)
}

/// The reply document for `cmd` (or for a payload that did not parse).
pub fn reply(cmd: Option<&Command>, adapter: Option<&str>, ok: bool, detail: &str) -> Value {
    json!({
        "id": cmd.and_then(|c| c.id.clone()),
        "action": cmd.map(|c| c.action.clone()),
        "adapter": adapter.map(str::to_string).or_else(|| cmd.and_then(|c| c.adapter.clone())),
        "address": cmd.and_then(|c| c.address.clone()),
        "ok": ok,
        "detail": detail,
    })
}

/// Which controller `wanted` names in `snap`: `hci0`, a BD address, a topic key.
fn adapter_path<'a>(snap: &'a Snapshot, wanted: Option<&str>) -> Result<(&'a str, &'a str), String> {
    let found = match wanted {
        None => snap.adapters.first(),
        Some(w) => snap.adapters.iter().find(|a| {
            a.adapter == w
                || a.address.eq_ignore_ascii_case(w)
                || crate::device_key(&a.adapter, &a.address) == w
        }),
    };
    found.map(|a| (a.path.as_str(), a.adapter.as_str())).ok_or_else(|| match wanted {
        None => "BlueZ lists no controller".to_string(),
        Some(w) => format!("no controller `{w}` in BlueZ"),
    })
}

/// What discovery this process holds open, shared with the sweep.
#[derive(Default)]
pub struct Discovery {
    /// Per controller (`hci0`): on/off as last asked; absent = config.ini's `discover`.
    pub wanted: HashMap<String, bool>,
    /// Controller paths this process started discovery on (stopped at exit).
    pub started: HashSet<String>,
}

/// Do it. Returns (adapter it acted on, detail) or the reason it could not.
pub fn execute(bz: &Bluez, cmd: &Command, discovery: &Arc<Mutex<Discovery>>) -> Result<(String, String), String> {
    let snap = bz.snapshot()?;
    if ADAPTER_VERBS.contains(&cmd.action.as_str()) {
        let (path, name) = adapter_path(&snap, cmd.adapter.as_deref())?;
        let on = cmd.on.unwrap_or(true);
        match cmd.action.as_str() {
            "power" => bz.set_powered(path, on)?,
            "discoverable" => bz.set_discoverable(path, on)?,
            _ => {
                let mut d = discovery.lock().unwrap_or_else(|e| e.into_inner());
                d.wanted.insert(name.to_string(), on);
                if on {
                    bz.start_discovery(path)?;
                    d.started.insert(path.to_string());
                } else {
                    d.started.remove(path);
                    bz.stop_discovery(path)?;
                }
            }
        }
        return Ok((name.to_string(), format!("{} {}", cmd.action, if on { "on" } else { "off" })));
    }
    let address = cmd.address.as_deref().unwrap_or_default();
    let peer = snap
        .peers
        .iter()
        .filter(|p| p.address == address)
        .find(|p| cmd.adapter.as_deref().is_none_or(|w| adapter_path(&snap, Some(w)).is_ok_and(|(_, n)| n == p.adapter)))
        .ok_or_else(|| format!("BlueZ knows no peer {address} — scan first"))?;
    match cmd.action.as_str() {
        "pair" => bz.device(&peer.path, "Pair")?,
        "cancel_pair" => bz.device(&peer.path, "CancelPairing")?,
        "connect" => bz.device(&peer.path, "Connect")?,
        "disconnect" => bz.device(&peer.path, "Disconnect")?,
        "trust" => bz.set_trusted(&peer.path, true)?,
        "untrust" => bz.set_trusted(&peer.path, false)?,
        "block" => bz.set_blocked(&peer.path, true)?,
        "unblock" => bz.set_blocked(&peer.path, false)?,
        _ => {
            let (adapter, _) = adapter_path(&snap, Some(&peer.adapter))?;
            bz.remove(adapter, &peer.path)?
        }
    }
    Ok((peer.adapter.clone(), format!("{} {address}: done", cmd.action)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_peer_verb_needs_an_address_and_a_controller_verb_a_switch() {
        assert_eq!(parse(br#"{"action":"pair"}"#).unwrap_err(), "`pair` needs `address`");
        assert_eq!(parse(br#"{"action":"power"}"#).unwrap_err(), "`power` needs `on`");
        assert!(parse(br#"{"action":"explode"}"#).unwrap_err().starts_with("unknown action"));
        assert!(parse(b"nope").is_err());
    }

    #[test]
    fn a_request_reads_its_fields_and_upper_cases_the_address() {
        let c = parse(br#"{"id":7,"action":"Connect","address":"aa:bb:cc:dd:ee:ff"}"#).unwrap();
        assert_eq!(c.id.as_deref(), Some("7"));
        assert_eq!(c.action, "connect");
        assert_eq!(c.address.as_deref(), Some("AA:BB:CC:DD:EE:FF"));
        let p = parse(br#"{"action":"discovery","adapter":"hci0","on":"off"}"#).unwrap();
        assert_eq!((p.adapter.as_deref(), p.on), (Some("hci0"), Some(false)));
    }

    #[test]
    fn the_reply_carries_the_request_back() {
        let c = parse(br#"{"id":"x","action":"trust","address":"AA:BB:CC:DD:EE:FF"}"#).unwrap();
        let r = reply(Some(&c), Some("hci0"), true, "trust AA: done");
        assert_eq!(r["id"], "x");
        assert_eq!(r["adapter"], "hci0");
        assert_eq!(r["ok"], true);
    }
}
