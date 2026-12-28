use caruspex_link::Transport;
use caruspex_link::ble::BleTransport;
use caruspex_link::ble_gatt::NotOpened;
use caruspex_link::bluetooth::{BleDevice, bluetooth_kinds, scan_bluetooth_devices};
use caruspex_link::bt_classic::RfcommTransport;

use crate::rows::BleDeviceRow;

/// LE and classic devices (paired or in range), OBD adapters first.
pub(crate) fn scan(milliseconds: i32) -> (Vec<BleDeviceRow>, String) {
    match scan_bluetooth_devices(milliseconds.max(0) as u64) {
        Ok(devices) => (
            devices.iter().map(BleDeviceRow::from).collect(),
            String::new(),
        ),
        Err(error) => (Vec::new(), error),
    }
}

/// The devices of a six second search that look like OBD adapters, and how
/// many others there were.
pub(crate) fn candidates() -> Result<(Vec<BleDevice>, usize), String> {
    let mut found = scan_bluetooth_devices(6000)?;
    let all = found.len();
    found.retain(|d| d.score >= 3);
    let others = all - found.len();
    Ok((found, others))
}

pub(crate) fn device(id: &str, name: &str, kinds: i32) -> BleDevice {
    let mut d = BleDevice {
        id: id.to_string(),
        name: name.to_string(),
        low_energy: kinds & 1 != 0,
        classic: kinds & 2 != 0,
        ..BleDevice::default()
    };
    if !d.low_energy && !d.classic {
        d.low_energy = true;
    }
    d
}

/// The way to the adapter, its channel and the services of the device.
pub(crate) fn open(d: &BleDevice) -> Result<(Box<dyn Transport>, String, String), NotOpened> {
    let transport = BleTransport::open(d)?;
    let profile = transport.profile().to_string();
    let services = transport.services().to_string();
    Ok((Box::new(transport), profile, services))
}

/// The serial port of a classic adapter (RFCOMM), without a COM port.
pub(crate) fn open_classic(d: &BleDevice) -> Result<Box<dyn Transport>, String> {
    Ok(Box::new(RfcommTransport::open(d)?))
}

pub(crate) fn kinds(d: &BleDevice) -> i32 {
    bluetooth_kinds(d)
}
