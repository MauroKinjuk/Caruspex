//! Fuel level source of a car, looked up in the packs of that car.
//!
//! The ladder, only when the owner asks from the Garage:
//! 1. Standard `012F`.
//! 2. Fuel values of the packs of exactly this model and year
//!    (`obdb_packs_for` and `car_packs_for`). Shown with the source; the
//!    owner can switch it off.
//! 3. After an explicit approval, fuel values of other models of the same
//!    `brand_family()` whose years overlap. Shown as coming from other
//!    models of this maker, not confirmed for this one, and used only after
//!    the owner confirms it once. Units that can set off the alarm are left
//!    out.
//! 4. Nothing found. If brand or year is unknown, the owner is asked to pick
//!    the car from the catalog instead of probing for it.
//!
//! The definitions stay in `data/obdb` (CC BY-SA 4.0) and `data/pids`.
//! This module does not keep a second list of manufacturer commands.

use caruspex_data::dtc::brand_family;
use caruspex_data::ecu_addresses::alarm_units;

use crate::custom_pids::CustomPid;
use crate::{
    car_packs_for, listen_pack_cars, obdb_pack, obdb_pack_pids, obdb_packs, pack_listens,
    pack_names,
};

/// One fuel value taken from a pack, or the standard `012F`.
#[derive(Clone, Debug, PartialEq)]
pub struct FuelHit {
    pub pack: String,
    pub key: i32,
    pub name: String,
    pub header: String,
    pub request: String,
    pub response: String,
    pub unit: String,
    pub source: String,
    pub unconfirmed: bool,
    pub other_models: bool,
    pub reading: Option<f64>,
}

impl FuelHit {
    pub fn standard_012f(reading: Option<f64>) -> Self {
        Self {
            pack: String::new(),
            key: 0,
            name: "012F".to_string(),
            header: String::new(),
            request: "012F".to_string(),
            response: String::new(),
            unit: "%".to_string(),
            source: "SAE J1979".to_string(),
            unconfirmed: false,
            other_models: false,
            reading,
        }
    }

    pub fn is_standard(&self) -> bool {
        self.request.eq_ignore_ascii_case("012F") && self.pack.is_empty()
    }

    fn percent(&self) -> bool {
        self.unit == "%"
    }

    fn same_signal(&self, other: &Self) -> bool {
        self.header.eq_ignore_ascii_case(&other.header)
            && self.request.eq_ignore_ascii_case(&other.request)
            && self.response.eq_ignore_ascii_case(&other.response)
            && self.unit == other.unit
    }
}

/// What one search found.
#[derive(Clone, Debug, PartialEq)]
pub enum FuelSearch {
    /// Use this value. `enabled` is false until the owner confirms a value
    /// that comes from other models.
    Selected {
        hit: Box<FuelHit>,
        enabled: bool,
        needs_confirmation: bool,
    },
    /// More than one reading is possible; the owner chooses.
    Choose { choices: Vec<FuelHit> },
    /// The packs of this model and year gave nothing. The owner may approve
    /// a search of other models of the same maker.
    OfferFamily,
    /// Nothing answered.
    NoneFound,
    /// Brand or year is unknown: ask the owner to pick the car.
    NeedModel,
    /// No car is connected or the bus cannot be asked.
    NotConnected,
}

/// Whether `header` can be sent on the open ELM327 protocol.
pub fn header_fits_protocol(header: &str, protocol: char) -> bool {
    let header = header.trim();
    if header.is_empty() {
        return false;
    }
    let can11 = matches!(protocol, '6' | '8' | 'B' | 'b');
    let can29 = matches!(protocol, '7' | '9' | 'A' | 'a' | 'C' | 'c');
    if header.len() == 3 {
        return can11;
    }
    if header.len() == 8 {
        return can29;
    }
    if header.len() == 6 {
        return crate::custom_pids::legacy_header_allowed(header, protocol);
    }
    false
}

fn fuel_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    let fuel = n.contains("fuel") || n.contains("tank fill");
    if !fuel {
        return false;
    }
    let level = n.contains("level")
        || n.contains("remaining")
        || n.contains("volume")
        || n.contains("input")
        || n.contains("meter")
        || n.contains("tank fill");
    if !level {
        return false;
    }
    ![
        "pressure",
        "temperature",
        "consumption",
        "rate",
        "range",
        "trim",
        "injection",
        "additive",
        "water",
        "resistance",
        "memorized",
        "minimum",
        "valve",
        "low fuel",
    ]
    .iter()
    .any(|bad| n.contains(bad))
}

fn usable_unit(pid: &CustomPid) -> bool {
    matches!(pid.unit.as_str(), "%" | "l" | "L" | "gal")
}

fn unconfirmed(pid: &CustomPid) -> bool {
    let n = pid.name.to_ascii_lowercase();
    if n.contains("unconfirmed") || n.contains("unbestätigt") {
        return true;
    }
    obdb_pack(&pid.pack).is_some_and(|p| !p.recorded)
}

fn hit_of(pid: &CustomPid, source: String, other_models: bool) -> FuelHit {
    FuelHit {
        pack: pid.pack.clone(),
        key: pid.key,
        name: pid.name.clone(),
        header: pid.header.clone(),
        request: pid.request.clone(),
        response: pid.response.clone(),
        unit: pid.unit.clone(),
        source,
        unconfirmed: unconfirmed(pid),
        other_models,
        reading: None,
    }
}

fn keep_pid(
    pid: &CustomPid,
    protocol: char,
    alarm: &[caruspex_data::ecu_addresses::EcuDefinition],
) -> bool {
    fuel_name(&pid.name)
        && usable_unit(pid)
        && header_fits_protocol(&pid.header, protocol)
        && !pid.asks_one_of(alarm)
        && !pid.request.to_ascii_uppercase().starts_with("CAN")
}

fn years_overlap(a_from: i32, a_to: i32, b_from: i32, b_to: i32) -> bool {
    let a_to = if a_to == 0 { i32::MAX } else { a_to };
    let b_to = if b_to == 0 { i32::MAX } else { b_to };
    let a_from = if a_from == 0 { i32::MIN } else { a_from };
    let b_from = if b_from == 0 { i32::MIN } else { b_from };
    a_from <= b_to && b_from <= a_to
}

fn same_family(brand: &str, other: &str) -> bool {
    let a = brand_family(brand);
    let b = brand_family(other);
    if a.is_empty() || b.is_empty() {
        brand.eq_ignore_ascii_case(other)
    } else {
        a == b
    }
}

fn push_unique(out: &mut Vec<(FuelHit, String)>, hit: FuelHit, equation: &str) {
    if let Some(slot) = out
        .iter_mut()
        .find(|(h, eq)| h.same_signal(&hit) && eq == equation)
    {
        if slot.0.unconfirmed && !hit.unconfirmed {
            slot.0 = hit;
        }
        return;
    }
    out.push((hit, equation.to_string()));
}

/// Fuel values of the packs of exactly this model, for the given years.
pub fn exact_fuel_candidates(
    brand: &str,
    model: &str,
    year: i32,
    year_from: i32,
    year_to: i32,
    protocol: char,
) -> Vec<FuelHit> {
    let alarm = alarm_units(&brand_family(brand));
    let mut out = Vec::new();
    let years: Vec<i32> = if year > 0 { vec![year] } else { vec![0] };
    for y in years {
        for pack in crate::obdb_packs_for(brand, model, y) {
            if year <= 0 && !years_overlap(pack.year_from, pack.year_to, year_from, year_to) {
                continue;
            }
            let source = pack.source();
            for pid in obdb_pack_pids(&pack.id) {
                if keep_pid(&pid, protocol, &alarm) {
                    push_unique(&mut out, hit_of(&pid, source.clone(), false), &pid.equation);
                }
            }
        }
        for id in car_packs_for(brand, model, y) {
            if pack_listens(id) {
                continue;
            }
            if year <= 0 {
                let overlaps = listen_pack_cars(id).iter().any(|(b, m, f, t)| {
                    b.eq_ignore_ascii_case(brand)
                        && m.eq_ignore_ascii_case(model)
                        && years_overlap(*f, *t, year_from, year_to)
                });
                if !overlaps {
                    continue;
                }
            }
            for value in crate::pack_values_en(id) {
                let mut pid = value.pid;
                pid.name = value.name_en;
                if keep_pid(&pid, protocol, &alarm) {
                    let source = if pid.source.is_empty() {
                        id.to_string()
                    } else {
                        pid.source.clone()
                    };
                    push_unique(&mut out, hit_of(&pid, source, false), &pid.equation);
                }
            }
        }
    }
    out.into_iter().map(|(h, _)| h).collect()
}

/// Fuel values of other models of the same maker family, overlapping years.
pub fn family_fuel_candidates(
    brand: &str,
    model: &str,
    year: i32,
    year_from: i32,
    year_to: i32,
    protocol: char,
) -> Vec<FuelHit> {
    let alarm = alarm_units(&brand_family(brand));
    let mut out = Vec::new();
    let want_from = if year > 0 { year } else { year_from };
    let want_to = if year > 0 { year } else { year_to };
    for pack in obdb_packs() {
        let family_ok = pack.catalog.iter().any(|(b, _)| same_family(brand, b))
            || same_family(brand, &pack.make);
        if !family_ok {
            continue;
        }
        let exact = pack.fits(brand, model, if year > 0 { year } else { 0 })
            && (year > 0 || years_overlap(pack.year_from, pack.year_to, year_from, year_to));
        if exact && !model.is_empty() {
            continue;
        }
        if !years_overlap(pack.year_from, pack.year_to, want_from, want_to) {
            continue;
        }
        let source = pack.source();
        for pid in obdb_pack_pids(&pack.id) {
            if keep_pid(&pid, protocol, &alarm) {
                push_unique(&mut out, hit_of(&pid, source.clone(), true), &pid.equation);
            }
        }
    }
    for id in pack_names() {
        if pack_listens(id) {
            continue;
        }
        let cars = listen_pack_cars(id);
        if cars.is_empty() {
            continue;
        }
        let family_ok = cars.iter().any(|(b, _, _, _)| same_family(brand, b));
        if !family_ok {
            continue;
        }
        let exact = !model.is_empty()
            && cars.iter().any(|(b, m, f, t)| {
                b.eq_ignore_ascii_case(brand)
                    && m.eq_ignore_ascii_case(model)
                    && years_overlap(*f, *t, want_from, want_to)
            });
        if exact {
            continue;
        }
        let overlap = cars
            .iter()
            .any(|(_, _, f, t)| years_overlap(*f, *t, want_from, want_to));
        if !overlap {
            continue;
        }
        for value in crate::pack_values_en(id) {
            let mut pid = value.pid;
            pid.name = value.name_en;
            if keep_pid(&pid, protocol, &alarm) {
                let source = if pid.source.is_empty() {
                    id.to_string()
                } else {
                    pid.source.clone()
                };
                push_unique(&mut out, hit_of(&pid, source, true), &pid.equation);
            }
        }
    }
    out.into_iter().map(|(h, _)| h).collect()
}

fn plausible(hit: &FuelHit) -> bool {
    let Some(v) = hit.reading else {
        return false;
    };
    if !v.is_finite() || v < 0.0 {
        return false;
    }
    if hit.percent() { v <= 250.0 } else { true }
}

/// Decide from the values that answered.
pub fn decide_fuel_answers(
    answered: &[FuelHit],
    other_models: bool,
    family_available: bool,
) -> FuelSearch {
    let usable: Vec<FuelHit> = answered.iter().filter(|h| plausible(h)).cloned().collect();
    if usable.is_empty() {
        return if other_models || !family_available {
            FuelSearch::NoneFound
        } else {
            FuelSearch::OfferFamily
        };
    }
    let percents: Vec<FuelHit> = usable.iter().filter(|h| h.percent()).cloned().collect();
    let chosen_pool = if !percents.is_empty() {
        percents
    } else {
        usable
    };
    let mut distinct: Vec<FuelHit> = Vec::new();
    for hit in &chosen_pool {
        let same = distinct.iter().any(|d| {
            d.same_signal(hit)
                && match (d.reading, hit.reading) {
                    (Some(a), Some(b)) => (a - b).abs() < 0.05,
                    _ => true,
                }
        });
        if !same {
            distinct.push(hit.clone());
        }
    }
    if distinct.len() > 1 {
        return FuelSearch::Choose { choices: distinct };
    }
    let hit = distinct.remove(0);
    let needs_confirmation = other_models || hit.other_models;
    FuelSearch::Selected {
        hit: Box::new(hit),
        enabled: !needs_confirmation,
        needs_confirmation,
    }
}

/// Whether brand and year are known well enough to look up packs.
pub fn car_known(brand: &str, year: i32, year_from: i32, year_to: i32) -> bool {
    !brand.trim().is_empty() && (year > 0 || year_from > 0 || year_to > 0)
}

/// Looks up the current runtime key of a fuel value stored by `(pack, header, request, name)`.
/// Pack keys are list positions that shift across updates, so stored fuel sources
/// resolve their key at every start.
pub fn resolve_fuel_key(pack: &str, header: &str, request: &str, name: &str) -> Option<i32> {
    if pack.is_empty() || request.is_empty() {
        return None;
    }
    let matches_fields = |pid: &CustomPid, display_name: &str| {
        pid.request.eq_ignore_ascii_case(request)
            && (header.is_empty() || pid.header.eq_ignore_ascii_case(header))
            && (name.is_empty() || display_name == name || pid.short_name == name)
    };
    for pid in obdb_pack_pids(pack) {
        if matches_fields(&pid, &pid.name) {
            return Some(pid.key);
        }
    }
    for value in crate::pack_values_en(pack) {
        if matches_fields(&value.pid, &value.name_en) {
            return Some(value.pid.key);
        }
    }
    None
}
