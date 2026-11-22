//! Sensors that broadcast their readings over Bluetooth, read without pairing.
//!
//! Many cheap thermometers put the current temperature in every Bluetooth
//! advertisement. Whichever device scans hands the raw advertisements to its
//! node; this module decodes the common open formats:
//!
//! - BTHome v2 (service data 0xFCD2): an open standard used by Shelly, ESPHome
//!   and custom firmware;
//! - ATC1441 and pvvx custom firmware (service data 0x181A), common on Xiaomi
//!   LYWSD03MMC thermometers;
//! - Govee H5072/H5075 (manufacturer data 0xEC88).
//!
//! Encrypted payloads are skipped; their readings need the device's key.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// One advertisement as a scanner saw it. Service data is keyed by the
/// service's 128-bit UUID string, manufacturer data by company id; payloads
/// are hex.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Advert {
    /// The scanner's id for the device (a MAC address, or an OS-assigned id).
    pub id: String,
    pub name: Option<String>,
    pub rssi: Option<i16>,
    pub service_data: HashMap<String, String>,
    pub manufacturer_data: HashMap<u16, String>,
}

/// A decoded reading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensorReading {
    pub id: String,
    pub name: Option<String>,
    /// bthome, atc1441, pvvx or govee.
    pub format: String,
    pub temperature_c: f64,
    pub humidity: Option<f64>,
    pub battery: Option<u8>,
    pub rssi: Option<i16>,
}

fn uuid16(short: u16) -> String {
    format!("0000{short:04x}-0000-1000-8000-00805f9b34fb")
}

fn hex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

/// Decode an advertisement, if it carries a reading in a known format.
pub fn decode(advert: &Advert) -> Option<SensorReading> {
    let service = |short: u16| advert.service_data.iter().find(|(uuid, _)| uuid.eq_ignore_ascii_case(&uuid16(short))).and_then(|(_, data)| hex(data));
    let reading = |format: &str, temperature_c: f64, humidity: Option<f64>, battery: Option<u8>| SensorReading {
        id: advert.id.clone(),
        name: advert.name.clone(),
        format: format.into(),
        temperature_c: (temperature_c * 100.0).round() / 100.0,
        humidity: humidity.map(|h| (h * 10.0).round() / 10.0),
        battery,
        rssi: advert.rssi,
    };
    if let Some(data) = service(0xFCD2) {
        if let Some((t, h, b)) = bthome(&data) {
            return Some(reading("bthome", t, h, b));
        }
    }
    if let Some(data) = service(0x181A) {
        if let Some((format, t, h, b)) = atc(&data) {
            return Some(reading(format, t, h, b));
        }
    }
    if let Some(data) = advert.manufacturer_data.get(&0xEC88).and_then(|d| hex(d)) {
        if let Some((t, h, b)) = govee(&data) {
            return Some(reading("govee", t, h, b));
        }
    }
    None
}

/// BTHome v2: a device-info byte, then (object id, value) pairs.
fn bthome(data: &[u8]) -> Option<(f64, Option<f64>, Option<u8>)> {
    let info = *data.first()?;
    let encrypted = info & 0x01 != 0;
    let version = info >> 5;
    if encrypted || version != 2 {
        return None;
    }
    let (mut temperature, mut humidity, mut battery) = (None, None, None);
    let mut i = 1;
    while i < data.len() {
        let id = data[i];
        // Object sizes from the BTHome v2 spec, for the ids worth reading or skipping.
        let size = match id {
            0x00 | 0x01 | 0x09 | 0x0F | 0x10 | 0x11 | 0x15..=0x2D | 0x2E | 0x2F | 0x46 | 0x57 | 0x58 | 0x60 => 1,
            0x02 | 0x03 | 0x06 | 0x07 | 0x08 | 0x0C | 0x0D | 0x0E | 0x12 | 0x13 | 0x14 | 0x3D | 0x3F | 0x40 | 0x41 | 0x43 | 0x44 | 0x45 | 0x47 | 0x48 | 0x4A | 0x51 | 0x52 | 0x56 | 0x5A | 0x5E | 0x5F => 2,
            0x04 | 0x05 | 0x0A | 0x0B | 0x42 | 0x49 | 0x4B => 3,
            0x3E | 0x4C | 0x4D | 0x4E | 0x4F | 0x50 | 0x55 | 0x5B | 0x5C | 0x5D => 4,
            _ => break, // Unknown object: its size is unknown, stop here.
        };
        let value = data.get(i + 1..i + 1 + size)?;
        match id {
            0x01 => battery = Some(value[0]),
            0x02 => temperature = Some(i16::from_le_bytes([value[0], value[1]]) as f64 * 0.01),
            0x45 => temperature = Some(i16::from_le_bytes([value[0], value[1]]) as f64 * 0.1),
            0x57 => temperature = Some(value[0] as i8 as f64),
            0x58 => temperature = Some(value[0] as i8 as f64 * 0.35),
            0x03 => humidity = Some(u16::from_le_bytes([value[0], value[1]]) as f64 * 0.01),
            0x2E => humidity = Some(value[0] as f64),
            _ => {}
        }
        i += 1 + size;
    }
    temperature.map(|t| (t, humidity, battery))
}

/// ATC1441 (13 bytes, big-endian) and pvvx (15 bytes, little-endian) custom
/// firmware, both under service 0x181A.
fn atc(data: &[u8]) -> Option<(&'static str, f64, Option<f64>, Option<u8>)> {
    match data.len() {
        13 => {
            let t = i16::from_be_bytes([data[6], data[7]]) as f64 * 0.1;
            Some(("atc1441", t, Some(data[8] as f64), Some(data[9])))
        }
        15 | 16 => {
            let t = i16::from_le_bytes([data[6], data[7]]) as f64 * 0.01;
            let h = u16::from_le_bytes([data[8], data[9]]) as f64 * 0.01;
            Some(("pvvx", t, Some(h), Some(data[12])))
        }
        _ => None,
    }
}

/// Govee H5072/H5075: three bytes packing temperature and humidity.
fn govee(data: &[u8]) -> Option<(f64, Option<f64>, Option<u8>)> {
    if data.len() < 5 {
        return None;
    }
    let raw = ((data[1] as u32) << 16) | ((data[2] as u32) << 8) | data[3] as u32;
    let negative = raw & 0x80_0000 != 0;
    let raw = raw & 0x7F_FFFF;
    let t = (raw / 1000) as f64 / 10.0;
    let h = (raw % 1000) as f64 / 10.0;
    Some((if negative { -t } else { t }, Some(h), Some(data[4])))
}

/// Encode a BTHome v2 temperature advertisement payload (for a phone that
/// stands in for a thermometer in tests and demos).
pub fn bthome_payload(temperature_c: f64, battery: u8, packet: u8) -> Vec<u8> {
    let t = (temperature_c * 100.0).round() as i16;
    let [lo, hi] = t.to_le_bytes();
    vec![0x40, 0x00, packet, 0x01, battery, 0x02, lo, hi]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn advert(service: Option<(u16, &str)>, manufacturer: Option<(u16, &str)>) -> Advert {
        Advert {
            id: "AA:BB".into(),
            name: Some("sensor".into()),
            rssi: Some(-60),
            service_data: service.map(|(u, d)| (uuid16(u), d.to_string())).into_iter().collect(),
            manufacturer_data: manufacturer.map(|(c, d)| (c, d.to_string())).into_iter().collect(),
        }
    }

    #[test]
    fn bthome_temperature_humidity_and_battery() {
        // Packet id 9, battery 97 % (0x61), 25.06 °C (0x09CA), 50.55 % (0x13BF).
        let r = decode(&advert(Some((0xFCD2, "400009016102ca0903bf13")), None)).expect("decoded");
        assert_eq!(r.format, "bthome");
        assert_eq!(r.temperature_c, 25.06);
        assert_eq!(r.humidity, Some(50.6));
        assert_eq!(r.battery, Some(97));
    }

    #[test]
    fn bthome_round_trips_what_a_phone_broadcasts() {
        for t in [4.6, -18.25, 9.2, 0.0] {
            let payload: String = bthome_payload(t, 88, 3).iter().map(|b| format!("{b:02x}")).collect();
            let r = decode(&advert(Some((0xFCD2, &payload)), None)).unwrap();
            assert_eq!(r.temperature_c, t);
            assert_eq!(r.battery, Some(88));
        }
    }

    #[test]
    fn bthome_encrypted_is_skipped() {
        assert!(decode(&advert(Some((0xFCD2, "41000902ca09")), None)).is_none());
    }

    #[test]
    fn pvvx_and_atc1441() {
        // pvvx: MAC (reversed), 21.39 °C, 52.37 %, 2.987 V, 87 %, counter, flags.
        let pvvx = "ffeeddccbbaa5b0874148b0b57a504";
        let r = decode(&advert(Some((0x181A, pvvx)), None)).unwrap();
        assert_eq!((r.format.as_str(), r.temperature_c, r.humidity, r.battery), ("pvvx", 21.39, Some(52.4), Some(87)));
        // ATC1441: MAC, 23.4 °C (0x00EA), 56 %, 91 %, 2.9 V, counter.
        let atc = "a4c138aabbcc00ea385b0b5401";
        let r = decode(&advert(Some((0x181A, atc)), None)).unwrap();
        assert_eq!((r.format.as_str(), r.temperature_c, r.humidity, r.battery), ("atc1441", 23.4, Some(56.0), Some(91)));
    }

    #[test]
    fn govee_positive_and_negative() {
        // 0x0386A1 = 231073 → 23.1 °C, 7.3 %; battery 100.
        let r = decode(&advert(None, Some((0xEC88, "000386a16400")))).unwrap();
        assert_eq!((r.temperature_c, r.humidity, r.battery), (23.1, Some(7.3), Some(100)));
        // Sign bit set: −5.2 °C.
        let raw = 0x80_0000u32 | 52_450;
        let data = format!("00{:06x}5000", raw);
        assert_eq!(decode(&advert(None, Some((0xEC88, &data)))).unwrap().temperature_c, -5.2);
    }

    #[test]
    fn unrelated_adverts_are_ignored() {
        assert!(decode(&advert(Some((0x180F, "64")), None)).is_none());
        assert!(decode(&Advert::default()).is_none());
    }
}
