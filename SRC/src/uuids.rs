// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! What a peer says it offers — its advertised 16-bit UUIDs, named.
//!
//! A peer lists the services it carries (0x180d Heart Rate, 0x110b Audio
//! Sink) and often a member UUID the SIG handed its maker (0xfd62 Google LLC,
//! a Fitbit band). The air carries the number; the names are three SIG
//! Assigned Numbers files, generated into `uuid16.tsv` by
//! `refresh_company_ids.py --uuids` and compiled in. config.ini's
//! `uuids_file` overlays it, and the running plugin keeps that file fresh
//! (src/refresh.rs). These are wire constants, not a list of devices: the
//! Discovery page groups a peer by them (ROAD-3663) instead of by the name it
//! gives itself.

use std::collections::{BTreeSet, HashMap};
use std::sync::RwLock;

/// The SIG UUID files as the build saw them.
const SEED: &str = include_str!("../uuid16.tsv");

/// The Bluetooth Base UUID's tail: `0000xxxx-0000-1000-8000-00805f9b34fb`.
const BASE_TAIL: &str = "-0000-1000-8000-00805f9b34fb";

/// Which SIG file named it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A GATT service (service_uuids.yaml).
    Service,
    /// A classic service class / profile (service_class.yaml).
    Class,
    /// A member UUID: the company the SIG assigned it to (member_uuids.yaml).
    Member,
}

impl Kind {
    fn from_word(w: &str) -> Option<Kind> {
        match w.trim() {
            "service" => Some(Kind::Service),
            "class" => Some(Kind::Class),
            "member" => Some(Kind::Member),
            _ => None,
        }
    }
    pub fn word(self) -> &'static str {
        match self {
            Kind::Service => "service",
            Kind::Class => "class",
            Kind::Member => "member",
        }
    }
}

type Table = HashMap<u16, (String, Kind)>;

static TABLE: RwLock<Option<Table>> = RwLock::new(None);

/// `0xNNNN<TAB>name<TAB>kind` lines; `#` comments and malformed lines are skipped.
pub fn parse(text: &str) -> Table {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut f = l.split('\t');
            let id = u16::from_str_radix(f.next()?.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).ok()?;
            let name = f.next()?.trim();
            let kind = Kind::from_word(f.next()?)?;
            (!name.is_empty()).then(|| (id, (name.to_string(), kind)))
        })
        .collect()
}

fn with<T>(f: impl FnOnce(&Table) -> T) -> T {
    if let Some(t) = TABLE.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return f(t);
    }
    let mut w = TABLE.write().unwrap_or_else(|e| e.into_inner());
    f(w.get_or_insert_with(|| parse(SEED)))
}

/// The seed with `overlay` (a file path) laid over it, as companies::install.
pub fn install(overlay: Option<&str>) -> Result<usize, String> {
    let mut table = parse(SEED);
    let mut said = Ok(0);
    if let Some(path) = overlay.map(str::trim).filter(|p| !p.is_empty()) {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let more = parse(&text);
                said = Ok(more.len());
                table.extend(more);
            }
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => {}
            Err(why) => said = Err(format!("{path}: {why}")),
        }
    }
    *TABLE.write().unwrap_or_else(|e| e.into_inner()) = Some(table);
    said
}

/// How many UUIDs the table names now.
pub fn len() -> usize {
    with(|t| t.len())
}

/// The SIG's name for a 16-bit UUID, and which file it came from.
pub fn lookup(id: u16) -> Option<(String, Kind)> {
    with(|t| t.get(&id).cloned())
}

/// A 128-bit UUID on the Bluetooth Base as its 16-bit alias:
/// `0000180d-0000-1000-8000-00805f9b34fb` → 0x180d. Anything else → `None`.
pub fn short(uuid: &str) -> Option<u16> {
    let u = uuid.trim().to_ascii_lowercase();
    let head = u.strip_suffix(BASE_TAIL)?;
    let hex = head.strip_prefix("0000")?;
    (hex.len() == 4).then(|| u16::from_str_radix(hex, 16).ok()).flatten()
}

/// The 16-bit UUIDs an LE advertisement lists (Core Supplement, Part A §1.1
/// and §1.11): AD types 0x02 / 0x03 (incomplete / complete list of 16-bit
/// service UUIDs) and 0x16 (service data, its first two bytes the UUID).
/// Little-endian on the air. A malformed structure ends the walk.
pub fn from_adv(data: &[u8]) -> Vec<u16> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let len = data[i] as usize;
        if len == 0 || i + 1 + len > data.len() {
            break;
        }
        let (ty, body) = (data[i + 1], &data[i + 2..i + 1 + len]);
        match ty {
            0x02 | 0x03 => out.extend(body.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]))),
            0x16 if body.len() >= 2 => out.push(u16::from_le_bytes([body[0], body[1]])),
            _ => {}
        }
        i += 1 + len;
    }
    out
}

/// A hex string as bytes; odd or non-hex input gives what parsed before it.
pub fn unhex(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks_exact(2)
        .map_while(|c| std::str::from_utf8(c).ok().and_then(|h| u8::from_str_radix(h, 16).ok()))
        .collect()
}

/// The `services` leaf: every 16-bit UUID, ascending, each with its SIG name
/// — `0x180d Heart Rate · 0xfd62 Google LLC`. An unnamed one stands bare.
pub fn label(ids: impl IntoIterator<Item = u16>) -> String {
    let ids: BTreeSet<u16> = ids.into_iter().collect();
    ids.into_iter()
        .map(|id| match lookup(id) {
            Some((name, _)) => format!("0x{id:04x} {name}"),
            None => format!("0x{id:04x}"),
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_seed_names_the_services_a_fitbit_band_advertises() {
        assert_eq!(lookup(0x180d), Some(("Heart Rate".into(), Kind::Service)));
        assert_eq!(lookup(0x110b), Some(("Audio Sink".into(), Kind::Class)));
        assert_eq!(lookup(0xfd62), Some(("Google LLC".into(), Kind::Member)));
        assert!(parse(SEED).len() > 500);
        assert_eq!(label([0xfd62, 0x180d, 0x180d, 0xfffe]), "0x180d Heart Rate · 0xfd62 Google LLC · 0xfffe");
    }

    #[test]
    fn only_base_uuids_have_a_short_form() {
        assert_eq!(short("0000180D-0000-1000-8000-00805F9B34FB"), Some(0x180d));
        assert_eq!(short("00005005-0000-1000-8000-0002ee000001"), None);
        assert_eq!(short("1234180d-0000-1000-8000-00805f9b34fb"), None);
    }

    #[test]
    fn an_advertisement_lists_its_uuids_and_service_data() {
        // flags · complete 16-bit list {0x180d, 0xfd62} · service data 0xfe2c + 3 bytes · truncated tail
        let adv = unhex("02010605030d1862fd06162cfe0a0b0cff");
        assert_eq!(from_adv(&adv), vec![0x180d, 0xfd62, 0xfe2c]);
        assert_eq!(from_adv(&[]), Vec::<u16>::new());
        assert_eq!(unhex("0a0bzz"), vec![0x0a, 0x0b]);
    }
}
