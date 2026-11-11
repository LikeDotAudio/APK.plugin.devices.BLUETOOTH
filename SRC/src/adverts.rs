// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! What an advertisement's maker-specific bytes say — only where a published
//! format says it (ROAD-3636). Everything else stays raw on the
//! `manufacturer` / `service_data` leaves.
//!
//! * **Apple (company 0x004c).** The data is a run of type-length-value
//!   messages. iBeacon (type 0x02, length 0x15) is Apple's own published
//!   format: proximity UUID, major, minor, measured power. The other message
//!   types are named as the published Continuity studies name them (Martin et
//!   al., "Handoff All Your Privacy", PoPETs 2019; Celosia & Cunche, PoPETs
//!   2020) — the type byte only; their payloads are not decoded.
//! * **Google Fast Pair (service data, UUID 0xfe2c).** Google's Fast Pair
//!   specification: while the device is discoverable the service data is its
//!   24-bit model id; otherwise it carries account-key data, said as such.

/// Apple's company id in ManufacturerData.
pub const APPLE: u16 = 0x004c;
/// The Fast Pair service UUID (a member UUID, Google LLC).
pub const FAST_PAIR: u16 = 0xfe2c;

/// A Continuity message type as the published studies name it.
fn continuity_name(ty: u8) -> Option<&'static str> {
    Some(match ty {
        0x02 => "iBeacon",
        0x03 => "AirPrint",
        0x05 => "AirDrop",
        0x06 => "HomeKit",
        0x07 => "Proximity Pairing",
        0x08 => "Hey Siri",
        0x09 => "AirPlay Target",
        0x0a => "AirPlay Source",
        0x0b => "Magic Switch",
        0x0c => "Handoff",
        0x0d => "Tethering Target",
        0x0e => "Tethering Source",
        0x0f => "Nearby Action",
        0x10 => "Nearby Info",
        0x12 => "Find My",
        _ => return None,
    })
}

/// Apple's messages, in order: `Nearby Info (0x10) · Handoff (0x0c)`. An
/// unnamed type stands as its byte. `None` when the data is not TLV-shaped.
pub fn apple_continuity(data: &[u8]) -> Option<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < data.len() {
        let (ty, len) = (data[i], data[i + 1] as usize);
        if i + 2 + len > data.len() {
            break;
        }
        out.push(match continuity_name(ty) {
            Some(n) => format!("{n} (0x{ty:02x})"),
            None => format!("0x{ty:02x}"),
        });
        i += 2 + len;
    }
    (!out.is_empty()).then(|| out.join(" · "))
}

/// iBeacon: `<uuid> major <n> minor <n> power <dBm>` (Apple's iBeacon format:
/// 0x02 0x15, 16-byte UUID, big-endian major and minor, signed power at 1 m).
pub fn ibeacon(data: &[u8]) -> Option<String> {
    if data.len() < 23 || data[0] != 0x02 || data[1] != 0x15 {
        return None;
    }
    let u: String = data[2..18].iter().map(|b| format!("{b:02x}")).collect();
    let uuid = format!("{}-{}-{}-{}-{}", &u[0..8], &u[8..12], &u[12..16], &u[16..20], &u[20..32]);
    let major = u16::from_be_bytes([data[18], data[19]]);
    let minor = u16::from_be_bytes([data[20], data[21]]);
    Some(format!("{uuid} major {major} minor {minor} power {}", data[22] as i8))
}

/// Fast Pair service data: the model id while discoverable (exactly three
/// bytes), else `not discoverable (account key data)`.
pub fn fast_pair(data: &[u8]) -> String {
    match data {
        [a, b, c] => format!("model 0x{a:02x}{b:02x}{c:02x}"),
        _ => "not discoverable (account key data)".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apple_messages_are_named_by_their_type_byte_only() {
        // Nearby Info (len 5) then Handoff (len 2), then an unnamed 0x01 (len 0).
        let d = [0x10, 0x05, 1, 2, 3, 4, 5, 0x0c, 0x02, 9, 9, 0x01, 0x00];
        assert_eq!(apple_continuity(&d).as_deref(), Some("Nearby Info (0x10) · Handoff (0x0c) · 0x01"));
        assert_eq!(apple_continuity(&[0x12, 0x19, 1]).as_deref(), None, "a length past the end is not a message");
    }

    #[test]
    fn an_ibeacon_is_decoded_as_apple_publishes_it() {
        let mut d = vec![0x02, 0x15];
        d.extend(0u8..16);
        d.extend([0x00, 0x01, 0x00, 0x02, 0xc5]);
        assert_eq!(ibeacon(&d).as_deref(), Some("00010203-0405-0607-0809-0a0b0c0d0e0f major 1 minor 2 power -59"));
        assert_eq!(ibeacon(&[0x10, 0x05]), None);
    }

    #[test]
    fn fast_pair_says_its_model_only_while_discoverable() {
        assert_eq!(fast_pair(&[0x0a, 0x0b, 0x0c]), "model 0x0a0b0c");
        assert_eq!(fast_pair(&[0x00, 0x60, 1, 2, 3, 4]), "not discoverable (account key data)");
    }
}
