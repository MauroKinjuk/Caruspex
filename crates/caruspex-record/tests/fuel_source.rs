use caruspex_record::{
    FuelHit, FuelSearch, car_known, decide_fuel_answers, exact_fuel_candidates,
    family_fuel_candidates, header_fits_protocol, resolve_fuel_key,
};

fn hit(header: &str, request: &str, unit: &str, reading: f64, other: bool) -> FuelHit {
    FuelHit {
        pack: "pack".into(),
        key: 1,
        name: "Fuel level".into(),
        header: header.into(),
        request: request.into(),
        response: String::new(),
        unit: unit.into(),
        source: "test".into(),
        unconfirmed: false,
        other_models: other,
        reading: Some(reading),
    }
}

#[test]
fn protocol_keeps_can_headers_off_legacy_buses() {
    assert!(header_fits_protocol("7E0", '6'));
    assert!(!header_fits_protocol("7E0", '1'));
    assert!(header_fits_protocol("C410F1", '1'));
    assert!(!header_fits_protocol("C410F1", '6'));
    assert!(!header_fits_protocol("C410F1", '2'));
    assert!(header_fits_protocol("18DA10F1", '7'));
    assert!(!header_fits_protocol("18DA10F1", '6'));
    assert!(!header_fits_protocol("", '6'));
}

#[test]
fn the_1999_e_series_pack_is_a_pwm_candidate_and_not_a_can_one() {
    let pwm = exact_fuel_candidates("Ford", "E-Series", 1999, 1999, 1999, '1');
    assert!(
        pwm.iter()
            .any(|h| h.request == "2216C1" && h.header == "C410F1"),
        "{pwm:?}"
    );
    assert!(pwm.iter().all(|h| h.header.len() == 6), "{pwm:?}");
    let can = exact_fuel_candidates("Ford", "E-Series", 1999, 1999, 1999, '6');
    assert!(
        can.iter().all(|h| h.header != "C410F1"),
        "PWM header must not be sent on CAN: {can:?}"
    );
    assert!(
        can.iter()
            .any(|h| h.request == "2216C1" && h.header == "7E0"),
        "OBDb lists the later CAN identifier for this model: {can:?}"
    );
}

#[test]
fn family_search_stays_inside_the_maker_and_skips_the_alarm_unit() {
    let family = family_fuel_candidates("MG", "MG4", 2023, 2022, 2030, '6');
    assert!(family.iter().all(|h| h.header != "740"), "{family:?}");
    assert!(family.iter().all(|h| h.other_models));
    let ford = family_fuel_candidates("Ford", "E-Series", 2018, 2018, 2018, '6');
    assert!(
        ford.iter().all(|h| !h.source.contains("Toyota")),
        "{ford:?}"
    );
}

#[test]
fn one_percent_answer_of_this_model_is_taken_and_can_be_switched_off() {
    let answered = vec![hit("7E0", "2216C1", "%", 40.0, false)];
    match decide_fuel_answers(&answered, false, true) {
        FuelSearch::Selected {
            enabled,
            needs_confirmation,
            hit,
            ..
        } => {
            assert!(enabled);
            assert!(!needs_confirmation);
            assert_eq!(hit.request, "2216C1");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_family_answer_waits_for_the_owner() {
    let answered = vec![hit("7E0", "22002F", "%", 55.0, true)];
    match decide_fuel_answers(&answered, true, true) {
        FuelSearch::Selected {
            enabled,
            needs_confirmation,
            ..
        } => {
            assert!(!enabled);
            assert!(needs_confirmation);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn disagreeing_percent_answers_ask_the_owner() {
    let answered = vec![
        hit("7E0", "2216C1", "%", 40.0, false),
        hit("720", "226185", "%", 41.0, false),
    ];
    match decide_fuel_answers(&answered, false, true) {
        FuelSearch::Choose { choices } => assert_eq!(choices.len(), 2),
        other => panic!("{other:?}"),
    }
}

#[test]
fn nothing_of_this_model_offers_the_family_search() {
    assert_eq!(
        decide_fuel_answers(&[], false, true),
        FuelSearch::OfferFamily
    );
    assert_eq!(decide_fuel_answers(&[], true, true), FuelSearch::NoneFound);
}

#[test]
fn unknown_brand_or_year_is_not_probed() {
    assert!(!car_known("", 1999, 0, 0));
    assert!(!car_known("Ford", 0, 0, 0));
    assert!(car_known("Ford", 1999, 0, 0));
    assert!(car_known("Ford", 0, 1992, 2014));
}

#[test]
fn unitless_fuel_values_are_left_out_of_the_search() {
    for (brand, model, year) in [
        ("BMW", "3 Series", 2015),
        ("BMW", "5 Series", 2015),
        ("Volkswagen", "Golf", 2015),
        ("Ford", "E-Series", 1999),
    ] {
        let exact = exact_fuel_candidates(brand, model, year, year, year, '6');
        assert!(
            exact.iter().all(|h| !h.unit.is_empty()),
            "{brand} {model} exact had unitless hit: {exact:?}"
        );
        let family = family_fuel_candidates(brand, model, year, year, year, '6');
        assert!(
            family.iter().all(|h| !h.unit.is_empty()),
            "{brand} {model} family had unitless hit: {family:?}"
        );
    }
}

#[test]
fn identical_signals_across_packs_are_deduplicated() {
    let malibu = family_fuel_candidates("Chevrolet", "Malibu", 2010, 2010, 2010, '6');
    let golf = family_fuel_candidates("VW", "Golf", 2015, 2015, 2015, '6');
    let a4 = family_fuel_candidates("Audi", "A4", 2007, 2007, 2007, '6');
    assert!(
        !malibu.is_empty() && malibu.len() <= 15,
        "malibu: {}",
        malibu.len()
    );
    assert!(!golf.is_empty() && golf.len() <= 35, "golf: {}", golf.len());
    assert!(!a4.is_empty() && a4.len() <= 35, "a4: {}", a4.len());
}

#[test]
fn resolve_fuel_key_finds_built_in_and_obdb_values_without_stored_keys() {
    let e350 = exact_fuel_candidates("Ford", "E-Series", 1999, 1999, 1999, '1');
    let hit = e350
        .iter()
        .find(|h| h.request == "2216C1")
        .expect("E-350 hit");
    assert_eq!(
        resolve_fuel_key(&hit.pack, &hit.header, &hit.request, &hit.name),
        Some(hit.key)
    );
    let e350_can = exact_fuel_candidates("Ford", "E-Series", 1999, 1999, 1999, '6');
    let ghit = e350_can
        .iter()
        .find(|h| h.request == "2216C1")
        .expect("E-350 OBDb hit");
    assert_eq!(
        resolve_fuel_key(&ghit.pack, &ghit.header, &ghit.request, &ghit.name),
        Some(ghit.key)
    );
    assert_eq!(resolve_fuel_key("", "C410F1", "2216C1", "Fuel level"), None);
    assert_eq!(
        resolve_fuel_key("no-such-pack", "7E0", "22002F", "Fuel"),
        None
    );
}
