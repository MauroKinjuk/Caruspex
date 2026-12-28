//! Vehicle packs: JSON descriptions of a vehicle behind the simulated ELM327.

mod load;
mod model;
mod signal;
mod vehicle;

use std::path::Path;
use std::sync::Arc;

pub use load::{LoadedPack, PackErrors, PackProblem};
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
        // The size is checked before the file is read, so a huge file is
        // never loaded into memory.
        let size = std::fs::metadata(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .len();
        if size > load::MAX_PACK_BYTES as u64 {
            return Err(format!("{}: pack file is larger than 1 MB", path.display()));
        }
        let text = {
            use std::io::Read;
            let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let mut bytes = Vec::new();
            file.take(load::MAX_PACK_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            if bytes.len() > load::MAX_PACK_BYTES {
                return Err(format!("{}: pack file is larger than 1 MB", path.display()));
            }
            String::from_utf8(bytes).map_err(|e| format!("{}: {e}", path.display()))?
        };
        load::parse_pack(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Reads a pack from JSON text. With accept_problems, a pack whose
    /// problems all have a repair is returned with the list of repairs;
    /// otherwise, and whenever a problem cannot be repaired, the error lists
    /// every problem.
    pub fn from_json_with(text: &str, accept_problems: bool) -> Result<LoadedPack, PackErrors> {
        load::parse_pack_with(text, accept_problems)
    }

    /// Reads a pack from a file, as from_json_with does for text.
    pub fn from_path_with(
        path: impl AsRef<Path>,
        accept_problems: bool,
    ) -> Result<LoadedPack, PackErrors> {
        let path = path.as_ref();
        let text = match Self::read_pack_file(path) {
            Ok(text) => text,
            Err(message) => {
                return Err(PackErrors {
                    problems: vec![PackProblem {
                        path: path.display().to_string(),
                        message,
                        repair: None,
                    }],
                    insisted: accept_problems,
                });
            }
        };
        load::parse_pack_with(&text, accept_problems).map_err(|mut e| {
            for problem in &mut e.problems {
                problem.path = format!("{}: {}", path.display(), problem.path);
            }
            e
        })
    }

    fn read_pack_file(path: &Path) -> Result<String, String> {
        use std::io::Read;
        // The size is checked before the file is read, so a huge file is
        // never loaded into memory.
        let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
        if size > load::MAX_PACK_BYTES as u64 {
            return Err("pack file is larger than 1 MB".to_string());
        }
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(load::MAX_PACK_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > load::MAX_PACK_BYTES {
            return Err("pack file is larger than 1 MB".to_string());
        }
        String::from_utf8(bytes).map_err(|e| e.to_string())
    }

    /// Loads a built-in pack by id, or a pack file when `id_or_path` is a path.
    pub fn load(id_or_path: &str) -> Result<Arc<VehiclePack>, String> {
        Self::load_with(id_or_path, false).map(|loaded| Arc::new(loaded.pack))
    }

    /// Loads a built-in pack by id, or a pack file when id_or_path is a path.
    /// accept_problems lets a pack with repairable problems run, repaired;
    /// the repaired problems are returned with it. A built-in pack is part of
    /// the program and is never repaired.
    pub fn load_with(id_or_path: &str, accept_problems: bool) -> Result<LoadedPack, String> {
        if BUILTIN.iter().any(|p| p.id == id_or_path) {
            let pack = builtin_checked(id_or_path).expect("built-in pack")?;
            return Ok(LoadedPack {
                pack: (*pack).clone(),
                problems: Vec::new(),
            });
        }
        Self::from_path_with(id_or_path, accept_problems).map_err(|e| e.to_string())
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
