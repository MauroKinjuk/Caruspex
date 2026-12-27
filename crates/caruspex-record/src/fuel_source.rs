//! Protocol-aware fuel level source catalog and discovery.
//!
//! Reference: `docs/non-sae-fuel-sources.md`.
//!
//! Discovery runs only when a vehicle is added to the Garage. It filters
//! candidates by the active OBD protocol, checks standard 012F first,
//! then unambiguous manufacturer percentage and litres sources, then
//! collision candidates (using reply length, responding ECU, marker PIDs,
//! and plausible value ranges), and finally the raw voltage sender fallback
//! only when no percentage or litres source answered.

use caruspex_data::pids::PidCategory;

use crate::{CustomPid, TorqueEquation};

/// Conventional per-car lookup table name used for fuel linearization.
pub const FUEL_LEVEL_TABLE_NAME: &str = "fuel_level";

/// Active OBD-II link protocol, parsed from ELM327 ATDPN.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObdProtocol {
    /// ISO 15765-4 11-bit CAN (ATDPN 6, 8, B).
    Can11,
    /// ISO 15765-4 29-bit CAN (ATDPN 7, 9, C, A).
    Can29,
    /// SAE J1850 PWM (ATDPN 1).
    J1850Pwm,
    /// SAE J1850 VPW (ATDPN 2).
    J1850Vpw,
    /// ISO 9141-2 K-line (ATDPN 3).
    Iso9141,
    /// ISO 14230-4 KWP2000 K-line (ATDPN 4, 5).
    Kwp2000,
    /// Protocol unknown or not yet determined.
    Unknown,
}

impl ObdProtocol {
    /// Parses an ELM327 ATDPN reply such as "6", "A6", "1", or "A7".
    pub fn from_atdpn(raw: &str) -> Self {
        let trimmed = raw.trim().to_ascii_uppercase();
        if trimmed.is_empty() {
            return Self::Unknown;
        }
        let code = if trimmed.len() >= 2 && trimmed.starts_with('A') {
            trimmed.as_bytes()[1] as char
        } else {
            trimmed.as_bytes()[0] as char
        };
        match code {
            '1' => Self::J1850Pwm,
            '2' => Self::J1850Vpw,
            '3' => Self::Iso9141,
            '4' | '5' => Self::Kwp2000,
            '6' | '8' | 'B' => Self::Can11,
            '7' | '9' | 'A' | 'C' => Self::Can29,
            _ => Self::Unknown,
        }
    }

    /// True on ISO 15765-4 CAN (11-bit or 29-bit).
    pub const fn is_can(self) -> bool {
        matches!(self, Self::Can11 | Self::Can29)
    }

    /// Whether a candidate targeting bus can be queried on this protocol.
    pub const fn supports_bus(self, bus: CandidateBus) -> bool {
        match bus {
            CandidateBus::Any => true,
            CandidateBus::Can11 => matches!(self, Self::Can11),
            CandidateBus::Can29 => matches!(self, Self::Can29),
            CandidateBus::J1850Pwm => matches!(self, Self::J1850Pwm),
            CandidateBus::J1850Vpw => matches!(self, Self::J1850Vpw),
            CandidateBus::KLine => matches!(self, Self::Iso9141 | Self::Kwp2000),
            CandidateBus::LegacyAny => matches!(
                self,
                Self::J1850Pwm | Self::J1850Vpw | Self::Iso9141 | Self::Kwp2000
            ),
        }
    }
}

/// Bus family a fuel candidate header requires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateBus {
    Any,
    Can11,
    Can29,
    J1850Pwm,
    J1850Vpw,
    KLine,
    LegacyAny,
}

/// Physical unit reported by a fuel source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FuelUnit {
    Percent,
    Litres,
    Volts,
    Unitless,
}

impl FuelUnit {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Percent => "percent",
            Self::Litres => "litres",
            Self::Volts => "volts",
            Self::Unitless => "unitless",
        }
    }

    pub const fn display_unit(self) -> &'static str {
        match self {
            Self::Percent => "%",
            Self::Litres => "l",
            Self::Volts => "V",
            Self::Unitless => "",
        }
    }

    pub fn from_str_name(s: &str) -> Option<Self> {
        match s {
            "percent" => Some(Self::Percent),
            "litres" => Some(Self::Litres),
            "volts" => Some(Self::Volts),
            "unitless" => Some(Self::Unitless),
            _ => None,
        }
    }
}

/// Classification of a candidate in the fuel source catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FuelCandidateKind {
    Standard012f,
    UnambiguousPercent,
    UnambiguousLitres,
    CollisionAuto,
    CollisionConfirm,
    RawVoltageSender,
}

/// Static catalog entry for a known fuel level PID.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FuelCandidate {
    pub id: &'static str,
    pub label: &'static str,
    pub bus: CandidateBus,
    pub header: &'static str,
    pub request: &'static str,
    pub unit: FuelUnit,
    pub kind: FuelCandidateKind,
    pub equation: &'static str,
    pub linearized_equation: &'static str,
    pub default_identity_table: [[f64; 2]; 2],
    pub min_bytes: usize,
}

const ID_BYTE: [[f64; 2]; 2] = [[0.0, 0.0], [255.0, 255.0]];
const ID_U16: [[f64; 2]; 2] = [[0.0, 0.0], [65535.0, 65535.0]];
const ID_I16: [[f64; 2]; 2] = [[-32768.0, -32768.0], [32767.0, 32767.0]];
const ID_PCT: [[f64; 2]; 2] = [[0.0, 0.0], [100.0, 100.0]];
const ID_NISSAN_V: [[f64; 2]; 2] = [[0.0, 0.0], [10.2, 10.2]];

/// Standard SAE J1979 Mode 01 PID 2F fuel tank level (%).
pub const STANDARD_012F: FuelCandidate = FuelCandidate {
    id: "sae_012f",
    label: "012F (SAE %)",
    bus: CandidateBus::Any,
    header: "",
    request: "012F",
    unit: FuelUnit::Percent,
    kind: FuelCandidateKind::Standard012f,
    equation: "[012F]",
    linearized_equation: "INTERP([012F]:'fuel_level')",
    default_identity_table: ID_PCT,
    min_bytes: 1,
};

/// Unambiguous manufacturer percentage sources (Section 2A of docs/non-sae-fuel-sources.md).
pub const UNAMBIGUOUS_PERCENT_CANDIDATES: &[FuelCandidate] = &[
    FuelCandidate {
        id: "22f42f_7e0",
        label: "22F42F @ 7E0 (%)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "22F42F",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "A*100/255",
        linearized_equation: "INTERP(A:'fuel_level')*100/255",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "22f42f_18da10f1",
        label: "22F42F @ 18DA10F1 (%)",
        bus: CandidateBus::Can29,
        header: "18DA10F1",
        request: "22F42F",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "A*100/255",
        linearized_equation: "INTERP(A:'fuel_level')*100/255",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "2216c1_7e0",
        label: "2216C1 @ 7E0 (%)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "2216C1",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "INT16(A:B)*200/65535",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')*200/65535",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "2216c1_c410f1",
        label: "2216C1 @ C410F1 (%)",
        bus: CandidateBus::J1850Pwm,
        header: "C410F1",
        request: "2216C1",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "INT16(A:B)*200/65535",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')*200/65535",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "226185_720",
        label: "226185 @ 720 (%)",
        bus: CandidateBus::Can11,
        header: "720",
        request: "226185",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "A*100/255",
        linearized_equation: "INTERP(A:'fuel_level')*100/255",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "22002f_7e0",
        label: "22002F @ 7E0 (%)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "22002F",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "A*100/255",
        linearized_equation: "INTERP(A:'fuel_level')*100/255",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "2212c5_7e0",
        label: "2212C5 @ 7E0 (%)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "2212C5",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "A*100/255",
        linearized_equation: "INTERP(A:'fuel_level')*100/255",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "220227_7e0",
        label: "220227 @ 7E0 (%)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "220227",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "A*100/255",
        linearized_equation: "INTERP(A:'fuel_level')*100/255",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "22a043_7e0",
        label: "22A043 @ 7E0 (%)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "22A043",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "A",
        linearized_equation: "INTERP(A:'fuel_level')",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "21a3_6a0",
        label: "21A3 @ 6A0 (%)",
        bus: CandidateBus::Can11,
        header: "6A0",
        request: "21A3",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "MAX(MIN(C-16:100):0)",
        linearized_equation: "MAX(MIN(INTERP(C:'fuel_level')-16:100):0)",
        default_identity_table: ID_BYTE,
        min_bytes: 3,
    },
    FuelCandidate {
        id: "221f2f_700",
        label: "221F2F @ 700 (%)",
        bus: CandidateBus::Can11,
        header: "700",
        request: "221F2F",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "A*100/255",
        linearized_equation: "INTERP(A:'fuel_level')*100/255",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "221008_7e0",
        label: "221008 @ 7E0 (%)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "221008",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "A",
        linearized_equation: "INTERP(A:'fuel_level')",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "222881_7e0",
        label: "222881 @ 7E0 (%)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "222881",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "INT16(A:B)*100/65535",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')*100/65535",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "22dba8_752",
        label: "22DBA8 @ 752 (%)",
        bus: CandidateBus::Can11,
        header: "752",
        request: "22DBA8",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "MIN(A:100)",
        linearized_equation: "MIN(INTERP(A:'fuel_level'):100)",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "222516_18da10f1",
        label: "222516 @ 18DA10F1 (%)",
        bus: CandidateBus::Can29,
        header: "18DA10F1",
        request: "222516",
        unit: FuelUnit::Percent,
        kind: FuelCandidateKind::UnambiguousPercent,
        equation: "MIN(AD:100)",
        linearized_equation: "MIN(INTERP(AD:'fuel_level'):100)",
        default_identity_table: ID_BYTE,
        min_bytes: 30,
    },
];

/// Unambiguous manufacturer litres sources (Sections 2B and 2C of docs/non-sae-fuel-sources.md).
/// Multi-tank saddle pairs (e.g. Volvo 2261D0/2261D1) are combined via derived-value
/// equations rather than special-purpose Rust code.
pub const UNAMBIGUOUS_LITRES_CANDIDATES: &[FuelCandidate] = &[
    FuelCandidate {
        id: "22040f_7e0",
        label: "22040F @ 7E0 (l)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "22040F",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "SIGNED16(INT16(A:B))*711/1250",
        linearized_equation: "INTERP(SIGNED16(INT16(A:B)):'fuel_level')*711/1250",
        default_identity_table: ID_I16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "221022_7c0",
        label: "221022 @ 7C0 (l)",
        bus: CandidateBus::Can11,
        header: "7C0",
        request: "221022",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(A:B)/100",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')/100",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "22b002_7c6",
        label: "22B002 @ 7C6 (l)",
        bus: CandidateBus::Can11,
        header: "7C6",
        request: "22B002",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "E/2",
        linearized_equation: "INTERP(E:'fuel_level')/2",
        default_identity_table: ID_BYTE,
        min_bytes: 5,
    },
    FuelCandidate {
        id: "22e007_7e0",
        label: "22E007 @ 7E0 (l)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "22E007",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(P:O)/10",
        linearized_equation: "INTERP(INT16(P:O):'fuel_level')/10",
        default_identity_table: ID_U16,
        min_bytes: 16,
    },
    FuelCandidate {
        id: "22100c_7e0",
        label: "22100C @ 7E0 (l)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "22100C",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(A:B)/100",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')/100",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "2214b4_7e0",
        label: "2214B4 @ 7E0 (l)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "2214B4",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(A:B)/100",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')/100",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "2214b4_17fc00f1",
        label: "2214B4 @ 17FC00F1 (l)",
        bus: CandidateBus::Can29,
        header: "17FC00F1",
        request: "2214B4",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "SIGNED16(INT16(A:B))/100",
        linearized_equation: "INTERP(SIGNED16(INT16(A:B)):'fuel_level')/100",
        default_identity_table: ID_I16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "222206_7e0",
        label: "222206 @ 7E0 (l)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "222206",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "A",
        linearized_equation: "INTERP(A:'fuel_level')",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "222206_714",
        label: "222206 @ 714 (l)",
        bus: CandidateBus::Can11,
        header: "714",
        request: "222206",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "A",
        linearized_equation: "INTERP(A:'fuel_level')",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "22229a_714",
        label: "22229A @ 714 (l)",
        bus: CandidateBus::Can11,
        header: "714",
        request: "22229A",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(A:B)/8",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')/8",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "2222b0_714",
        label: "2222B0 @ 714 (l)",
        bus: CandidateBus::Can11,
        header: "714",
        request: "2222B0",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(AQ:AR)/10",
        linearized_equation: "INTERP(INT16(AQ:AR):'fuel_level')/10",
        default_identity_table: ID_U16,
        min_bytes: 44,
    },
    FuelCandidate {
        id: "2224fc_7e0",
        label: "2224FC @ 7E0 (l)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "2224FC",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(A:B)/10",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')/10",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "2224fc_17fc00f1",
        label: "2224FC @ 17FC00F1 (l)",
        bus: CandidateBus::Can29,
        header: "17FC00F1",
        request: "2224FC",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(A:B)/10",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')/10",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "220e03_743",
        label: "220E03 @ 743 (l)",
        bus: CandidateBus::Can11,
        header: "743",
        request: "220E03",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "A*4/5",
        linearized_equation: "INTERP(A:'fuel_level')*4/5",
        default_identity_table: ID_BYTE,
        min_bytes: 1,
    },
    FuelCandidate {
        id: "222201_743",
        label: "222201 @ 743 (l)",
        bus: CandidateBus::Can11,
        header: "743",
        request: "222201",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(A:B)/100",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')/100",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "222203_743",
        label: "222203 @ 743 (l)",
        bus: CandidateBus::Can11,
        header: "743",
        request: "222203",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(A:B)/100",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')/100",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "22b043_7e0",
        label: "22B043 @ 7E0 (l)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "22B043",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(A:B)/10",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')/10",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "227029_18da60f1",
        label: "227029 @ 18DA60F1 (l)",
        bus: CandidateBus::Can29,
        header: "18DA60F1",
        request: "227029",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(M:N)/100",
        linearized_equation: "INTERP(INT16(M:N):'fuel_level')/100",
        default_identity_table: ID_U16,
        min_bytes: 14,
    },
    FuelCandidate {
        id: "22dba1_752",
        label: "22DBA1 @ 752 (l)",
        bus: CandidateBus::Can11,
        header: "752",
        request: "22DBA1",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(A:B)/100",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')/100",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "22dba9_752",
        label: "22DBA9 @ 752 (l)",
        bus: CandidateBus::Can11,
        header: "752",
        request: "22DBA9",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(A:B)/100",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')/100",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
    FuelCandidate {
        id: "220106_7e0",
        label: "220106 @ 7E0 (l)",
        bus: CandidateBus::Can11,
        header: "7E0",
        request: "220106",
        unit: FuelUnit::Litres,
        kind: FuelCandidateKind::UnambiguousLitres,
        equation: "INT16(A:B)/10",
        linearized_equation: "INTERP(INT16(A:B):'fuel_level')/10",
        default_identity_table: ID_U16,
        min_bytes: 2,
    },
];

/// Raw voltage sender special case (Section 3 of docs/non-sae-fuel-sources.md).
/// Tried ONLY when no % or litres source answered.
pub const RAW_VOLTAGE_CANDIDATE: FuelCandidate = FuelCandidate {
    id: "221114_18da18f1",
    label: "221114 @ 18DA18F1 (V)",
    bus: CandidateBus::Can29,
    header: "18DA18F1",
    request: "221114",
    unit: FuelUnit::Volts,
    kind: FuelCandidateKind::RawVoltageSender,
    equation: "A/25",
    linearized_equation: "INTERP(A/25:'fuel_level')",
    default_identity_table: ID_NISSAN_V,
    min_bytes: 1,
};

/// Returns all unambiguous catalog candidates compatible with protocol.
pub fn fuel_candidates_for_protocol(protocol: ObdProtocol) -> Vec<&'static FuelCandidate> {
    UNAMBIGUOUS_PERCENT_CANDIDATES
        .iter()
        .chain(UNAMBIGUOUS_LITRES_CANDIDATES.iter())
        .chain(std::iter::once(&RAW_VOLTAGE_CANDIDATE))
        .filter(|c| protocol.supports_bus(c.bus))
        .collect()
}

/// A concrete fuel source definition (either selected or offered as an ambiguous choice).
#[derive(Clone, Debug, PartialEq)]
pub struct FuelSourceChoice {
    pub id: String,
    pub label: String,
    pub header: String,
    pub request: String,
    pub unit: FuelUnit,
    pub equation: String,
    pub linearized_equation: String,
    pub default_identity_table: [[f64; 2]; 2],
}

impl From<&FuelCandidate> for FuelSourceChoice {
    fn from(c: &FuelCandidate) -> Self {
        Self {
            id: c.id.to_string(),
            label: c.label.to_string(),
            header: c.header.to_string(),
            request: c.request.to_string(),
            unit: c.unit,
            equation: c.equation.to_string(),
            linearized_equation: c.linearized_equation.to_string(),
            default_identity_table: c.default_identity_table,
        }
    }
}

/// Stored fuel source configuration for a vehicle in the Garage.
#[derive(Clone, Debug, PartialEq)]
pub struct FuelSourceConfig {
    pub primary: FuelSourceChoice,
    pub companion_litres: Option<FuelSourceChoice>,
    pub linearized: bool,
    pub user_override: bool,
}

/// Result of running fuel source discovery on a newly added vehicle.
#[derive(Clone, Debug, PartialEq)]
pub enum FuelDiscoveryOutcome {
    Selected {
        config: Box<FuelSourceConfig>,
        percent_reading: Option<f64>,
        litres_reading: Option<f64>,
        default_fuel_table: Option<Vec<[f64; 2]>>,
    },
    Ambiguous {
        choices: Vec<FuelSourceChoice>,
        linearized: bool,
    },
    NoneFound,
}

/// Raw reply returned by a FuelProbe for a (header, request) query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeReply {
    pub data: Vec<u8>,
    pub responder: Option<String>,
}

/// Hardware / protocol abstraction for live and scripted fuel source discovery.
pub trait FuelProbe {
    fn protocol(&self) -> ObdProtocol;
    fn read_012f(&mut self) -> Option<f64>;
    fn read_0142(&mut self) -> Option<f64>;
    fn query(&mut self, header: &str, request: &str) -> Option<ProbeReply>;
}

/// Stand-in parameters for wiring a fuel source to standard PID 0x2F.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FuelStandInSpec {
    pub pid: i32,
    pub key: i32,
    pub always: bool,
    pub factor: f64,
    pub offset: f64,
}

/// Builds the CustomPid that evaluates config.primary (with INTERP(...:'fuel_level')
/// when config.linearized is true).
pub fn fuel_source_custom_pid(config: &FuelSourceConfig, key: i32) -> CustomPid {
    let is_012f = config.primary.id == STANDARD_012F.id;
    let equation = if config.linearized {
        config.primary.linearized_equation.clone()
    } else {
        config.primary.equation.clone()
    };
    let (min_value, max_value) = match config.primary.unit {
        FuelUnit::Percent => (0.0, 100.0),
        FuelUnit::Litres => (0.0, 200.0),
        FuelUnit::Volts => (0.0, 12.0),
        FuelUnit::Unitless => (0.0, 255.0),
    };
    CustomPid {
        name: if is_012f {
            "Fuel level (linearized)".to_string()
        } else {
            format!("Fuel level ({})", config.primary.label)
        },
        short_name: "Fuel".to_string(),
        request: if is_012f {
            String::new()
        } else {
            config.primary.request.clone()
        },
        header: if is_012f {
            String::new()
        } else {
            config.primary.header.clone()
        },
        response: String::new(),
        equation,
        min_value,
        max_value,
        unit: config.primary.unit.display_unit().to_string(),
        pack: String::new(),
        source: "fuel_source".to_string(),
        key,
        category: PidCategory::Fuel,
        ..CustomPid::default()
    }
}

/// Returns the 0x2F stand-in specification for config when it reports percent.
pub fn fuel_source_stand_in(config: &FuelSourceConfig, key: i32) -> Option<FuelStandInSpec> {
    if config.primary.unit != FuelUnit::Percent {
        return None;
    }
    if config.primary.id == STANDARD_012F.id && !config.linearized {
        return None;
    }
    Some(FuelStandInSpec {
        pid: 0x2F,
        key,
        always: config.linearized,
        factor: 1.0,
        offset: 0.0,
    })
}

fn eval_equation(eq: &str, data: &[u8]) -> Option<f64> {
    let parsed = TorqueEquation::new(eq);
    if !parsed.ok() {
        return None;
    }
    parsed.evaluate(data).ok().filter(|v| v.is_finite())
}

fn plausible_percent(v: f64) -> bool {
    v.is_finite() && (0.0..=200.0).contains(&v)
}

fn plausible_litres(v: f64) -> bool {
    v.is_finite() && (0.0..=300.0).contains(&v)
}

fn probe_unambiguous_litres(
    probe: &mut impl FuelProbe,
    protocol: ObdProtocol,
) -> Option<(FuelSourceChoice, f64)> {
    for cand in UNAMBIGUOUS_LITRES_CANDIDATES {
        if !protocol.supports_bus(cand.bus) {
            continue;
        }
        let Some(reply) = probe.query(cand.header, cand.request) else {
            continue;
        };
        if reply.data.len() < cand.min_bytes {
            continue;
        }
        if let Some(val) = eval_equation(cand.equation, &reply.data)
            && plausible_litres(val)
        {
            return Some((FuelSourceChoice::from(cand), val));
        }
    }
    None
}

fn make_selected(
    primary: FuelSourceChoice,
    companion_litres: Option<FuelSourceChoice>,
    percent_reading: Option<f64>,
    litres_reading: Option<f64>,
    linearized: bool,
) -> FuelDiscoveryOutcome {
    let default_fuel_table = linearized.then(|| primary.default_identity_table.to_vec());
    FuelDiscoveryOutcome::Selected {
        config: Box::new(FuelSourceConfig {
            primary,
            companion_litres,
            linearized,
            user_override: false,
        }),
        percent_reading,
        litres_reading,
        default_fuel_table,
    }
}

/// Runs the protocol-aware fuel source discovery decision flow.
pub fn discover_fuel_source(probe: &mut impl FuelProbe) -> FuelDiscoveryOutcome {
    let protocol = probe.protocol();
    let linearize_default = !protocol.is_can();

    // 1 & 2. Check standard 012F.
    if let Some(pct) = probe.read_012f().filter(|&v| plausible_percent(v)) {
        let companion = probe_unambiguous_litres(probe, protocol);
        let (companion_choice, litres_val) = match companion {
            Some((choice, l)) => (Some(choice), Some(l)),
            None => (None, None),
        };
        return make_selected(
            FuelSourceChoice::from(&STANDARD_012F),
            companion_choice,
            Some(pct),
            litres_val,
            linearize_default,
        );
    }

    // 3. Unambiguous manufacturer % sources.
    for cand in UNAMBIGUOUS_PERCENT_CANDIDATES {
        if !protocol.supports_bus(cand.bus) {
            continue;
        }
        let Some(reply) = probe.query(cand.header, cand.request) else {
            continue;
        };
        if reply.data.len() < cand.min_bytes {
            continue;
        }
        if let Some(pct) = eval_equation(cand.equation, &reply.data)
            && plausible_percent(pct)
        {
            let companion = probe_unambiguous_litres(probe, protocol);
            let (companion_choice, litres_val) = match companion {
                Some((choice, l)) => (Some(choice), Some(l)),
                None => (None, None),
            };
            return make_selected(
                FuelSourceChoice::from(cand),
                companion_choice,
                Some(pct),
                litres_val,
                linearize_default,
            );
        }
    }

    // 4. Unambiguous manufacturer litres-only sources.
    if let Some((choice, litres)) = probe_unambiguous_litres(probe, protocol) {
        return make_selected(choice, None, None, Some(litres), linearize_default);
    }

    // 5. Section 4: collisions resolved automatically.
    if let Some(outcome) = probe_auto_collisions(probe, protocol, linearize_default) {
        return outcome;
    }

    // 6. Section 5: collisions sometimes resolved automatically, otherwise owner confirms.
    if let Some(outcome) = probe_confirm_collisions(probe, protocol, linearize_default) {
        return outcome;
    }

    // 7. Section 3: raw voltage sender fallback (Nissan X-Trail 221114 @ 18DA18F1).
    // Tried ONLY when no % or litres source answered. Always gets a default fuel_level table.
    if protocol.supports_bus(RAW_VOLTAGE_CANDIDATE.bus)
        && let Some(reply) =
            probe.query(RAW_VOLTAGE_CANDIDATE.header, RAW_VOLTAGE_CANDIDATE.request)
        && reply.data.len() >= RAW_VOLTAGE_CANDIDATE.min_bytes
        && eval_equation(RAW_VOLTAGE_CANDIDATE.equation, &reply.data).is_some()
    {
        return make_selected(
            FuelSourceChoice::from(&RAW_VOLTAGE_CANDIDATE),
            None,
            None,
            None,
            true,
        );
    }

    FuelDiscoveryOutcome::NoneFound
}

fn probe_auto_collisions(
    probe: &mut impl FuelProbe,
    protocol: ObdProtocol,
    linearized: bool,
) -> Option<FuelDiscoveryOutcome> {
    if !protocol.supports_bus(CandidateBus::Can11) {
        return None;
    }

    // 4.1: 21A8 @ 7E0 — Chrysler fuel % (bytes M:N, >= 14 bytes) vs Mitsubishi fan duty (byte B).
    if let Some(reply) = probe.query("7E0", "21A8") {
        let is_mitsubishi = probe.query("6A0", "21A3").is_some();
        let is_chrysler =
            probe.query("7E0", "2117").is_some() || probe.query("7E0", "2123").is_some();
        if !is_mitsubishi && reply.data.len() >= 14 && (is_chrysler || reply.data.len() >= 14) {
            let eq = "MIN(INT16(M:N)/256:255)";
            if let Some(pct) = eval_equation(eq, &reply.data)
                && plausible_percent(pct)
            {
                let choice = FuelSourceChoice {
                    id: "21a8_7e0_chrysler".into(),
                    label: "21A8 @ 7E0 (%)".into(),
                    header: "7E0".into(),
                    request: "21A8".into(),
                    unit: FuelUnit::Percent,
                    equation: eq.into(),
                    linearized_equation: "MIN(INTERP(INT16(M:N):'fuel_level')/256:255)".into(),
                    default_identity_table: ID_U16,
                };
                return Some(make_selected(choice, None, Some(pct), None, linearized));
            }
        }
    }

    // 4.2: 222030 @ 7E0 — Mercedes fuel litres vs Renault/Dacia camshaft dephaser.
    if let Some(reply) = probe.query("7E0", "222030")
        && !reply.data.is_empty()
    {
        let is_renault = probe.query("7E0", "222001").is_some();
        let is_mercedes = probe.query("7E0", "220163").is_some();
        if is_mercedes && !is_renault {
            let use_one_byte = reply.data.len() == 1
                || eval_equation("INT16(A:B)/10", &reply.data).is_some_and(|v| v > 120.0);
            let (id, eq, lin_eq, table) = if use_one_byte {
                ("222030_7e0_u8", "A", "INTERP(A:'fuel_level')", ID_BYTE)
            } else {
                (
                    "222030_7e0_u16",
                    "INT16(A:B)/10",
                    "INTERP(INT16(A:B):'fuel_level')/10",
                    ID_U16,
                )
            };
            if let Some(litres) = eval_equation(eq, &reply.data)
                && plausible_litres(litres)
            {
                let choice = FuelSourceChoice {
                    id: id.into(),
                    label: "222030 @ 7E0 (l)".into(),
                    header: "7E0".into(),
                    request: "222030".into(),
                    unit: FuelUnit::Litres,
                    equation: eq.into(),
                    linearized_equation: lin_eq.into(),
                    default_identity_table: table,
                };
                return Some(make_selected(choice, None, None, Some(litres), linearized));
            }
        }
    }

    // 4.3: 22B043 @ 7DF — MG3 fuel litres (responder 7E8, raw <= 600) vs MG HV current.
    if let Some(reply) = probe.query("7DF", "22B043")
        && reply.data.len() >= 2
    {
        let raw = u16::from_be_bytes([reply.data[0], reply.data[1]]);
        let responder_is_hv = reply
            .responder
            .as_deref()
            .is_some_and(|r| r.eq_ignore_ascii_case("7ED"));
        let has_hv_bus = probe.query("7DF", "22B041").is_some();
        if !responder_is_hv && !has_hv_bus && raw <= 600 {
            let litres = f64::from(raw) / 10.0;
            let choice = FuelSourceChoice {
                id: "22b043_7df".into(),
                label: "22B043 @ 7DF (l)".into(),
                header: "7DF".into(),
                request: "22B043".into(),
                unit: FuelUnit::Litres,
                equation: "INT16(A:B)/10".into(),
                linearized_equation: "INTERP(INT16(A:B):'fuel_level')/10".into(),
                default_identity_table: ID_U16,
            };
            return Some(make_selected(choice, None, None, Some(litres), linearized));
        }
    }

    // 4.4: 2251D8 @ 7E0 — VAG fuel INT16/10 l vs INT16/256 l.
    if let Some(reply) = probe.query("7E0", "2251D8")
        && reply.data.len() >= 2
    {
        let raw = u16::from_be_bytes([reply.data[0], reply.data[1]]);
        let (id, eq, lin_eq) = if raw > 1200 {
            (
                "2251d8_7e0_256",
                "INT16(A:B)/256",
                "INTERP(INT16(A:B):'fuel_level')/256",
            )
        } else {
            (
                "2251d8_7e0_10",
                "INT16(A:B)/10",
                "INTERP(INT16(A:B):'fuel_level')/10",
            )
        };
        if let Some(litres) = eval_equation(eq, &reply.data)
            && plausible_litres(litres)
        {
            let choice = FuelSourceChoice {
                id: id.into(),
                label: "2251D8 @ 7E0 (l)".into(),
                header: "7E0".into(),
                request: "2251D8".into(),
                unit: FuelUnit::Litres,
                equation: eq.into(),
                linearized_equation: lin_eq.into(),
                default_identity_table: ID_U16,
            };
            return Some(make_selected(choice, None, None, Some(litres), linearized));
        }
    }

    None
}

fn probe_confirm_collisions(
    probe: &mut impl FuelProbe,
    protocol: ObdProtocol,
    linearized: bool,
) -> Option<FuelDiscoveryOutcome> {
    if protocol.supports_bus(CandidateBus::Can11) {
        // 5.1: 221186 @ 7E0 — Nissan fuel A l vs VAG cam position.
        if let Some(reply) = probe.query("7E0", "221186")
            && let Some(&raw_a) = reply.data.first()
        {
            let is_vag = probe.query("7E0", "221017").is_some();
            if !is_vag && raw_a < 128 {
                let choice = FuelSourceChoice {
                    id: "221186_7e0_nissan".into(),
                    label: "221186 @ 7E0 (l)".into(),
                    header: "7E0".into(),
                    request: "221186".into(),
                    unit: FuelUnit::Litres,
                    equation: "A".into(),
                    linearized_equation: "INTERP(A:'fuel_level')".into(),
                    default_identity_table: ID_BYTE,
                };
                if probe.query("740", "221115").is_some() {
                    return Some(make_selected(
                        choice,
                        None,
                        None,
                        Some(f64::from(raw_a)),
                        linearized,
                    ));
                }
                return Some(FuelDiscoveryOutcome::Ambiguous {
                    choices: vec![choice],
                    linearized,
                });
            }
        }

        // 5.3: 2129 @ 7C0 — Toyota/Lexus half-litres (A/2) vs whole litres (A).
        if let Some(reply) = probe.query("7C0", "2129")
            && let Some(&raw_a) = reply.data.first()
        {
            let half = FuelSourceChoice {
                id: "2129_7c0_half".into(),
                label: "2129 @ 7C0 (A/2 l)".into(),
                header: "7C0".into(),
                request: "2129".into(),
                unit: FuelUnit::Litres,
                equation: "A/2".into(),
                linearized_equation: "INTERP(A:'fuel_level')/2".into(),
                default_identity_table: ID_BYTE,
            };
            let whole = FuelSourceChoice {
                id: "2129_7c0_whole".into(),
                label: "2129 @ 7C0 (A l)".into(),
                header: "7C0".into(),
                request: "2129".into(),
                unit: FuelUnit::Litres,
                equation: "A".into(),
                linearized_equation: "INTERP(A:'fuel_level')".into(),
                default_identity_table: ID_BYTE,
            };
            if raw_a > 140 {
                return Some(make_selected(
                    half,
                    None,
                    None,
                    Some(f64::from(raw_a) / 2.0),
                    linearized,
                ));
            }
            return Some(FuelDiscoveryOutcome::Ambiguous {
                choices: vec![half, whole],
                linearized,
            });
        }

        // 5.4: 2261B1 @ 720 — Mazda/Toyota litres vs %.
        if let Some(reply) = probe.query("720", "2261B1")
            && let Some(&raw_a) = reply.data.first()
        {
            let as_pct = FuelSourceChoice {
                id: "2261b1_720_pct".into(),
                label: "2261B1 @ 720 (%)".into(),
                header: "720".into(),
                request: "2261B1".into(),
                unit: FuelUnit::Percent,
                equation: "A".into(),
                linearized_equation: "INTERP(A:'fuel_level')".into(),
                default_identity_table: ID_BYTE,
            };
            let as_litres = FuelSourceChoice {
                id: "2261b1_720_litres".into(),
                label: "2261B1 @ 720 (l)".into(),
                header: "720".into(),
                request: "2261B1".into(),
                unit: FuelUnit::Litres,
                equation: "A".into(),
                linearized_equation: "INTERP(A:'fuel_level')".into(),
                default_identity_table: ID_BYTE,
            };
            if (77..=100).contains(&raw_a) {
                return Some(make_selected(
                    as_pct,
                    None,
                    Some(f64::from(raw_a)),
                    None,
                    linearized,
                ));
            }
            if raw_a <= 76 {
                return Some(FuelDiscoveryOutcome::Ambiguous {
                    choices: vec![as_pct, as_litres],
                    linearized,
                });
            }
        }

        // 5.5: 22583B @ 6F1 — BMW/Alpina/Mini unitless vs litres.
        if let Some(reply) = probe.query("6F1", "22583B")
            && !reply.data.is_empty()
        {
            let as_litres = FuelSourceChoice {
                id: "22583b_6f1_litres".into(),
                label: "22583B @ 6F1 (l)".into(),
                header: "6F1".into(),
                request: "22583B".into(),
                unit: FuelUnit::Litres,
                equation: "A".into(),
                linearized_equation: "INTERP(A:'fuel_level')".into(),
                default_identity_table: ID_BYTE,
            };
            let as_unitless = FuelSourceChoice {
                id: "22583b_6f1_raw".into(),
                label: "22583B @ 6F1 (raw)".into(),
                header: "6F1".into(),
                request: "22583B".into(),
                unit: FuelUnit::Unitless,
                equation: "A".into(),
                linearized_equation: "INTERP(A:'fuel_level')".into(),
                default_identity_table: ID_BYTE,
            };
            return Some(FuelDiscoveryOutcome::Ambiguous {
                choices: vec![as_litres, as_unitless],
                linearized,
            });
        }
    }

    if protocol.supports_bus(CandidateBus::Can29) {
        // 5.2: 22002F @ 14DA11F1 — GM fuel % vs 12 V battery voltage (A/10 V).
        if let Some(reply) = probe.query("14DA11F1", "22002F")
            && let Some(&raw_a) = reply.data.first()
        {
            let choice = FuelSourceChoice {
                id: "22002f_14da11f1".into(),
                label: "22002F @ 14DA11F1 (%)".into(),
                header: "14DA11F1".into(),
                request: "22002F".into(),
                unit: FuelUnit::Percent,
                equation: "A*100/255".into(),
                linearized_equation: "INTERP(A:'fuel_level')*100/255".into(),
                default_identity_table: ID_BYTE,
            };
            if !(100..=165).contains(&raw_a) {
                let pct = f64::from(raw_a) * 100.0 / 255.0;
                return Some(make_selected(choice, None, Some(pct), None, linearized));
            }
            let as_volts = f64::from(raw_a) / 10.0;
            if probe
                .read_0142()
                .is_some_and(|v| (v - as_volts).abs() <= 0.5)
            {
                return None;
            }
            return Some(FuelDiscoveryOutcome::Ambiguous {
                choices: vec![choice],
                linearized,
            });
        }
    }

    // 5.6: Legacy GM 2212C5 on J1850 VPW (1-byte vs 2-byte form).
    if protocol.supports_bus(CandidateBus::J1850Vpw)
        && let Some(reply) = probe.query("6C10F1", "2212C5")
        && !reply.data.is_empty()
    {
        let u8_choice = FuelSourceChoice {
            id: "2212c5_vpw_u8".into(),
            label: "2212C5 @ 6C10F1 (1-byte %)".into(),
            header: "6C10F1".into(),
            request: "2212C5".into(),
            unit: FuelUnit::Percent,
            equation: "A*100/255".into(),
            linearized_equation: "INTERP(A:'fuel_level')*100/255".into(),
            default_identity_table: ID_BYTE,
        };
        let mut choices = vec![u8_choice];
        if reply.data.len() >= 2 {
            choices.push(FuelSourceChoice {
                id: "2212c5_vpw_u16".into(),
                label: "2212C5 @ 6C10F1 (2-byte %)".into(),
                header: "6C10F1".into(),
                request: "2212C5".into(),
                unit: FuelUnit::Percent,
                equation: "INT16(A:B)*100/65535".into(),
                linearized_equation: "INTERP(INT16(A:B):'fuel_level')*100/65535".into(),
                default_identity_table: ID_U16,
            });
        }
        return Some(FuelDiscoveryOutcome::Ambiguous {
            choices,
            linearized,
        });
    }

    None
}
