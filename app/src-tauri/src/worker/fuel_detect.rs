//! Fuel level source search, started from the Garage.
//!
//! Reads standard 012F, then the fuel values of the packs of this model and
//! year, through `CustomPidReader`. A search of other models of the same
//! maker runs only when the owner approved it.

use caruspex_protocols::Obd2;
use caruspex_record::{
    CustomPidReader, FuelHit, FuelSearch, car_known, decide_fuel_answers, exact_fuel_candidates,
    family_fuel_candidates, obdb_pid, pack_pids,
};
use serde_json::json;

use super::Worker;

fn hit_json(hit: &FuelHit) -> serde_json::Value {
    json!({
        "pack": hit.pack,
        "key": hit.key,
        "name": hit.name,
        "header": hit.header,
        "request": hit.request,
        "response": hit.response,
        "unit": hit.unit,
        "source": hit.source,
        "unconfirmed": hit.unconfirmed,
        "otherModels": hit.other_models,
        "reading": hit.reading,
        "standard": hit.is_standard(),
    })
}

fn search_json(search: &FuelSearch) -> serde_json::Value {
    match search {
        FuelSearch::Selected {
            hit,
            enabled,
            needs_confirmation,
        } => json!({
            "kind": "selected",
            "hit": hit_json(hit),
            "enabled": enabled,
            "needsConfirmation": needs_confirmation,
        }),
        FuelSearch::Choose { choices } => json!({
            "kind": "choose",
            "choices": choices.iter().map(hit_json).collect::<Vec<_>>(),
        }),
        FuelSearch::OfferFamily => json!({ "kind": "offerFamily" }),
        FuelSearch::NoneFound => json!({ "kind": "noneFound" }),
        FuelSearch::NeedModel => json!({ "kind": "needModel" }),
        FuelSearch::NotConnected => json!({ "kind": "notConnected" }),
    }
}

fn pid_for(hit: &FuelHit) -> Option<caruspex_record::CustomPid> {
    if let Some(pid) = obdb_pid(hit.key) {
        return Some(pid);
    }
    pack_pids(&hit.pack).into_iter().find(|p| p.key == hit.key)
}

impl Worker {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn detect_fuel_source(
        &mut self,
        car_id: String,
        brand: String,
        model: String,
        year: i32,
        year_from: i32,
        year_to: i32,
        family: bool,
    ) {
        let search = self.search_fuel(&brand, &model, year, year_from, year_to, family);
        self.emit(
            "fuel_source_detected",
            json!({
                "carId": car_id,
                "family": family,
                "outcome": search_json(&search),
            }),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn search_fuel(
        &mut self,
        brand: &str,
        model: &str,
        year: i32,
        year_from: i32,
        year_to: i32,
        family: bool,
    ) -> FuelSearch {
        if !self.obd_ready
            || self.truck_connected()
            || self.elm.without_obd()
            || self.elm.listen_only()
        {
            return FuelSearch::NotConnected;
        }
        if !family {
            let standard = Obd2::new(&mut self.elm)
                .read_live(0x2F)
                .map(|v| v.value)
                .filter(|v| v.is_finite());
            if let Some(value) = standard {
                return FuelSearch::Selected {
                    hit: Box::new(FuelHit::standard_012f(Some(value))),
                    enabled: true,
                    needs_confirmation: false,
                };
            }
        }
        if !car_known(brand, year, year_from, year_to) {
            return FuelSearch::NeedModel;
        }
        let protocol = self.elm.protocol_id();
        let candidates = if family {
            family_fuel_candidates(brand, model, year, year_from, year_to, protocol)
        } else {
            exact_fuel_candidates(brand, model, year, year_from, year_to, protocol)
        };
        let family_available = !family
            && !family_fuel_candidates(brand, model, year, year_from, year_to, protocol).is_empty();
        if candidates.is_empty() {
            return decide_fuel_answers(&[], family, family_available);
        }
        let pairs: Vec<(FuelHit, caruspex_record::CustomPid)> = candidates
            .into_iter()
            .filter_map(|candidate| pid_for(&candidate).map(|pid| (candidate, pid)))
            .collect();
        let pids: Vec<caruspex_record::CustomPid> =
            pairs.iter().map(|(_, pid)| pid.clone()).collect();
        let readings = {
            let mut reader = CustomPidReader::new(&mut self.elm);
            reader.read_all(&pids)
        };
        let mut answered = Vec::new();
        for ((mut hit, _), reading) in pairs.into_iter().zip(readings) {
            if reading.ok && reading.value.value.is_finite() {
                hit.reading = Some(reading.value.value);
                answered.push(hit);
            }
        }
        decide_fuel_answers(&answered, family, family_available)
    }
}
