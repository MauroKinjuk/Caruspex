//! Vehicle packs: JSON descriptions of a vehicle behind the simulated ELM327.

mod load;
mod model;
mod signal;
mod vehicle;

use std::path::Path;
use std::sync::Arc;

pub use model::{Protocol, VehiclePack};
pub use vehicle::{BusReply, PackRuntime, Source};

/// A built-in pack shipped with the program.
pub struct BuiltinPack {
    pub id: &'static str,
    pub json: &'static str,
}

const BUILTIN: &[BuiltinPack] = &[
    BuiltinPack {
        id: "j1850-pwm-no-vin",
        json: include_str!("../../packs/j1850-pwm-no-vin.json"),
    },
    BuiltinPack {
        id: "j1850-vpw",
        json: include_str!("../../packs/j1850-vpw.json"),
    },
    BuiltinPack {
        id: "iso9141-no-vin",
        json: include_str!("../../packs/iso9141-no-vin.json"),
    },
    BuiltinPack {
        id: "can29-two-units",
        json: include_str!("../../packs/can29-two-units.json"),
    },
];

impl VehiclePack {
    /// Reads a pack from JSON text.
    pub fn from_json(text: &str) -> Result<VehiclePack, String> {
        load::parse_pack(text)
    }

    /// Reads a pack from a file.
    pub fn from_path(path: impl AsRef<Path>) -> Result<VehiclePack, String> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        load::parse_pack(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Loads a built-in pack by id, or a pack file when `id_or_path` is a path.
    pub fn load(id_or_path: &str) -> Result<Arc<VehiclePack>, String> {
        if let Some(pack) = builtin_checked(id_or_path) {
            return pack;
        }
        Ok(Arc::new(VehiclePack::from_path(id_or_path)?))
    }
}

/// The built-in packs.
pub fn builtin_packs() -> &'static [BuiltinPack] {
    BUILTIN
}

/// A built-in pack by id. None when no built-in pack has this id; a
/// built-in pack that does not load is an error, not a missing pack.
pub fn builtin(id: &str) -> Option<Arc<VehiclePack>> {
    match builtin_checked(id) {
        Some(Ok(pack)) => Some(pack),
        Some(Err(_)) | None => None,
    }
}

/// A built-in pack by id, with the loader error when it does not load.
pub fn builtin_checked(id: &str) -> Option<Result<Arc<VehiclePack>, String>> {
    let found = BUILTIN.iter().find(|p| p.id == id)?;
    Some(
        VehiclePack::from_json(found.json)
            .map(Arc::new)
            .map_err(|e| format!("built-in pack {id}: {e}")),
    )
}

/// SAE J1850 CRC-8 (polynomial 0x1D, init 0xFF, xorout 0xFF).
pub fn j1850_crc(data: &[u8]) -> u8 {
    let mut crc = 0xFFu8;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            if crc & 0x80 != 0 {
                crc = (crc << 1) ^ 0x1D;
            } else {
                crc <<= 1;
            }
        }
    }
    crc ^ 0xFF
}

/// K-line checksum: the sum of the bytes modulo 256.
pub fn kline_checksum(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |a, b| a.wrapping_add(*b))
}
