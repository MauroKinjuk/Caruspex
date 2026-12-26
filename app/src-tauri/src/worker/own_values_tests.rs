// The own values of a car: switched off, read along as a source, and in place
// of a standard PID. Against the demo car.
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use caruspex_demo::{DemoOptions, DemoTransport};
use caruspex_record::{CustomPid, USER_KEY_BASE};

use super::own_values::{OwnValues, StandIn};
use super::tests::Collect;
use super::*;

const OIL: i32 = USER_KEY_BASE;
const TWICE: i32 = USER_KEY_BASE + 1;
const DEEPER: i32 = USER_KEY_BASE + 2;
const SILENT: i32 = USER_KEY_BASE + 3;

fn pid(key: i32, name: &str, request: &str, equation: &str) -> CustomPid {
    CustomPid {
        key,
        name: name.into(),
        request: request.into(),
        header: if request.is_empty() { "" } else { "7E0" }.into(),
        equation: equation.into(),
        unit: "%".into(),
        ..CustomPid::default()
    }
}

fn worker() -> (Worker, Arc<Collect>) {
    let sink = Arc::new(Collect::default());
    let mut worker = Worker::new(sink.clone(), Arc::new(AtomicBool::new(false)));
    worker.apply_settings(AppSettings::default());
    *worker.user_pids.lock().unwrap() = vec![
        pid(OIL, "Oil level", "221001", "A*100/255"),
        pid(TWICE, "Twice", "", "2*val{Oil level}"),
        pid(DEEPER, "Deeper", "", "val{Twice}+1"),
        pid(SILENT, "Silent", "22FFF1", "A"),
    ];
    worker.handle(Job::OpenTransport {
        transport: Box::new(DemoTransport::new(DemoOptions {
            latency_scale: 0.0,
            engine_start_seconds: 0.0,
            ..DemoOptions::default()
        })),
        protocol_order: "6".into(),
    });
    sink.take();
    (worker, sink)
}

fn stand_in(pid: i32, key: i32, always: bool) -> StandIn {
    StandIn {
        pid,
        key,
        always,
        factor: 1.0,
        offset: 0.0,
    }
}

fn off(keys: &[i32]) -> OwnValues {
    OwnValues {
        off: keys.iter().copied().collect(),
        ..OwnValues::default()
    }
}

/// The rows of `ticks` rounds, by key.
fn rows(worker: &mut Worker, sink: &Collect, ticks: usize) -> Vec<(i64, f64, String)> {
    for _ in 0..ticks {
        worker.poll_tick();
    }
    worker.send_waiting();
    Collect::live_rows(&sink.take())
        .iter()
        .map(|r| {
            (
                r["pid"].as_i64().unwrap(),
                r["value"].as_f64().unwrap(),
                r["reason"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

fn of(rows: &[(i64, f64, String)], key: i32) -> Option<&(i64, f64, String)> {
    rows.iter().find(|r| r.0 == i64::from(key))
}

#[test]
fn a_derived_value_brings_its_sources_along() {
    let (mut worker, sink) = worker();
    worker.handle(Job::StartLive(Vec::new()));
    worker.handle(Job::StartCustomPoll(vec![DEEPER]));
    let seen = rows(&mut worker, &sink, 1);
    let value = of(&seen, DEEPER).expect("worked out").1;
    assert!(value > 1.0, "{seen:?}");
    // The sources were not asked for, so they are not shown.
    assert!(of(&seen, OIL).is_none() && of(&seen, TWICE).is_none());
    // The single question of a quiet car brings them along as well.
    worker.probe_quiet_car();
    worker.send_waiting();
    let events = sink.take();
    assert!(
        Collect::live_rows(&events)
            .iter()
            .any(|r| r["pid"] == DEEPER)
    );
}

#[test]
fn a_value_that_is_off_is_not_asked_and_its_derived_value_says_so() {
    let (mut worker, sink) = worker();
    worker.handle(Job::SetOwnValues(off(&[OIL])));
    worker.handle(Job::StartLive(Vec::new()));
    worker.handle(Job::StartCustomPoll(vec![OIL, DEEPER]));
    let seen = rows(&mut worker, &sink, 1);
    assert!(of(&seen, OIL).is_none(), "{seen:?}");
    let reason = &of(&seen, DEEPER).expect("shown as missing").2;
    assert!(reason.contains("Oil level"), "{reason}");
    // Switched on again it goes on by itself.
    worker.handle(Job::SetOwnValues(OwnValues::default()));
    let seen = rows(&mut worker, &sink, 1);
    assert!(of(&seen, OIL).is_some());
    assert!(of(&seen, DEEPER).unwrap().2.is_empty());
}

#[test]
fn with_everything_off_the_car_does_not_count_as_quiet() {
    let (mut worker, sink) = worker();
    worker.handle(Job::SetOwnValues(off(&[OIL])));
    worker.handle(Job::StartLive(Vec::new()));
    worker.handle(Job::StartCustomPoll(vec![OIL]));
    assert!(rows(&mut worker, &sink, 30).is_empty());
    assert!(!worker.car_is_quiet());
}

#[test]
fn an_own_value_stands_in_for_a_missing_standard_pid() {
    let (mut worker, sink) = worker();
    worker.supported.remove(&0x2F);
    assert!(!worker.supported.is_empty());
    worker.handle(Job::SetOwnValues(OwnValues {
        stand_ins: vec![stand_in(0x2F, TWICE, false), stand_in(0x0C, OIL, false)],
        ..OwnValues::default()
    }));
    let events = sink.take();
    // Only the missing one is new to the pages, and its tile is filled.
    let told = Collect::named(&events, "stand_ins");
    assert_eq!(told[0]["pids"], json!([0x2F]));
    let tile = &Collect::live_rows(&events)[0];
    assert_eq!(tile["pid"], 0x2F);
    assert_eq!(tile["unit"], "%");

    worker.handle(Job::StartLive(vec![0x0C, 0x2F]));
    worker.handle(Job::StartCustomPoll(Vec::new()));
    let seen = rows(&mut worker, &sink, 2);
    assert!(of(&seen, 0x2F).is_some(), "{seen:?}");
    // The engine speed is there, so it stays the one of the car.
    assert!(of(&seen, 0x0C).unwrap().1 > 100.0, "{seen:?}");
    assert!(of(&seen, TWICE).is_none());
}

#[test]
fn always_falls_back_to_the_car_and_converts_the_unit() {
    let (mut worker, sink) = worker();
    let mut warm = stand_in(0x0F, OIL, true);
    warm.factor = 0.0;
    warm.offset = 21.5;
    worker.handle(Job::SetOwnValues(OwnValues {
        stand_ins: vec![warm, stand_in(0x0C, SILENT, true)],
        ..OwnValues::default()
    }));
    worker.handle(Job::StartLive(vec![0x0C, 0x0F]));
    let seen = rows(&mut worker, &sink, 1);
    assert_eq!(of(&seen, 0x0F).unwrap().1, 21.5);
    // The value did not answer, the car has the PID.
    assert!(of(&seen, 0x0C).unwrap().1 > 100.0, "{seen:?}");
}

#[test]
fn text_missing_and_invalid_equations_produce_distinct_live_rows_and_skip_stand_ins() {
    let (mut worker, sink) = worker();
    const GEAR: i32 = USER_KEY_BASE + 10;
    const BLANK: i32 = USER_KEY_BASE + 11;
    const OMITTED: i32 = USER_KEY_BASE + 12;
    const BAD: i32 = USER_KEY_BASE + 13;
    *worker.user_pids.lock().unwrap() = vec![
        pid(OIL, "Oil level", "221001", "A*100/255"),
        pid(
            GEAR,
            "Gear",
            "",
            "if val{Oil level} ge 0 then 'Drive' else 'Park'",
        ),
        pid(
            BLANK,
            "Blank",
            "",
            "if val{Oil level} lt 0 then 'X' else ''",
        ),
        pid(OMITTED, "Omitted", "", "if val{Oil level} lt 0 then 1"),
        pid(BAD, "Bad", "", "val{Gear} + 1"),
    ];
    // Stand-in backed by a text PID must never turn into 0 for the standard PID.
    worker.handle(Job::SetOwnValues(OwnValues {
        stand_ins: vec![stand_in(0x0D, GEAR, true)],
        ..OwnValues::default()
    }));
    worker.handle(Job::StartCustomPoll(vec![GEAR, BLANK, OMITTED, BAD]));
    sink.take();
    worker.poll_tick();
    worker.send_waiting();
    let got = Collect::live_rows(&sink.take());
    let find = |k: i32| got.iter().find(|r| r["pid"].as_i64() == Some(i64::from(k)));

    let gear = find(GEAR).expect("text row emitted");
    assert_eq!(gear["text"], "Drive");
    assert_eq!(gear["isText"], true);
    assert!(gear.get("invalid").is_none());

    let blank = find(BLANK).expect("empty text row emitted");
    assert_eq!(blank["text"], "");
    assert_eq!(blank["isText"], true);
    assert!(blank.get("invalid").is_none());

    let omitted = find(OMITTED).expect("missing row emitted");
    assert!(omitted["reason"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(omitted.get("invalid").is_none());

    let bad = find(BAD).expect("invalid row emitted");
    assert_eq!(bad["text"], "#");
    assert_eq!(bad["invalid"], true);
    assert!(bad["reason"].as_str().is_some_and(|s| !s.is_empty()));

    // Standard PID 0x0D fell back to the car's own speed rather than using 0 from the text PID.
    if let Some(speed) = find(0x0D) {
        assert!(speed.get("isText").is_none());
    }
}

#[test]
fn persisted_equation_state_survives_end_live_and_rehydrates_in_new_worker() {
    use caruspex_record::PersistedPidState;
    use std::collections::HashMap;

    const KEPT: i32 = USER_KEY_BASE + 20;
    const EPHEMERAL: i32 = USER_KEY_BASE + 21;
    let kept_ref = "own|Kept|221001|7E0".to_string();

    let make_pids = || {
        vec![
            pid(KEPT, "Kept", "221001", "RAVG(A)"),
            pid(EPHEMERAL, "Ephemeral", "221001", "RAVG(A)"),
        ]
    };

    let (mut worker, events) = worker();
    *worker.user_pids.lock().unwrap() = make_pids();
    let mut persist = HashMap::new();
    persist.insert(KEPT, kept_ref.clone());
    worker.set_own_values(OwnValues {
        car_id: "car-test-1".to_string(),
        persist: persist.clone(),
        ..OwnValues::default()
    });

    // Poll once so both KEPT and EPHEMERAL populate EquationState.
    let _ = worker.ask_custom(&[KEPT, EPHEMERAL]);
    assert!(worker.equation_state.has_pid_state(KEPT));
    assert!(worker.equation_state.has_pid_state(EPHEMERAL));

    // end_live saves tagged state, clears untagged EPHEMERAL, and keeps KEPT.
    worker.end_live();
    assert!(worker.equation_state.has_pid_state(KEPT));
    assert!(!worker.equation_state.has_pid_state(EPHEMERAL));

    let saved_payload = events
        .take()
        .into_iter()
        .rev()
        .find(|(name, _)| name == "equation_state_saved")
        .map(|(_, v)| v)
        .expect("equation_state_saved emitted on end_live");
    assert_eq!(saved_payload["carId"], "car-test-1");
    let snap: PersistedPidState =
        serde_json::from_value(saved_payload["states"][&kept_ref].clone())
            .expect("valid persisted snapshot");

    // Manual reset clears KEPT's live state.
    worker.reset_custom_pid_state(KEPT);
    assert!(!worker.equation_state.has_pid_state(KEPT));

    // A brand-new Worker hydrates KEPT from saved_state!
    let (mut worker2, _) = self::worker();
    *worker2.user_pids.lock().unwrap() = make_pids();
    let mut saved_state = HashMap::new();
    saved_state.insert(KEPT, snap);
    worker2.set_own_values(OwnValues {
        car_id: "car-test-1".to_string(),
        persist,
        saved_state,
        ..OwnValues::default()
    });
    assert!(worker2.equation_state.has_pid_state(KEPT));
}
