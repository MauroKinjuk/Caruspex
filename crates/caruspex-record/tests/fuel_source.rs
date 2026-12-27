use std::collections::HashMap;

use caruspex_record::{
    FuelDiscoveryOutcome, FuelProbe, FuelUnit, ObdProtocol, ProbeReply, RAW_VOLTAGE_CANDIDATE,
    STANDARD_012F, TorqueEquation, UNAMBIGUOUS_LITRES_CANDIDATES, UNAMBIGUOUS_PERCENT_CANDIDATES,
    discover_fuel_source, fuel_candidates_for_protocol, fuel_source_custom_pid,
    fuel_source_stand_in,
};

struct MockProbe {
    protocol: ObdProtocol,
    pid_012f: Option<f64>,
    pid_0142: Option<f64>,
    replies: HashMap<(String, String), ProbeReply>,
    queried: Vec<(String, String)>,
}

impl MockProbe {
    fn new(protocol: ObdProtocol) -> Self {
        Self {
            protocol,
            pid_012f: None,
            pid_0142: None,
            replies: HashMap::new(),
            queried: Vec::new(),
        }
    }

    fn with_012f(mut self, pct: f64) -> Self {
        self.pid_012f = Some(pct);
        self
    }

    fn with_0142(mut self, volts: f64) -> Self {
        self.pid_0142 = Some(volts);
        self
    }

    fn reply(mut self, header: &str, request: &str, data: Vec<u8>) -> Self {
        self.replies.insert(
            (header.to_string(), request.to_string()),
            ProbeReply {
                data,
                responder: None,
            },
        );
        self
    }

    fn reply_from(mut self, header: &str, request: &str, data: Vec<u8>, responder: &str) -> Self {
        self.replies.insert(
            (header.to_string(), request.to_string()),
            ProbeReply {
                data,
                responder: Some(responder.to_string()),
            },
        );
        self
    }
}

impl FuelProbe for MockProbe {
    fn protocol(&self) -> ObdProtocol {
        self.protocol
    }

    fn read_012f(&mut self) -> Option<f64> {
        self.pid_012f
    }

    fn read_0142(&mut self) -> Option<f64> {
        self.pid_0142
    }

    fn query(&mut self, header: &str, request: &str) -> Option<ProbeReply> {
        self.queried.push((header.to_string(), request.to_string()));
        self.replies
            .get(&(header.to_string(), request.to_string()))
            .cloned()
    }
}

#[test]
fn every_catalog_equation_parses_cleanly() {
    for cand in std::iter::once(&STANDARD_012F)
        .chain(UNAMBIGUOUS_PERCENT_CANDIDATES.iter())
        .chain(UNAMBIGUOUS_LITRES_CANDIDATES.iter())
        .chain(std::iter::once(&RAW_VOLTAGE_CANDIDATE))
    {
        let raw = TorqueEquation::new(cand.equation);
        assert!(raw.ok(), "raw eq failed for {}: {}", cand.id, raw.error());
        let lin = TorqueEquation::new(cand.linearized_equation);
        assert!(
            lin.ok(),
            "linearized eq failed for {}: {}",
            cand.id,
            lin.error()
        );
    }
}

#[test]
fn protocol_parsing_and_filtering() {
    assert_eq!(ObdProtocol::from_atdpn("6"), ObdProtocol::Can11);
    assert_eq!(ObdProtocol::from_atdpn("A6"), ObdProtocol::Can11);
    assert_eq!(ObdProtocol::from_atdpn("A7"), ObdProtocol::Can29);
    assert_eq!(ObdProtocol::from_atdpn("1"), ObdProtocol::J1850Pwm);
    assert_eq!(ObdProtocol::from_atdpn("A1"), ObdProtocol::J1850Pwm);
    assert_eq!(ObdProtocol::from_atdpn("2"), ObdProtocol::J1850Vpw);
    assert_eq!(ObdProtocol::from_atdpn("3"), ObdProtocol::Iso9141);
    assert_eq!(ObdProtocol::from_atdpn("5"), ObdProtocol::Kwp2000);
    assert_eq!(ObdProtocol::from_atdpn(""), ObdProtocol::Unknown);

    let pwm = fuel_candidates_for_protocol(ObdProtocol::J1850Pwm);
    assert!(pwm.iter().any(|c| c.id == "2216c1_c410f1"));
    assert!(!pwm.iter().any(|c| c.header == "7E0"));
    assert!(!pwm.iter().any(|c| c.header == "18DA18F1"));

    let kline = fuel_candidates_for_protocol(ObdProtocol::Iso9141);
    assert!(kline.is_empty());

    let can11 = fuel_candidates_for_protocol(ObdProtocol::Can11);
    assert!(can11.iter().any(|c| c.id == "22f42f_7e0"));
    assert!(!can11.iter().any(|c| c.id == "2216c1_c410f1"));
    assert!(!can11.iter().any(|c| c.id == "221114_18da18f1"));
}

#[test]
fn can_012f_is_used_as_is_without_fuel_level_table() {
    let mut probe = MockProbe::new(ObdProtocol::Can11).with_012f(64.5);
    let out = discover_fuel_source(&mut probe);
    let FuelDiscoveryOutcome::Selected {
        config,
        percent_reading,
        litres_reading,
        default_fuel_table,
    } = out
    else {
        panic!("expected Selected, got {out:?}");
    };
    assert_eq!(config.primary.id, "sae_012f");
    assert!(!config.linearized);
    assert!(config.companion_litres.is_none());
    assert_eq!(percent_reading, Some(64.5));
    assert_eq!(litres_reading, None);
    assert!(default_fuel_table.is_none());
    assert!(fuel_source_stand_in(&config, 0x20_0001).is_none());
}

#[test]
fn can_012f_with_companion_litres_returns_both_readings() {
    // 222206 @ 7E0 reports 42 litres alongside 012F at 60%.
    let mut probe =
        MockProbe::new(ObdProtocol::Can11)
            .with_012f(60.0)
            .reply("7E0", "222206", vec![42]);
    let out = discover_fuel_source(&mut probe);
    let FuelDiscoveryOutcome::Selected {
        config,
        percent_reading,
        litres_reading,
        default_fuel_table,
    } = out
    else {
        panic!("expected Selected, got {out:?}");
    };
    assert_eq!(config.primary.id, "sae_012f");
    assert_eq!(
        config.companion_litres.as_ref().map(|c| c.id.as_str()),
        Some("222206_7e0")
    );
    assert_eq!(percent_reading, Some(60.0));
    assert_eq!(litres_reading, Some(42.0));
    assert!(default_fuel_table.is_none());
}

#[test]
fn non_can_012f_linearizes_with_default_table_and_stand_in_always() {
    let mut probe = MockProbe::new(ObdProtocol::Iso9141).with_012f(50.0);
    let out = discover_fuel_source(&mut probe);
    let FuelDiscoveryOutcome::Selected {
        config,
        percent_reading,
        default_fuel_table,
        ..
    } = out
    else {
        panic!("expected Selected, got {out:?}");
    };
    assert_eq!(config.primary.id, "sae_012f");
    assert!(config.linearized);
    assert_eq!(percent_reading, Some(50.0));
    assert_eq!(default_fuel_table, Some(vec![[0.0, 0.0], [100.0, 100.0]]));

    let pid = fuel_source_custom_pid(&config, 0x20_0010);
    assert_eq!(pid.request, "");
    assert_eq!(pid.equation, "INTERP([012F]:'fuel_level')");
    let stand_in = fuel_source_stand_in(&config, 0x20_0010).expect("stand-in");
    assert_eq!(stand_in.pid, 0x2F);
    assert!(stand_in.always);
}

#[test]
fn j1850_pwm_2216c1_selected_with_16bit_identity_table_and_no_can_queries() {
    // 0x4000 = 16384 -> ~50.0%.
    let mut probe =
        MockProbe::new(ObdProtocol::J1850Pwm).reply("C410F1", "2216C1", vec![0x40, 0x00]);
    let out = discover_fuel_source(&mut probe);
    let FuelDiscoveryOutcome::Selected {
        config,
        percent_reading,
        default_fuel_table,
        ..
    } = out
    else {
        panic!("expected Selected, got {out:?}");
    };
    assert_eq!(config.primary.id, "2216c1_c410f1");
    assert!(config.linearized);
    assert_eq!(
        default_fuel_table,
        Some(vec![[0.0, 0.0], [65535.0, 65535.0]])
    );
    assert!((percent_reading.unwrap() - 50.0).abs() < 0.05);
    // Must never have probed any CAN headers.
    assert!(probe.queried.iter().all(|(h, _)| h == "C410F1"));
}

#[test]
fn auto_collision_21a8_rejects_short_mitsubishi_and_accepts_chrysler() {
    // Mitsubishi short reply (2 bytes) with 21A3 @ 6A0 not answering -> rejected by length.
    let mut short = MockProbe::new(ObdProtocol::Can11).reply("7E0", "21A8", vec![0x00, 0x20]);
    assert_eq!(
        discover_fuel_source(&mut short),
        FuelDiscoveryOutcome::NoneFound
    );

    // Chrysler 14-byte reply (bytes M=index 12, N=index 13: 0x3200 / 256 = 50%).
    let mut data = vec![0u8; 14];
    data[12] = 0x32;
    data[13] = 0x00;
    let mut chrysler = MockProbe::new(ObdProtocol::Can11)
        .reply("7E0", "21A8", data)
        .reply("7E0", "2117", vec![0x01]);
    let out = discover_fuel_source(&mut chrysler);
    let FuelDiscoveryOutcome::Selected {
        config,
        percent_reading,
        ..
    } = out
    else {
        panic!("expected Selected, got {out:?}");
    };
    assert_eq!(config.primary.id, "21a8_7e0_chrysler");
    assert_eq!(percent_reading, Some(50.0));
}

#[test]
fn auto_collision_22b043_7df_distinguishes_mg3_from_hv_current() {
    // HV responder 7ED rejected.
    let mut hv =
        MockProbe::new(ObdProtocol::Can11).reply_from("7DF", "22B043", vec![0x01, 0x90], "7ED");
    assert_eq!(
        discover_fuel_source(&mut hv),
        FuelDiscoveryOutcome::NoneFound
    );

    // MG3 responder 7E8 with raw 350 -> 35.0 l.
    let mut mg3 =
        MockProbe::new(ObdProtocol::Can11).reply_from("7DF", "22B043", vec![0x01, 0x5E], "7E8");
    let out = discover_fuel_source(&mut mg3);
    let FuelDiscoveryOutcome::Selected {
        config,
        litres_reading,
        ..
    } = out
    else {
        panic!("expected Selected, got {out:?}");
    };
    assert_eq!(config.primary.id, "22b043_7df");
    assert_eq!(litres_reading, Some(35.0));
}

#[test]
fn confirm_collision_22002f_29bit_rejects_battery_voltage_and_flags_ambiguous() {
    // Raw A = 142 (14.2 V) matching 0142 = 14.1 V -> rejected as battery voltage.
    let mut batt =
        MockProbe::new(ObdProtocol::Can29)
            .with_0142(14.1)
            .reply("14DA11F1", "22002F", vec![142]);
    assert_eq!(
        discover_fuel_source(&mut batt),
        FuelDiscoveryOutcome::NoneFound
    );

    // Raw A = 142 without 0142 -> Ambiguous.
    let mut ambig = MockProbe::new(ObdProtocol::Can29).reply("14DA11F1", "22002F", vec![142]);
    assert!(matches!(
        discover_fuel_source(&mut ambig),
        FuelDiscoveryOutcome::Ambiguous { .. }
    ));

    // Raw A = 80 (outside 100..=165) -> unambiguously fuel %.
    let mut fuel = MockProbe::new(ObdProtocol::Can29).reply("14DA11F1", "22002F", vec![80]);
    let FuelDiscoveryOutcome::Selected { config, .. } = discover_fuel_source(&mut fuel) else {
        panic!("expected Selected");
    };
    assert_eq!(config.primary.id, "22002f_14da11f1");
}

#[test]
fn raw_voltage_sender_is_fallback_only_and_always_gets_table() {
    // When a % source answers on 29-bit CAN, raw voltage sender is NOT used.
    let mut has_pct = MockProbe::new(ObdProtocol::Can29)
        .reply("18DA10F1", "22F42F", vec![128])
        .reply("18DA18F1", "221114", vec![50]);
    let FuelDiscoveryOutcome::Selected { config, .. } = discover_fuel_source(&mut has_pct) else {
        panic!("expected Selected");
    };
    assert_eq!(config.primary.id, "22f42f_18da10f1");

    // When ONLY raw voltage sender answers, select it with default voltage table.
    let mut volt_only = MockProbe::new(ObdProtocol::Can29).reply("18DA18F1", "221114", vec![50]);
    let FuelDiscoveryOutcome::Selected {
        config,
        default_fuel_table,
        ..
    } = discover_fuel_source(&mut volt_only)
    else {
        panic!("expected Selected");
    };
    assert_eq!(config.primary.id, "221114_18da18f1");
    assert_eq!(config.primary.unit, FuelUnit::Volts);
    assert!(config.linearized);
    assert_eq!(default_fuel_table, Some(vec![[0.0, 0.0], [10.2, 10.2]]));
}

#[test]
fn silent_vehicle_returns_none_found() {
    let mut acura = MockProbe::new(ObdProtocol::Iso9141);
    assert_eq!(
        discover_fuel_source(&mut acura),
        FuelDiscoveryOutcome::NoneFound
    );
}
