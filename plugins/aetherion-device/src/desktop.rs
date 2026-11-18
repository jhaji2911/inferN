//! BLE central for pairing (desktop).
//!
//! A phone in pairing mode advertises a GATT service. The payload is larger than
//! a single ATT read (a default MTU leaves 20 usable bytes), so it is split
//! across numbered characteristics and reassembled here.

use btleplug::api::{Central, Manager as _, Peripheral as _, ScanFilter};
use btleplug::platform::Manager;
use serde_json::Value;
use std::time::Duration;
use uuid::Uuid;

use crate::ScanResult;

/// Service advertised by a device in pairing mode.
pub const SERVICE_UUID: Uuid = Uuid::from_u128(0xa1e00001_0000_1000_8000_00805f9b34fb);
/// First byte of every payload-chunk characteristic (`a1e00100`..`a1e001ff`).
const CHUNK_PREFIX: u32 = 0xa1e0_0100;
/// Payload bytes that fit a characteristic read at the default 23-byte MTU.
#[allow(dead_code)]
const CHUNK_SIZE: usize = 20;

/// Index of a payload-chunk characteristic, if this UUID is one.
pub fn chunk_index(uuid: Uuid) -> Option<u8> {
    let hi = (uuid.as_u128() >> 96) as u32;
    if hi & 0xffff_ff00 == CHUNK_PREFIX {
        Some((hi & 0xff) as u8)
    } else {
        None
    }
}

/// Reassemble a payload from `(index, bytes)` chunks. Gaps mean a lost read, so
/// the payload is rejected rather than silently truncated.
pub fn assemble(mut chunks: Vec<(u8, Vec<u8>)>) -> Option<Vec<u8>> {
    chunks.sort_by_key(|(index, _)| *index);
    let mut out = Vec::new();
    for (expected, (index, bytes)) in chunks.into_iter().enumerate() {
        if index as usize != expected {
            return None;
        }
        out.extend_from_slice(&bytes);
    }
    Some(out)
}

pub async fn scan(timeout: Duration) -> ScanResult {
    let fail = |error: String| ScanResult {
        devices: vec![],
        error: Some(error),
    };

    let manager = match Manager::new().await {
        Ok(manager) => manager,
        Err(e) => {
            return fail(format!(
                "Bluetooth is unavailable ({e}). On macOS, grant Bluetooth access when prompted."
            ))
        }
    };
    let central = match manager.adapters().await {
        Ok(adapters) if !adapters.is_empty() => adapters.into_iter().next().unwrap(),
        Ok(_) => return fail("No Bluetooth adapter found on this machine".into()),
        Err(e) => return fail(format!("Could not read the Bluetooth adapter: {e}")),
    };
    if let Err(e) = central.start_scan(ScanFilter::default()).await {
        return fail(format!(
            "Could not start a Bluetooth scan ({e}). Check that Bluetooth is on and Aetherion is allowed to use it."
        ));
    }
    tokio::time::sleep(timeout).await;

    let mut devices = Vec::new();
    let peripherals = central.peripherals().await.unwrap_or_default();
    let visible = peripherals.len();
    for peripheral in peripherals {
        let Ok(Some(props)) = peripheral.properties().await else {
            continue;
        };
        let by_service = props.services.contains(&SERVICE_UUID);
        let by_name = props
            .local_name
            .as_deref()
            .map(|n| n.to_ascii_lowercase().contains("aetherion"))
            .unwrap_or(false);
        if !by_service && !by_name {
            continue;
        }
        if peripheral.connect().await.is_err() {
            continue;
        }
        let _ = peripheral.discover_services().await;

        let mut chunks = Vec::new();
        for characteristic in peripheral.characteristics() {
            let Some(index) = chunk_index(characteristic.uuid) else {
                continue;
            };
            if let Ok(bytes) = peripheral.read(&characteristic).await {
                chunks.push((index, bytes));
            }
        }
        let _ = peripheral.disconnect().await;

        if let Some(bytes) = assemble(chunks) {
            if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
                devices.push(value);
            }
        }
    }
    let _ = central.stop_scan().await;

    // A peripheral can be reported more than once, so keep the first payload per
    // node id rather than showing the same phone twice.
    let mut seen = std::collections::HashSet::new();
    devices.retain(|device| match device.get("node_id").and_then(|id| id.as_str()) {
        Some(id) => seen.insert(id.to_string()),
        None => true,
    });

    let error = if devices.is_empty() && visible == 0 {
        Some("No Bluetooth devices were visible. Make sure the phone is advertising and nearby.".into())
    } else {
        None
    };
    ScanResult { devices, error }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(n: u32) -> Uuid {
        Uuid::from_u128(0xa1e0_0000_0000_1000_8000_00805f9b34fb | (n as u128) << 96)
    }

    #[test]
    fn recognises_chunk_characteristics() {
        assert_eq!(chunk_index(chunk(0x0100)), Some(0));
        assert_eq!(chunk_index(chunk(0x0107)), Some(7));
        assert_eq!(chunk_index(SERVICE_UUID), None);
        assert_eq!(
            chunk_index(Uuid::from_u128(0xa1e00002_0000_1000_8000_00805f9b34fb)),
            None
        );
    }

    #[test]
    fn reassembles_out_of_order_chunks() {
        let payload = b"{\"code\":\"123456\"}";
        let chunks: Vec<(u8, Vec<u8>)> = payload
            .chunks(CHUNK_SIZE)
            .enumerate()
            .map(|(i, bytes)| (i as u8, bytes.to_vec()))
            .rev()
            .collect();
        assert_eq!(assemble(chunks).unwrap(), payload);
    }

    #[test]
    fn rejects_a_missing_chunk() {
        let chunks = vec![(0u8, vec![1, 2]), (2, vec![3, 4])];
        assert!(assemble(chunks).is_none());
    }

    #[test]
    fn a_real_pairing_payload_needs_several_chunks() {
        let payload = serde_json::json!({
            "v": 1,
            "node_id": "6641ed80e1a532ab41048517e8d9387d0e1e872a4b6572cadfd429d123125a5e",
            "name": "phone",
            "addrs": ["192.168.1.37:7777"],
            "code": "123456",
        });
        let bytes = serde_json::to_vec(&payload).unwrap();
        assert!(
            bytes.len() > CHUNK_SIZE,
            "payload must exercise chunking: {} bytes",
            bytes.len()
        );
        let chunks: Vec<(u8, Vec<u8>)> = bytes
            .chunks(CHUNK_SIZE)
            .enumerate()
            .map(|(i, b)| (i as u8, b.to_vec()))
            .collect();
        assert_eq!(assemble(chunks).unwrap(), bytes);
    }
}

/// Listen for Bluetooth advertisements for `window`, without connecting to
/// anything, and return what each device broadcast: name, signal, service and
/// manufacturer data (hex). Thermometers put their readings there.
pub async fn scan_adverts(window: Duration) -> Result<Vec<Value>, String> {
    let manager = Manager::new().await.map_err(|e| format!("Bluetooth is unavailable ({e})"))?;
    let central = manager
        .adapters()
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .next()
        .ok_or("No Bluetooth adapter found on this machine")?;
    central.start_scan(ScanFilter::default()).await.map_err(|e| format!("Could not start a Bluetooth scan ({e})"))?;
    tokio::time::sleep(window).await;
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut out = Vec::new();
    for peripheral in central.peripherals().await.unwrap_or_default() {
        let Ok(Some(props)) = peripheral.properties().await else { continue };
        if props.service_data.is_empty() && props.manufacturer_data.is_empty() {
            continue;
        }
        let service_data: serde_json::Map<String, Value> = props.service_data.iter().map(|(uuid, data)| (uuid.to_string(), Value::String(hex(data)))).collect();
        let manufacturer_data: serde_json::Map<String, Value> = props.manufacturer_data.iter().map(|(id, data)| (id.to_string(), Value::String(hex(data)))).collect();
        out.push(serde_json::json!({
            "id": peripheral.id().to_string(),
            "name": props.local_name,
            "rssi": props.rssi,
            "service_data": service_data,
            "manufacturer_data": manufacturer_data,
        }));
    }
    let _ = central.stop_scan().await;
    Ok(out)
}
