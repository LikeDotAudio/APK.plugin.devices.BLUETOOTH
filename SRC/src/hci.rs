// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The kernel's own view of the controllers: `/sys/class/bluetooth/hci*`, the
//! `HCIGETDEVINFO` ioctl, and the HCI monitor channel.
//!
//! Owns: the wire constants and the byte layouts. Nothing here talks to BlueZ
//! — a host with no bluetoothd still answers every function in this file.
//!
//! WHAT NEEDS WHAT. `HCIGETDEVINFO` needs no capability, only the host network
//! namespace (`network_mode: host`). The monitor channel needs CAP_NET_RAW;
//! without it [`Monitor::open`] says why and the agent reports the raw view off.

use std::collections::BTreeMap;
use std::time::Instant;

/// `_IOR('H', 211, int)` — struct hci_dev_info for one controller.
pub const HCIGETDEVINFO: u64 = 0x8004_48D3;
/// `sizeof(struct hci_dev_info)`.
pub const HCI_DEV_INFO_SIZE: usize = 92;
/// `hci_dev_info.flags` bit HCI_UP (enum hci_state, = 0).
pub const HCI_UP: u32 = 1 << 0;
/// `hci_dev_info.flags` bit HCI_RUNNING (enum hci_state: UP=0, INIT=1, RUNNING=2).
pub const HCI_RUNNING: u32 = 1 << 2;
const AF_BLUETOOTH: i32 = 31;
const BTPROTO_HCI: i32 = 1;
const HCI_DEV_NONE: u16 = 0xffff;
const HCI_CHANNEL_MONITOR: u16 = 2;

/// An all-zero BD address: "not known", never an identity.
pub const NO_ADDRESS: &str = "00:00:00:00:00:00";

/// One controller as the kernel answers for it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Controller {
    /// `hci0` — the kernel index, a boot-order fact, not an identity.
    pub adapter: String,
    /// `AA:BB:CC:DD:EE:FF`, or empty while unknown.
    pub address: String,
    /// HCI_UP; `None` when HCIGETDEVINFO could not be asked.
    pub up: Option<bool>,
    /// The rest of `hci_dev_info`, when it was read.
    pub info: Option<DevInfo>,
}

/// The fields of `struct hci_dev_info` past the address.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DevInfo {
    pub flags: u32,
    /// The transport (`usb`, `uart`, `sdio`, …) from the low nibble of `type`.
    pub bus: &'static str,
    pub acl_mtu: u16,
    pub acl_pkts: u16,
    pub sco_mtu: u16,
    pub sco_pkts: u16,
    /// struct hci_dev_stats, in its order.
    pub err_rx: u32,
    pub err_tx: u32,
    pub cmd_tx: u32,
    pub evt_rx: u32,
    pub acl_tx: u32,
    pub acl_rx: u32,
    pub sco_tx: u32,
    pub sco_rx: u32,
    pub byte_rx: u32,
    pub byte_tx: u32,
}

/// `adapter` as a set of controller names, or `None` for "all".
pub fn adapter_filter(value: &str) -> Option<Vec<String>> {
    let names: Vec<String> = value.split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).collect();
    if names.is_empty() || names.iter().any(|n| n == "*") { None } else { Some(names) }
}

/// bdaddr_t (6 bytes, little-endian) as `AA:BB:CC:DD:EE:FF`; empty for all-zero.
pub fn bdaddr_text(raw: &[u8]) -> String {
    let text = raw.iter().rev().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
    if text == NO_ADDRESS { String::new() } else { text }
}

fn u16_at(raw: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([raw[at], raw[at + 1]])
}

fn u32_at(raw: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]])
}

/// `hci_dev_info.type` low nibble (HCI_VIRTUAL … HCI_VIRTIO).
pub fn bus_name(kind: u8) -> &'static str {
    match kind & 0x0f {
        0 => "virtual",
        1 => "usb",
        2 => "pccard",
        3 => "uart",
        4 => "rs232",
        5 => "pci",
        6 => "sdio",
        7 => "spi",
        8 => "i2c",
        9 => "smd",
        10 => "virtio",
        _ => "unknown",
    }
}

/// struct hci_dev_info bytes → (address, up, the rest).
pub fn parse_dev_info(raw: &[u8]) -> Option<(String, bool, DevInfo)> {
    if raw.len() < HCI_DEV_INFO_SIZE {
        return None;
    }
    let flags = u32_at(raw, 16);
    let stat = 52;
    let info = DevInfo {
        flags,
        bus: bus_name(raw[20]),
        acl_mtu: u16_at(raw, 44),
        acl_pkts: u16_at(raw, 46),
        sco_mtu: u16_at(raw, 48),
        sco_pkts: u16_at(raw, 50),
        err_rx: u32_at(raw, stat),
        err_tx: u32_at(raw, stat + 4),
        cmd_tx: u32_at(raw, stat + 8),
        evt_rx: u32_at(raw, stat + 12),
        acl_tx: u32_at(raw, stat + 16),
        acl_rx: u32_at(raw, stat + 20),
        sco_tx: u32_at(raw, stat + 24),
        sco_rx: u32_at(raw, stat + 28),
        byte_rx: u32_at(raw, stat + 32),
        byte_tx: u32_at(raw, stat + 36),
    };
    Some((bdaddr_text(&raw[10..16]), flags & HCI_UP != 0, info))
}

/// Ask the kernel for one controller. `None` when it cannot be asked (no
/// AF_BLUETOOTH, outside the host netns, a controller that just left).
pub fn dev_info(dev_id: u16) -> Option<(String, bool, DevInfo)> {
    // SAFETY: a plain socket/ioctl/close on a buffer of the size the kernel writes.
    unsafe {
        let fd = libc::socket(AF_BLUETOOTH, libc::SOCK_RAW | libc::SOCK_CLOEXEC, BTPROTO_HCI);
        if fd < 0 {
            return None;
        }
        let mut buf = [0u8; HCI_DEV_INFO_SIZE];
        buf[..2].copy_from_slice(&dev_id.to_le_bytes());
        let rc = libc::ioctl(fd, HCIGETDEVINFO as _, buf.as_mut_ptr());
        libc::close(fd);
        if rc < 0 { None } else { parse_dev_info(&buf) }
    }
}

/// `up` / `down` from HCI_UP; `unknown` when HCIGETDEVINFO could not be asked.
pub fn status_word(up: Option<bool>) -> &'static str {
    match up {
        None => "unknown",
        Some(true) => "up",
        Some(false) => "down",
    }
}

/// Every wanted `hci*` under `base`, with what the kernel says of each.
pub fn controllers(wanted: Option<&[String]>, base: &str) -> Vec<Controller> {
    let Ok(entries) = std::fs::read_dir(base) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("hci") && wanted.is_none_or(|w| w.iter().any(|x| x == n)))
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|adapter| {
            let mut address = std::fs::read_to_string(format!("{base}/{adapter}/address"))
                .map(|s| s.trim().to_ascii_uppercase())
                .unwrap_or_default();
            if address == NO_ADDRESS {
                address.clear();
            }
            let (mut up, mut info) = (None, None);
            if let Ok(id) = adapter[3..].parse::<u16>()
                && let Some((addr, is_up, rest)) = dev_info(id)
            {
                if address.is_empty() {
                    address = addr;
                }
                up = Some(is_up);
                info = Some(rest);
            }
            Controller { adapter, address, up, info }
        })
        .collect()
}

// ── The monitor channel: every HCI frame on every controller ────────────────

/// Monitor opcodes (`btmon`'s `BTSNOOP_OPCODE_*`).
pub mod opcode {
    pub const NEW_INDEX: u16 = 0;
    pub const DEL_INDEX: u16 = 1;
    pub const COMMAND: u16 = 2;
    pub const EVENT: u16 = 3;
    pub const ACL_TX: u16 = 4;
    pub const ACL_RX: u16 = 5;
    pub const SCO_TX: u16 = 6;
    pub const SCO_RX: u16 = 7;
    pub const ISO_TX: u16 = 18;
    pub const ISO_RX: u16 = 19;
}

/// What the monitor counted for one controller since this process started.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tally {
    pub commands: u64,
    pub events: u64,
    pub acl: u64,
    pub sco: u64,
    pub iso: u64,
    pub adv_reports: u64,
}

/// One peer's last raw advertising report.
#[derive(Debug, Clone, PartialEq)]
pub struct RawAdv {
    /// `hci0` — the controller that heard it.
    pub adapter: String,
    pub address: String,
    /// `public` / `random` (LE address type 0/1; 2/3 are resolved identities).
    pub address_type: &'static str,
    pub rssi: i8,
    pub event_type: u16,
    /// The advertising data, hex.
    pub data: String,
    pub count: u64,
    pub seen: Instant,
}

/// The monitor's book: tallies per controller, the last report per address.
#[derive(Debug, Default)]
pub struct RawBook {
    pub tally: BTreeMap<String, Tally>,
    pub adv: BTreeMap<String, RawAdv>,
}

fn le_address_type(t: u8) -> &'static str {
    match t {
        0 => "public",
        1 => "random",
        2 => "public-identity",
        3 => "random-identity",
        _ => "unknown",
    }
}

fn hex(raw: &[u8]) -> String {
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

/// The LE advertising reports in one HCI event, as (address, address type,
/// rssi, event type, data). Legacy (subevent 0x02) only when it carries one
/// report — the spec lays several out column-wise; extended (0x0D) in full.
pub fn adv_reports(event: &[u8]) -> Vec<(String, &'static str, i8, u16, Vec<u8>)> {
    let mut out = Vec::new();
    // event code, parameter length, subevent, num_reports
    if event.len() < 4 || event[0] != 0x3e {
        return out;
    }
    let body = &event[2..];
    match body[0] {
        0x02 if body[1] == 1 => {
            // event_type, addr_type, addr[6], data_len, data, rssi
            let r = &body[2..];
            if r.len() < 9 {
                return out;
            }
            let len = r[8] as usize;
            if r.len() < 9 + len + 1 {
                return out;
            }
            out.push((bdaddr_text(&r[2..8]), le_address_type(r[1]), r[9 + len] as i8, r[0] as u16, r[9..9 + len].to_vec()));
        }
        0x0d => {
            let mut r = &body[2..];
            for _ in 0..body[1] {
                // event_type(2) addr_type addr[6] phy1 phy2 sid tx_power rssi interval(2)
                // direct_type direct[6] data_len data
                if r.len() < 24 {
                    break;
                }
                let len = r[23] as usize;
                if r.len() < 24 + len {
                    break;
                }
                out.push((
                    bdaddr_text(&r[3..9]),
                    le_address_type(r[2]),
                    r[13] as i8,
                    u16::from_le_bytes([r[0], r[1]]),
                    r[24..24 + len].to_vec(),
                ));
                r = &r[24 + len..];
            }
        }
        _ => {}
    }
    out
}

impl RawBook {
    /// Account one monitor frame: `op` and `index` from its header, `data` after it.
    pub fn observe(&mut self, op: u16, index: u16, data: &[u8], now: Instant) {
        if index == HCI_DEV_NONE {
            return;
        }
        let adapter = format!("hci{index}");
        let tally = self.tally.entry(adapter.clone()).or_default();
        match op {
            opcode::COMMAND => tally.commands += 1,
            opcode::EVENT => tally.events += 1,
            opcode::ACL_TX | opcode::ACL_RX => tally.acl += 1,
            opcode::SCO_TX | opcode::SCO_RX => tally.sco += 1,
            opcode::ISO_TX | opcode::ISO_RX => tally.iso += 1,
            opcode::DEL_INDEX => {
                self.tally.remove(&adapter);
                return;
            }
            _ => return,
        }
        if op != opcode::EVENT {
            return;
        }
        for (address, address_type, rssi, event_type, payload) in adv_reports(data) {
            if address.is_empty() {
                continue;
            }
            if let Some(t) = self.tally.get_mut(&adapter) {
                t.adv_reports += 1;
            }
            let count = self.adv.get(&address).map_or(0, |a| a.count) + 1;
            self.adv.insert(
                address.clone(),
                RawAdv { adapter: adapter.clone(), address, address_type, rssi, event_type, data: hex(&payload), count, seen: now },
            );
        }
    }

    /// Forget reports older than `keep`, so the book stays the size of the room.
    pub fn prune(&mut self, now: Instant, keep: std::time::Duration) {
        self.adv.retain(|_, a| now.saturating_duration_since(a.seen) <= keep);
    }
}

/// The HCI monitor socket.
pub struct Monitor {
    fd: i32,
}

impl Monitor {
    /// Bind the monitor channel. Needs CAP_NET_RAW; the error says which step failed.
    pub fn open() -> Result<Monitor, String> {
        // SAFETY: socket + bind with a correctly sized sockaddr_hci.
        unsafe {
            let fd = libc::socket(AF_BLUETOOTH, libc::SOCK_RAW | libc::SOCK_CLOEXEC, BTPROTO_HCI);
            if fd < 0 {
                return Err(format!("no HCI socket: {}", std::io::Error::last_os_error()));
            }
            // struct sockaddr_hci { sa_family_t family; unsigned short dev; unsigned short channel; }
            let addr: [u16; 3] = [AF_BLUETOOTH as u16, HCI_DEV_NONE, HCI_CHANNEL_MONITOR];
            let rc = libc::bind(fd, addr.as_ptr() as *const libc::sockaddr, std::mem::size_of_val(&addr) as u32);
            if rc < 0 {
                let e = std::io::Error::last_os_error();
                libc::close(fd);
                return Err(format!("monitor channel refused ({e}) — CAP_NET_RAW missing?"));
            }
            Ok(Monitor { fd })
        }
    }

    /// One frame: (opcode, index, payload). Blocks.
    pub fn next(&self, buf: &mut [u8]) -> Result<(u16, u16, usize), String> {
        // SAFETY: read into a buffer we own, bounded by its length.
        let n = unsafe { libc::read(self.fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
        if n < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let n = n as usize;
        if n < 6 {
            return Ok((u16::MAX, HCI_DEV_NONE, 0));
        }
        // struct hci_mon_hdr { __le16 opcode; __le16 index; __le16 len; }, read
        // before the payload is moved down over it.
        let (op, index) = (u16_at(buf, 0), u16_at(buf, 2));
        let len = (u16_at(buf, 4) as usize).min(n - 6);
        buf.copy_within(6..6 + len, 0);
        Ok((op, index, len))
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        // SAFETY: closing the fd this struct owns.
        unsafe {
            libc::close(self.fd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info_frame(flags: u32) -> Vec<u8> {
        let mut f = vec![0u8; HCI_DEV_INFO_SIZE];
        f[10..16].copy_from_slice(&[0xFF, 0xEE, 0xDD, 0xCC, 0xBB, 0xAA]);
        f[16..20].copy_from_slice(&flags.to_le_bytes());
        f[20] = 1; // usb
        f[52 + 12..52 + 16].copy_from_slice(&7u32.to_le_bytes()); // evt_rx
        f
    }

    #[test]
    fn hci_dev_info_decodes_address_flags_bus_and_stats() {
        let (addr, up, info) = parse_dev_info(&info_frame(HCI_UP | HCI_RUNNING)).unwrap();
        assert_eq!(addr, "AA:BB:CC:DD:EE:FF");
        assert!(up);
        assert_eq!(info.bus, "usb");
        assert_eq!(info.evt_rx, 7);
        assert!(!parse_dev_info(&info_frame(0)).unwrap().1);
        assert!(parse_dev_info(&[0u8; 10]).is_none());
    }

    #[test]
    fn the_all_zero_address_is_not_an_address() {
        assert_eq!(bdaddr_text(&[0; 6]), "");
        assert_eq!(status_word(None), "unknown");
    }

    #[test]
    fn adapter_filter_reads_a_list() {
        assert_eq!(adapter_filter("*"), None);
        assert_eq!(adapter_filter(""), None);
        assert_eq!(adapter_filter(" hci0, hci1 "), Some(vec!["hci0".into(), "hci1".into()]));
    }

    #[test]
    fn a_legacy_and_an_extended_advertising_report_are_read() {
        // LE Meta, adv report, 1 report: ADV_IND, random, addr, 3 data bytes, rssi -60
        let mut legacy = vec![0x3e, 0, 0x02, 1, 0x00, 0x01, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 3, 0x02, 0x01, 0x06, (-60i8) as u8];
        legacy[1] = (legacy.len() - 2) as u8;
        let r = adv_reports(&legacy);
        assert_eq!(r, vec![("11:22:33:44:55:66".into(), "random", -60, 0, vec![2, 1, 6])]);

        let mut ext = vec![0x3e, 0, 0x0d, 1, 0x13, 0x00, 0x00, 1, 2, 3, 4, 5, 6, 1, 0, 0xff, 0x7f, (-71i8) as u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0xaa, 0xbb];
        ext[1] = (ext.len() - 2) as u8;
        let r = adv_reports(&ext);
        assert_eq!(r, vec![("06:05:04:03:02:01".into(), "public", -71, 0x13, vec![0xaa, 0xbb])]);
    }

    #[test]
    fn the_book_tallies_frames_and_keeps_the_last_report_per_address() {
        let mut book = RawBook::default();
        let now = Instant::now();
        let mut legacy = vec![0x3e, 0, 0x02, 1, 0x00, 0x00, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0, (-50i8) as u8];
        legacy[1] = (legacy.len() - 2) as u8;
        book.observe(opcode::COMMAND, 0, &[], now);
        book.observe(opcode::EVENT, 0, &legacy, now);
        book.observe(opcode::EVENT, 0, &legacy, now);
        book.observe(opcode::ACL_RX, 0, &[], now);
        let t = &book.tally["hci0"];
        assert_eq!((t.commands, t.events, t.acl, t.adv_reports), (1, 2, 1, 2));
        assert_eq!(book.adv["11:22:33:44:55:66"].count, 2);
        book.prune(now + std::time::Duration::from_secs(120), std::time::Duration::from_secs(60));
        assert!(book.adv.is_empty());
    }
}
