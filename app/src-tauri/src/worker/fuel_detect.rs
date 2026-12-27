//! Live fuel level source discovery over an active Elm327 connection.
//!
//! Invoked only when a vehicle is added to the Garage (never automatically
//! re-run on an already-configured car).

use caruspex_link::{Elm327, ElmStatus};
use caruspex_protocols::Obd2;
use caruspex_record::{
    FuelDiscoveryOutcome, FuelProbe, ObdProtocol, ProbeReply, discover_fuel_source,
    parse_request_hex,
};
use serde_json::json;

use super::Worker;
use crate::garage::{GarageFuelChoice, GarageFuelSource};

const PROBE_TIMEOUT_MS: u64 = 1500;

struct ElmFuelProbe<'a> {
    elm: &'a mut Elm327,
    protocol: ObdProtocol,
    custom_header_active: bool,
}

impl<'a> ElmFuelProbe<'a> {
    fn new(elm: &'a mut Elm327) -> Self {
        let p = elm.protocol_id();
        let protocol = if p == '0' {
            ObdProtocol::Unknown
        } else {
            ObdProtocol::from_atdpn(&p.to_string())
        };
        Self {
            elm,
            protocol,
            custom_header_active: false,
        }
    }

    fn restore_default_header(&mut self) {
        if !self.custom_header_active {
            return;
        }
        self.custom_header_active = false;
        let default = match self.protocol {
            ObdProtocol::Can11 => "ATSH7DF",
            ObdProtocol::Can29 => "ATSH18DB33F1",
            ObdProtocol::J1850Pwm => "ATSH616AF1",
            ObdProtocol::J1850Vpw | ObdProtocol::Iso9141 => "ATSH686AF1",
            ObdProtocol::Kwp2000 => "ATSH8110F1",
            ObdProtocol::Unknown => "ATSH7DF",
        };
        let _ = self.elm.send(default, PROBE_TIMEOUT_MS);
    }
}

impl Drop for ElmFuelProbe<'_> {
    fn drop(&mut self) {
        self.restore_default_header();
    }
}

impl FuelProbe for ElmFuelProbe<'_> {
    fn protocol(&self) -> ObdProtocol {
        self.protocol
    }

    fn read_012f(&mut self) -> Option<f64> {
        self.restore_default_header();
        Obd2::new(self.elm)
            .read_live(0x2F)
            .map(|v| v.value)
            .filter(|v| v.is_finite())
    }

    fn read_0142(&mut self) -> Option<f64> {
        self.restore_default_header();
        Obd2::new(self.elm)
            .read_live(0x42)
            .map(|v| v.value)
            .filter(|v| v.is_finite())
    }

    fn query(&mut self, header: &str, request: &str) -> Option<ProbeReply> {
        let req_bytes = parse_request_hex(request)?;
        let (&service, did) = req_bytes.split_first()?;
        if !header.is_empty() {
            let cmd = format!("ATSH{}", header.to_ascii_uppercase());
            let set = self.elm.send(&cmd, PROBE_TIMEOUT_MS);
            if set.status != ElmStatus::Ok
                || !set
                    .lines
                    .iter()
                    .any(|l| l.trim().eq_ignore_ascii_case("OK"))
            {
                return None;
            }
            self.custom_header_active = true;
        } else {
            self.restore_default_header();
        }
        let res = self.elm.request(request, service, PROBE_TIMEOUT_MS);
        if res.status != ElmStatus::Ok {
            return None;
        }
        for (idx, msg) in res.messages.iter().enumerate() {
            if msg.starts_with(did) {
                let data = msg[did.len()..].to_vec();
                let responder = res.sources.get(idx).filter(|s| !s.is_empty()).cloned();
                return Some(ProbeReply { data, responder });
            }
        }
        None
    }
}

fn outcome_to_json(outcome: &FuelDiscoveryOutcome) -> serde_json::Value {
    match outcome {
        FuelDiscoveryOutcome::Selected {
            config,
            percent_reading,
            litres_reading,
            default_fuel_table,
        } => json!({
            "kind": "selected",
            "config": GarageFuelSource::from(config.as_ref()),
            "percentReading": percent_reading,
            "litresReading": litres_reading,
            "defaultFuelTable": default_fuel_table,
        }),
        FuelDiscoveryOutcome::Ambiguous {
            choices,
            linearized,
        } => json!({
            "kind": "ambiguous",
            "choices": choices.iter().map(GarageFuelChoice::from).collect::<Vec<_>>(),
            "linearized": linearized,
        }),
        FuelDiscoveryOutcome::NoneFound => json!({ "kind": "noneFound" }),
    }
}

impl Worker {
    pub(super) fn detect_fuel_source(&mut self, car_id: String) {
        let outcome = if !self.obd_ready
            || self.truck_connected()
            || self.elm.without_obd()
            || self.elm.listen_only()
        {
            FuelDiscoveryOutcome::NoneFound
        } else {
            let mut probe = ElmFuelProbe::new(&mut self.elm);
            discover_fuel_source(&mut probe)
        };
        self.emit(
            "fuel_source_detected",
            json!({
                "carId": car_id,
                "outcome": outcome_to_json(&outcome),
            }),
        );
    }
}
