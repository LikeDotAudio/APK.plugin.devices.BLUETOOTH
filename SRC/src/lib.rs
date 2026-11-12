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

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use apkaudio_contracts::presence::ONLINE_NOW;
use serde_json::{Value, json};

pub mod adverts;
pub mod bluez;
pub mod command;
pub mod companies;
pub mod hci;
pub mod refresh;
pub mod self_test;
pub mod uuids;

mod agent;
mod controller;
mod peer;
pub use agent::*;
pub use controller::*;
pub use peer::*;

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

/// The value of the leaf named `leaf` (the last topic segment) in a leaf
/// list — so a record's extra carries exactly what the private leaf says.
fn leaf(leaves: &[(String, String)], leaf: &str) -> Option<String> {
    leaves.iter().find(|(t, _)| t.rsplit('/').next() == Some(leaf)).map(|(_, v)| v.clone())
}

/// The topic segment a leaf list is filed under (`{Device|Peer}/{key}/{field}`).
fn filed_under(leaves: &[(String, String)]) -> String {
    leaves.first().and_then(|(t, _)| t.rsplit('/').nth(1)).unwrap_or_default().to_string()
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or_default()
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

#[cfg(test)]
mod tests;
