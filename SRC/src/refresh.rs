// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The plugin keeps its SIG registries fresh itself (ROAD-3635).
//!
//! The company ids (src/companies.rs) and the 16-bit UUIDs (src/uuids.rs) are
//! compiled in, and config.ini's `company_ids_file` / `uuids_file` overlay
//! them. Nothing used to write those files, so a member the SIG added after
//! the build stayed bare hex until someone rebuilt. Now one thread, once an
//! hour, looks at each file's age; one older than `registry_refresh_days`
//! (or absent) is fetched from the SIG's public Assigned Numbers repository
//! (`registry_source`), parsed, written whole (temp file, then rename) and
//! laid over the table again. Like refresh_company_ids.py it refuses a short
//! parse, so a failed or truncated download keeps the old table. That is at
//! most four GETs a month, and one an hour while the SIG is unreachable.
//! `registry_refresh_days = 0` turns it off.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// The company registry, under `registry_source`.
pub const COMPANIES: &str = "company_identifiers/company_identifiers.yaml";
/// The three UUID files, under `registry_source`, and the kind each names.
pub const UUIDS: &[(&str, &str)] =
    &[("uuids/service_uuids.yaml", "service"), ("uuids/service_class.yaml", "class"), ("uuids/member_uuids.yaml", "member")];
/// Below these a parse is a broken download, not a registry (the SIG lists
/// 4,071 companies and 878 UUIDs on 2026-11-11).
const MIN_COMPANIES: usize = 1000;
const MIN_UUIDS: usize = 500;
/// How often the files' ages are looked at.
const LOOK_EVERY: Duration = Duration::from_secs(3600);

/// The SIG's flat YAML: `- <key>: 0xNNNN` then `name: '…'`. No YAML library
/// is needed; `''` inside a single-quoted name is one `'`.
pub fn parse_yaml(text: &str, key: &str) -> BTreeMap<u16, String> {
    let mut out = BTreeMap::new();
    let mut value: Option<u16> = None;
    let lead = format!("{key}:");
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix('-').map(str::trim).and_then(|r| r.strip_prefix(&lead)) {
            value = rest.trim().strip_prefix("0x").or_else(|| rest.trim().strip_prefix("0X")).and_then(|h| u16::from_str_radix(h, 16).ok());
            continue;
        }
        if let (Some(id), Some(name)) = (value, t.strip_prefix("name:")) {
            let n = name.trim();
            let n = if n.len() >= 2 && n.starts_with('\'') && n.ends_with('\'') {
                n[1..n.len() - 1].replace("''", "'")
            } else if n.len() >= 2 && n.starts_with('"') && n.ends_with('"') {
                n[1..n.len() - 1].to_string()
            } else {
                n.to_string()
            };
            out.insert(id, n.split_whitespace().collect::<Vec<_>>().join(" "));
            value = None;
        }
    }
    out
}

/// Is a file last written at `modified` due again at `now`? Absent = due.
pub fn due(modified: Option<SystemTime>, now: SystemTime, every: Duration) -> bool {
    match modified {
        None => true,
        Some(at) => now.duration_since(at).map(|age| age >= every).unwrap_or(false),
    }
}

/// companies.rs's TSV shape.
pub fn companies_tsv(source: &str, table: &BTreeMap<u16, String>) -> String {
    let mut s = format!(
        "# Bluetooth SIG company identifiers — refreshed by apk-bluetooth (src/refresh.rs) from\n# {source}\n# {} companies. Do not hand-edit.\n",
        table.len()
    );
    for (k, v) in table {
        s.push_str(&format!("0x{k:04x}\t{v}\n"));
    }
    s
}

/// uuids.rs's TSV shape; the first file to name an id wins.
pub fn uuids_tsv(source: &str, tables: &[(BTreeMap<u16, String>, &str)]) -> (String, usize) {
    let mut all: BTreeMap<u16, (String, &str)> = BTreeMap::new();
    for (t, kind) in tables {
        for (k, v) in t {
            all.entry(*k).or_insert_with(|| (v.clone(), kind));
        }
    }
    let mut s = format!(
        "# Bluetooth SIG 16-bit UUIDs (service | class | member) — refreshed by apk-bluetooth (src/refresh.rs) from\n# {source}/uuids/\n# {} UUIDs. Do not hand-edit.\n",
        all.len()
    );
    for (k, (v, kind)) in &all {
        s.push_str(&format!("0x{k:04x}\t{v}\t{kind}\n"));
    }
    (s, all.len())
}

fn get(url: &str) -> Result<String, String> {
    ureq::get(url)
        .set("User-Agent", "apkaudio-bluetooth-refresh")
        .timeout(Duration::from_secs(30))
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())
}

fn write(path: &str, text: &str) -> Result<(), String> {
    let tmp = format!("{path}.tmp");
    if let Some(dir) = Path::new(path).parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&tmp, text).map_err(|e| format!("{tmp}: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{path}: {e}"))
}

fn modified(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// One look: refresh whichever file is due. Returns what happened, in words,
/// or `None` when neither was due.
pub fn once(source: &str, companies_file: Option<&str>, uuids_file: Option<&str>, every: Duration) -> Option<String> {
    let now = SystemTime::now();
    let source = source.trim_end_matches('/');
    let mut said = Vec::new();
    if let Some(path) = companies_file.filter(|p| due(modified(p), now, every)) {
        let url = format!("{source}/{COMPANIES}");
        said.push(match get(&url).map(|t| parse_yaml(&t, "value")) {
            Err(why) => format!("company ids not refreshed ({why}); {} stand", crate::companies::len()),
            Ok(t) if t.len() < MIN_COMPANIES => format!("company ids not refreshed (only {} parsed); {} stand", t.len(), crate::companies::len()),
            Ok(t) => match write(path, &companies_tsv(&url, &t)) {
                Err(why) => format!("company ids not written ({why}); {} stand", crate::companies::len()),
                Ok(()) => {
                    let _ = crate::companies::install(Some(path));
                    format!("company ids refreshed from the SIG: {}", crate::companies::len())
                }
            },
        });
    }
    if let Some(path) = uuids_file.filter(|p| due(modified(p), now, every)) {
        let mut tables = Vec::new();
        let mut failed = None;
        for (file, kind) in UUIDS {
            match get(&format!("{source}/{file}")) {
                Ok(t) => tables.push((parse_yaml(&t, "uuid"), *kind)),
                Err(why) => {
                    failed = Some(why);
                    break;
                }
            }
        }
        let (text, n) = uuids_tsv(source, &tables);
        said.push(match failed {
            Some(why) => format!("UUIDs not refreshed ({why}); {} stand", crate::uuids::len()),
            None if n < MIN_UUIDS => format!("UUIDs not refreshed (only {n} parsed); {} stand", crate::uuids::len()),
            None => match write(path, &text) {
                Err(why) => format!("UUIDs not written ({why}); {} stand", crate::uuids::len()),
                Ok(()) => {
                    let _ = crate::uuids::install(Some(path));
                    format!("UUIDs refreshed from the SIG: {}", crate::uuids::len())
                }
            },
        });
    }
    (!said.is_empty()).then(|| said.join("; "))
}

/// The thread: look now, then every hour. `status` is what incoming/detail says.
pub fn start(source: String, companies_file: Option<String>, uuids_file: Option<String>, every: Duration, status: Arc<Mutex<String>>) {
    if every.is_zero() || source.trim().is_empty() || (companies_file.is_none() && uuids_file.is_none()) {
        return;
    }
    let _ = std::thread::Builder::new().name("sig-registry-refresh".into()).spawn(move || {
        loop {
            if let Some(said) = once(&source, companies_file.as_deref(), uuids_file.as_deref(), every) {
                eprintln!("📚 [bluetooth] {said}");
                if let Ok(mut s) = status.lock() {
                    *s = said;
                }
            }
            std::thread::sleep(LOOK_EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sig_yaml_parses_as_the_python_script_parses_it() {
        let y = "# head\ncompany_identifiers:\n - value: 0x004C\n   name: 'Apple, Inc.'\n - value: 0x1148\n   name: 'O''Brien  Ltd'\n - value: zz\n   name: x\n";
        let t = parse_yaml(y, "value");
        assert_eq!(t.len(), 2);
        assert_eq!(t[&0x004c], "Apple, Inc.");
        assert_eq!(t[&0x1148], "O'Brien Ltd");
        let u = parse_yaml("uuids:\n - uuid: 0xFD62\n   name: Google LLC\n", "uuid");
        assert_eq!(u[&0xfd62], "Google LLC");
    }

    #[test]
    fn a_file_is_due_when_absent_or_older_than_the_period() {
        let now = SystemTime::now();
        let month = Duration::from_secs(30 * 86400);
        assert!(due(None, now, month));
        assert!(!due(Some(now - Duration::from_secs(86400)), now, month));
        assert!(due(Some(now - month), now, month));
        assert!(!due(Some(now + Duration::from_secs(60)), now, month), "a clock behind the file is not a reason to fetch");
    }

    #[test]
    fn what_is_written_reads_back_through_the_tables() {
        let mut c = BTreeMap::new();
        c.insert(0x1148u16, "Revelyst, Inc.".to_string());
        assert_eq!(crate::companies::parse(&companies_tsv("x", &c))[&0x1148], "Revelyst, Inc.");
        let mut s = BTreeMap::new();
        s.insert(0x180du16, "Heart Rate".to_string());
        let mut m = BTreeMap::new();
        m.insert(0xfd62u16, "Google LLC".to_string());
        m.insert(0x180du16, "not this one".to_string());
        let (text, n) = uuids_tsv("x", &[(s, "service"), (m, "member")]);
        assert_eq!(n, 2);
        let t = crate::uuids::parse(&text);
        assert_eq!(t[&0x180d], ("Heart Rate".to_string(), crate::uuids::Kind::Service));
        assert_eq!(t[&0xfd62].1, crate::uuids::Kind::Member);
    }
}
