//! The cases David Lang (davidelang) wrote for issues 421 and 422 in pull
//! requests 429 and 430, against the equations as they were merged. The small
//! part above the tests gives them the calls they were written for.

use std::collections::HashMap;

use caruspex_record::{EquationFault, EquationState, EquationValues, TorqueEquation};

/// A value without the number a looked-up text carries.
#[derive(Clone, Debug, PartialEq)]
enum EquationValue {
    Number(f64),
    Text(String),
}

impl EquationValue {
    fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            Self::Text(_) => None,
        }
    }
}

fn plain(value: caruspex_record::EquationValue) -> EquationValue {
    match value {
        caruspex_record::EquationValue::Number(n) => EquationValue::Number(n),
        caruspex_record::EquationValue::Text { text, .. } => EquationValue::Text(text),
    }
}

/// Values by name.
struct MapVals(HashMap<&'static str, EquationValue>);

impl EquationValues for MapVals {
    fn baro_psi(&self) -> Option<f64> {
        None
    }
    fn named(&self, name: &str) -> Option<caruspex_record::EquationValue> {
        self.0.get(name).map(|v| match v {
            EquationValue::Number(n) => caruspex_record::EquationValue::Number(*n),
            EquationValue::Text(text) => caruspex_record::EquationValue::Text {
                text: text.clone(),
                number: None,
            },
        })
    }
    fn by_pid(&self, _pid: &str) -> Option<caruspex_record::EquationValue> {
        None
    }
    fn knows(&self, _reference: &str) -> bool {
        false
    }
}

type Outcome = Result<Option<EquationValue>, String>;

/// `None` is missing data, `Err` a result that is wrong.
fn outcome(value: Result<caruspex_record::EquationValue, EquationFault>) -> Outcome {
    match value {
        Ok(value) => Ok(Some(plain(value))),
        Err(EquationFault::Invalid(why)) => Err(why),
        Err(_) => Ok(None),
    }
}

trait Evaluate {
    fn evaluate_value(&self, data: &[u8]) -> Outcome;
    fn evaluate_value_with(&self, data: &[u8], values: &dyn EquationValues) -> Outcome;
    fn evaluate_value_with_state(
        &self,
        data: &[u8],
        values: &dyn EquationValues,
        state: &mut EquationState,
        key: i32,
        now: f64,
    ) -> Outcome;
}

impl Evaluate for TorqueEquation {
    fn evaluate_value(&self, data: &[u8]) -> Outcome {
        self.evaluate_value_with(data, &MapVals(HashMap::new()))
    }
    fn evaluate_value_with(&self, data: &[u8], values: &dyn EquationValues) -> Outcome {
        outcome(self.value(data, values, None, 1, 0.0))
    }
    fn evaluate_value_with_state(
        &self,
        data: &[u8],
        values: &dyn EquationValues,
        state: &mut EquationState,
        key: i32,
        now: f64,
    ) -> Outcome {
        outcome(self.value(data, values, Some(state), key, now))
    }
}

fn parses(equation: &str) -> bool {
    TorqueEquation::new(equation).ok()
}

#[test]
fn equations_conditionals_precedence_and_short_circuit() {
    let eval_v = |eq: &str, data: &[u8]| {
        let parsed = TorqueEquation::new(eq);
        assert!(parsed.ok(), "{eq}: {}", parsed.error());
        parsed.evaluate_value(data)
    };

    // Basic if/then/else, case-insensitive keywords, nested else if, and parens.
    let state_eq = "if A lt 1 then 'Off' else if B lt 5 then 'Idle' else 'Moving'";
    assert_eq!(
        eval_v(state_eq, &[0, 0]),
        Ok(Some(EquationValue::Text("Off".into())))
    );
    assert_eq!(
        eval_v(state_eq, &[10, 3]),
        Ok(Some(EquationValue::Text("Idle".into())))
    );
    assert_eq!(
        eval_v(state_eq, &[10, 20]),
        Ok(Some(EquationValue::Text("Moving".into())))
    );

    // Uppercase keywords and parenthesized if inside arithmetic.
    assert_eq!(
        eval_v("10 + (IF A GT 5 THEN 2 ELSE 3)", &[6]),
        Ok(Some(EquationValue::Number(12.0)))
    );
    assert_eq!(
        eval_v("10 + (IF A GT 5 THEN 2 ELSE 3)", &[4]),
        Ok(Some(EquationValue::Number(13.0)))
    );

    // Omitted else evaluates to missing (None), not empty string ''.
    assert_eq!(eval_v("if A gt 0 then B / A", &[0, 10]), Ok(None));
    assert_eq!(
        eval_v("if A gt 0 then B / A", &[2, 10]),
        Ok(Some(EquationValue::Number(5.0)))
    );
    // Explicit else '' returns empty text.
    assert_eq!(
        eval_v("if A gt 0 then 'On' else ''", &[0]),
        Ok(Some(EquationValue::Text(String::new())))
    );

    // Short-circuiting: untaken branch / RHS does not trigger division by zero.
    assert_eq!(
        eval_v("if A ne 0 then B / A else 0", &[0, 10]),
        Ok(Some(EquationValue::Number(0.0)))
    );
    assert_eq!(
        eval_v("(A ne 0) and ((B / A) gt 1)", &[0, 10]),
        Ok(Some(EquationValue::Number(0.0)))
    );
    assert_eq!(
        eval_v("(A eq 0) or ((B / A) gt 1)", &[0, 10]),
        Ok(Some(EquationValue::Number(1.0)))
    );

    // Precedence: if < or < and < not < comparisons < ^ < &/| < </> < +/- < *//
    assert_eq!(
        eval_v("A eq 1 or B eq 2 and C eq 3", &[1, 0, 0]),
        Ok(Some(EquationValue::Number(1.0)))
    );
    assert_eq!(
        eval_v("not A lt B", &[5, 3]),
        Ok(Some(EquationValue::Number(1.0)))
    );
    assert_eq!(
        eval_v("not A lt B", &[2, 3]),
        Ok(Some(EquationValue::Number(0.0)))
    );
    assert_eq!(
        eval_v("2 ^ 3 eq 8", &[]),
        Ok(Some(EquationValue::Number(1.0)))
    );
    assert_eq!(
        eval_v("((A < 8) + B) gt 256", &[1, 1]),
        Ok(Some(EquationValue::Number(1.0)))
    );

    // Chained comparisons are a parse error.
    assert!(!parses("A lt B lt C"));
    assert!(!parses("A lt B eq C"));
    assert!(parses("(A lt B) and (B lt C)"));
    assert_eq!(
        eval_v("if (A lt B) and (B lt C) then 1 else 0", &[1, 2, 3]),
        Ok(Some(EquationValue::Number(1.0)))
    );
    assert_eq!(
        eval_v("if (A lt B) and (B lt C) then 1 else 0", &[1, 5, 3]),
        Ok(Some(EquationValue::Number(0.0)))
    );

    // Zero collision with 2-letter byte variables (LT, GT, OR, EQ, IF, etc.).
    let lt_idx = TorqueEquation::byte_index("LT").unwrap();
    let gt_idx = TorqueEquation::byte_index("GT").unwrap();
    let if_idx = TorqueEquation::byte_index("IF").unwrap();
    let mut big = vec![0u8; gt_idx.max(lt_idx).max(if_idx) + 1];
    big[lt_idx] = 4;
    big[gt_idx] = 9;
    big[if_idx] = 3;
    assert_eq!(
        eval_v("LT lt GT", &big),
        Ok(Some(EquationValue::Number(1.0)))
    );
    assert_eq!(
        eval_v("LT gt GT", &big),
        Ok(Some(EquationValue::Number(0.0)))
    );
    // Byte IF in real EV BMS answers (e.g. INT16(IE:IF)) and inside if expressions.
    assert_eq!(
        eval_v("if IF lt 5 then IF else 0", &big),
        Ok(Some(EquationValue::Number(3.0)))
    );
    assert_eq!(
        eval_v("MIN(INT16(IE:IF)/1000:65.53)", &big),
        Ok(Some(EquationValue::Number(0.003)))
    );

    // Broken if syntax is rejected.
    assert!(!parses("if A gt 0"));
    assert!(!parses("if A gt 0 then"));
    assert!(!parses("if A gt 0 then 1 else"));
    // As merged, a sign may stand before an if.
    assert_eq!(
        eval_v("-if A gt 0 then 1 else 2", &[0]),
        Ok(Some(EquationValue::Number(-2.0)))
    );
}

#[test]
fn equations_typed_comparisons_and_string_functions() {
    let eval_v = |eq: &str, data: &[u8]| {
        let parsed = TorqueEquation::new(eq);
        assert!(parsed.ok(), "{eq}: {}", parsed.error());
        parsed.evaluate_value(data)
    };

    // Numeric vs lexical string comparison: 2 lt 10, but '2' gt '10'.
    assert_eq!(eval_v("2 lt 10", &[]), Ok(Some(EquationValue::Number(1.0))));
    assert_eq!(
        eval_v("'2' gt '10'", &[]),
        Ok(Some(EquationValue::Number(1.0)))
    );
    assert_eq!(
        eval_v("'2' lt '10'", &[]),
        Ok(Some(EquationValue::Number(0.0)))
    );

    // Exact f64 equality and tolerance idiom.
    assert_eq!(
        eval_v("1.5 eq 1.5", &[]),
        Ok(Some(EquationValue::Number(1.0)))
    );
    assert_eq!(
        eval_v("1.5 ne 1.6", &[]),
        Ok(Some(EquationValue::Number(1.0)))
    );
    assert_eq!(
        eval_v("if ABS(A - B) lt 0.01 then 1 else 0", &[5, 5]),
        Ok(Some(EquationValue::Number(1.0)))
    );

    // Case-sensitive Unicode code-point comparison + LOWER / UPPER.
    assert_eq!(
        eval_v("'a' gt 'A'", &[]),
        Ok(Some(EquationValue::Number(1.0)))
    );
    assert_eq!(
        eval_v("LOWER('Park') eq 'park'", &[]),
        Ok(Some(EquationValue::Number(1.0)))
    );
    assert_eq!(
        eval_v("UPPER('park') eq 'PARK'", &[]),
        Ok(Some(EquationValue::Number(1.0)))
    );

    // Mixed number/string comparison is an explicit evaluation error.
    assert!(eval_v("'2' lt 10", &[]).is_err());
    assert!(eval_v("2 eq '2'", &[]).is_err());
    assert!(eval_v("if 'yes' then 1 else 0", &[]).is_err());

    // STR, NUM, CONCAT, CONTAINS, LEN.
    assert_eq!(
        eval_v("STR(42)", &[]),
        Ok(Some(EquationValue::Text("42".into())))
    );
    assert_eq!(
        eval_v("STR(3.5)", &[]),
        Ok(Some(EquationValue::Text("3.5".into())))
    );
    assert_eq!(
        eval_v("STR('ok')", &[]),
        Ok(Some(EquationValue::Text("ok".into())))
    );
    assert_eq!(
        eval_v("NUM('42.5')", &[]),
        Ok(Some(EquationValue::Number(42.5)))
    );
    assert_eq!(
        eval_v("NUM(' -3.5 ')", &[]),
        Ok(Some(EquationValue::Number(-3.5)))
    );
    assert_eq!(eval_v("NUM(7)", &[]), Ok(Some(EquationValue::Number(7.0))));
    assert!(eval_v("NUM('abc')", &[]).is_err());
    assert!(eval_v("NUM('NaN')", &[]).is_err());
    assert!(eval_v("NUM('')", &[]).is_err());

    assert_eq!(
        eval_v("CONCAT('Gear ':STR(A):'!')", &[3]),
        Ok(Some(EquationValue::Text("Gear 3!".into())))
    );
    // As merged, a number needs no STR() here.
    assert_eq!(
        eval_v("CONCAT('Gear ':A)", &[3]),
        Ok(Some(EquationValue::Text("Gear 3".into())))
    );
    assert_eq!(
        eval_v("CONTAINS('Closed loop':'loop')", &[]),
        Ok(Some(EquationValue::Number(1.0)))
    );
    assert_eq!(
        eval_v("CONTAINS('Closed loop':'Loop')", &[]),
        Ok(Some(EquationValue::Number(0.0)))
    );
    assert_eq!(
        eval_v("LEN('abc')", &[]),
        Ok(Some(EquationValue::Number(3.0)))
    );
    assert_eq!(
        eval_v("LEN('äöü')", &[]),
        Ok(Some(EquationValue::Number(3.0)))
    );
}

#[test]
fn equations_missing_values_has_coalesce_and_stateful() {
    let mut map = HashMap::new();
    map.insert("A", EquationValue::Number(10.0));
    map.insert("Gear", EquationValue::Text("Park".into()));
    let values = MapVals(map);

    let eval_with = |eq: &str| {
        let parsed = TorqueEquation::new(eq);
        assert!(parsed.ok(), "{eq}: {}", parsed.error());
        parsed.evaluate_value_with(&[], &values)
    };

    // HAS returns 1 when present, 0 when missing, and propagates errors.
    assert_eq!(
        eval_with("HAS(val{A})"),
        Ok(Some(EquationValue::Number(1.0)))
    );
    assert_eq!(
        eval_with("HAS(val{B})"),
        Ok(Some(EquationValue::Number(0.0)))
    );
    assert_eq!(
        eval_with("if HAS(val{A}) and HAS(val{B}) then val{A} - val{B} else 0"),
        Ok(Some(EquationValue::Number(0.0)))
    );
    assert!(eval_with("HAS(1 / 0)").is_err());

    // COALESCE picks first present argument, short-circuits, or returns None.
    assert_eq!(
        eval_with("COALESCE(val{B}:val{A}:0)"),
        Ok(Some(EquationValue::Number(10.0)))
    );
    assert_eq!(
        eval_with("COALESCE(val{B}:0)"),
        Ok(Some(EquationValue::Number(0.0)))
    );
    assert_eq!(eval_with("COALESCE(val{B}:val{C})"), Ok(None));
    assert_eq!(
        eval_with("COALESCE(val{A}:1 / 0)"),
        Ok(Some(EquationValue::Number(10.0)))
    );

    // Missing condition in if propagates missing.
    assert_eq!(eval_with("if val{B} gt 0 then 1 else 2"), Ok(None));

    // Text value from EquationValues can be used in LOWER / comparisons.
    assert_eq!(
        eval_with("if LOWER(val{Gear}) eq 'park' then 1 else 0"),
        Ok(Some(EquationValue::Number(1.0)))
    );

    // Stateful function skips updating state when its input is missing.
    let mut state = EquationState::new();
    let avg = TorqueEquation::new("AVG(2:val{A})");
    assert_eq!(
        avg.evaluate_value_with_state(&[], &values, &mut state, 77, 1.0),
        Ok(Some(EquationValue::Number(10.0)))
    );
    let empty = MapVals(HashMap::new());
    assert_eq!(
        avg.evaluate_value_with_state(&[], &empty, &mut state, 77, 2.0),
        Ok(None)
    );
    // Next real sample averages with 10.0 (not with 0.0).
    let mut map2 = HashMap::new();
    map2.insert("A", EquationValue::Number(20.0));
    let values2 = MapVals(map2);
    assert_eq!(
        avg.evaluate_value_with_state(&[], &values2, &mut state, 77, 3.0),
        Ok(Some(EquationValue::Number(15.0)))
    );
}

#[test]
fn reset_clears_stateful_subtree_and_ignores_missing_condition() {
    let eq = TorqueEquation::new("RESET(SLEW(0.05:TMED(30:val{Raw})):val{Cond1} or val{Cond2})");
    assert!(eq.ok(), "parse error: {}", eq.error());
    assert!(eq.uses_state());

    let mut state = EquationState::new();
    let mut vals = MapVals(HashMap::new());
    vals.0.insert("Raw", EquationValue::Number(50.0));
    vals.0.insert("Cond1", EquationValue::Number(0.0));
    vals.0.insert("Cond2", EquationValue::Number(0.0));

    // Tick 0: initializes both TMED and SLEW at 50.0.
    assert_eq!(
        eq.evaluate_value_with_state(&[], &vals, &mut state, 10, 0.0),
        Ok(Some(EquationValue::Number(50.0)))
    );

    // Tick 1: Raw jumps to 90.0; TMED median of [50, 90] = 70.0; SLEW moves by at most 0.05 * 10 = 0.5 -> 50.5.
    vals.0.insert("Raw", EquationValue::Number(90.0));
    let v1 = eq
        .evaluate_value_with_state(&[], &vals, &mut state, 10, 10.0)
        .unwrap()
        .unwrap()
        .as_number()
        .unwrap();
    assert!((v1 - 50.5).abs() < 1e-9, "got {v1}");

    // Missing condition: MUST NOT reset! State keeps slewing from 50.5.
    vals.0.remove("Cond1");
    let v2 = eq
        .evaluate_value_with_state(&[], &vals, &mut state, 10, 20.0)
        .unwrap()
        .unwrap()
        .as_number()
        .unwrap();
    assert!(
        (v2 - 51.0).abs() < 1e-9,
        "missing cond should not reset, got {v2}"
    );

    // Trigger reset via Cond2 = 1: clears both TMED and SLEW, snapping immediately to Raw = 90.0.
    vals.0.insert("Cond1", EquationValue::Number(0.0));
    vals.0.insert("Cond2", EquationValue::Number(1.0));
    assert_eq!(
        eq.evaluate_value_with_state(&[], &vals, &mut state, 10, 30.0),
        Ok(Some(EquationValue::Number(90.0)))
    );

    // Condition back to 0: slews from 90.0.
    vals.0.insert("Cond2", EquationValue::Number(0.0));
    vals.0.insert("Raw", EquationValue::Number(80.0));
    let v4 = eq
        .evaluate_value_with_state(&[], &vals, &mut state, 10, 40.0)
        .unwrap()
        .unwrap()
        .as_number()
        .unwrap();
    assert!((v4 - 89.5).abs() < 1e-9, "got {v4}");

    // Resetting INTEGRAL restarts accumulator from 0.
    let int_eq = TorqueEquation::new("RESET(INTEGRAL(val{Flow}):val{Rst})");
    assert!(int_eq.ok());
    let mut istate = EquationState::new();
    let mut ivals = MapVals(HashMap::new());
    ivals.0.insert("Flow", EquationValue::Number(2.0));
    ivals.0.insert("Rst", EquationValue::Number(0.0));
    assert_eq!(
        int_eq.evaluate_value_with_state(&[], &ivals, &mut istate, 11, 0.0),
        Ok(Some(EquationValue::Number(0.0)))
    );
    assert_eq!(
        int_eq.evaluate_value_with_state(&[], &ivals, &mut istate, 11, 5.0),
        Ok(Some(EquationValue::Number(10.0)))
    );
    ivals.0.insert("Rst", EquationValue::Number(1.0));
    assert_eq!(
        int_eq.evaluate_value_with_state(&[], &ivals, &mut istate, 11, 6.0),
        Ok(Some(EquationValue::Number(0.0)))
    );
}

#[test]
fn hold_freezes_number_and_text_values() {
    let eq = TorqueEquation::new("HOLD(val{Fuel}:val{Glitch})");
    assert!(eq.ok(), "{}", eq.error());
    assert!(eq.uses_state());

    let mut state = EquationState::new();
    let mut vals = MapVals(HashMap::new());

    // Frozen before any valid value has been seen -> missing.
    vals.0.insert("Fuel", EquationValue::Number(75.0));
    vals.0.insert("Glitch", EquationValue::Number(1.0));
    assert_eq!(
        eq.evaluate_value_with_state(&[], &vals, &mut state, 20, 0.0),
        Ok(None)
    );

    // Unfrozen -> passes through and remembers 75.0.
    vals.0.insert("Glitch", EquationValue::Number(0.0));
    assert_eq!(
        eq.evaluate_value_with_state(&[], &vals, &mut state, 20, 1.0),
        Ok(Some(EquationValue::Number(75.0)))
    );

    // Frozen -> returns 75.0 even when Fuel changes (or disappears!).
    vals.0.remove("Fuel");
    vals.0.insert("Glitch", EquationValue::Number(1.0));
    assert_eq!(
        eq.evaluate_value_with_state(&[], &vals, &mut state, 20, 2.0),
        Ok(Some(EquationValue::Number(75.0)))
    );

    // Unfrozen with new value -> updates to 70.0.
    vals.0.insert("Fuel", EquationValue::Number(70.0));
    vals.0.insert("Glitch", EquationValue::Number(0.0));
    assert_eq!(
        eq.evaluate_value_with_state(&[], &vals, &mut state, 20, 3.0),
        Ok(Some(EquationValue::Number(70.0)))
    );

    // Text values are supported too.
    let teq = TorqueEquation::new("HOLD(val{Mode}:val{Glitch})");
    vals.0
        .insert("Mode", EquationValue::Text("Drive".to_string()));
    vals.0.insert("Glitch", EquationValue::Number(0.0));
    assert_eq!(
        teq.evaluate_value_with_state(&[], &vals, &mut state, 21, 0.0),
        Ok(Some(EquationValue::Text("Drive".to_string())))
    );
    vals.0
        .insert("Mode", EquationValue::Text("Err".to_string()));
    vals.0.insert("Glitch", EquationValue::Number(1.0));
    assert_eq!(
        teq.evaluate_value_with_state(&[], &vals, &mut state, 21, 1.0),
        Ok(Some(EquationValue::Text("Drive".to_string())))
    );
}

#[test]
fn latch_captures_number_and_text_without_stopping_source() {
    let eq = TorqueEquation::new("LATCH(val{Fuel}:val{Speed} lt 1)");
    assert!(eq.ok(), "{}", eq.error());
    assert!(eq.uses_state());

    let mut state = EquationState::new();
    let mut vals = MapVals(HashMap::new());

    // Before any trigger fires -> missing.
    vals.0.insert("Fuel", EquationValue::Number(60.0));
    vals.0.insert("Speed", EquationValue::Number(50.0));
    assert_eq!(
        eq.evaluate_value_with_state(&[], &vals, &mut state, 30, 0.0),
        Ok(None)
    );

    // Stopped (Speed = 0) -> captures 60.0.
    vals.0.insert("Speed", EquationValue::Number(0.0));
    assert_eq!(
        eq.evaluate_value_with_state(&[], &vals, &mut state, 30, 1.0),
        Ok(Some(EquationValue::Number(60.0)))
    );

    // Moving again (Speed = 40) while Fuel sloshes to 45 -> holds 60.0.
    vals.0.insert("Speed", EquationValue::Number(40.0));
    vals.0.insert("Fuel", EquationValue::Number(45.0));
    assert_eq!(
        eq.evaluate_value_with_state(&[], &vals, &mut state, 30, 2.0),
        Ok(Some(EquationValue::Number(60.0)))
    );

    // Transient missing trigger -> keeps captured 60.0.
    vals.0.remove("Speed");
    assert_eq!(
        eq.evaluate_value_with_state(&[], &vals, &mut state, 30, 3.0),
        Ok(Some(EquationValue::Number(60.0)))
    );

    // Next stop -> captures new Fuel = 55.0.
    vals.0.insert("Speed", EquationValue::Number(0.0));
    vals.0.insert("Fuel", EquationValue::Number(55.0));
    assert_eq!(
        eq.evaluate_value_with_state(&[], &vals, &mut state, 30, 4.0),
        Ok(Some(EquationValue::Number(55.0)))
    );

    // Text value latching.
    let teq = TorqueEquation::new("LATCH(val{Gear}:val{Trig})");
    vals.0
        .insert("Gear", EquationValue::Text("Park".to_string()));
    vals.0.insert("Trig", EquationValue::Number(1.0));
    assert_eq!(
        teq.evaluate_value_with_state(&[], &vals, &mut state, 31, 0.0),
        Ok(Some(EquationValue::Text("Park".to_string())))
    );
    vals.0
        .insert("Gear", EquationValue::Text("Drive".to_string()));
    vals.0.insert("Trig", EquationValue::Number(0.0));
    assert_eq!(
        teq.evaluate_value_with_state(&[], &vals, &mut state, 31, 1.0),
        Ok(Some(EquationValue::Text("Park".to_string())))
    );
}

#[test]
fn tmed_windowed_session_bounded_and_rejects_negative() {
    let mut state = EquationState::new();
    let eq = TorqueEquation::new("TMED(10:A)");
    assert!(eq.ok(), "{}", eq.error());
    assert!(eq.uses_state());

    // Samples inside 10s window: [10, 100, 20] -> median 20 (rejects outlier 100).
    assert_eq!(eq.evaluate_at(&[10], &mut state, 40, 0.0), Ok(10.0));
    assert_eq!(eq.evaluate_at(&[100], &mut state, 40, 2.0), Ok(55.0));
    assert_eq!(eq.evaluate_at(&[20], &mut state, 40, 4.0), Ok(20.0));
    // Even count [10, 100, 20, 30] -> sorted [10, 20, 30, 100] -> median 25.0.
    assert_eq!(eq.evaluate_at(&[30], &mut state, 40, 6.0), Ok(25.0));

    // At t = 15.0, cutoff = 5.0 -> t=0,2,4 expire, leaving [30] + new sample [40] -> median 35.0.
    assert_eq!(eq.evaluate_at(&[40], &mut state, 40, 15.0), Ok(35.0));

    // Negative window is an error.
    let neg = TorqueEquation::new("TMED(-5:A)");
    assert!(neg.evaluate_at(&[10], &mut state, 41, 0.0).is_err());
}
