//! Torque equations: the parser into a small tree and its evaluation on the
//! bytes of an answer.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use caruspex_i18n::l;
use serde::{Deserialize, Serialize};

use super::{is_space, parse_number, trim};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Number,
    Text,
    Byte,
    Negate,
    If,
    Or,
    And,
    Not,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    Add,
    Subtract,
    Multiply,
    Divide,
    ShiftLeft,
    ShiftRight,
    Signed8,
    Signed16,
    Signed24,
    Signed32,
    Int16,
    Int24,
    Int32,
    Min,
    Max,
    Abs,
    Int,
    Bit,
    BitAnd,
    BitOr,
    Power,
    Lookup,
    Baro,
    /// val{Name}
    Named,
    /// [22C218]
    PidRef,
    Avg,
    Ravg,
    Tavg,
    Tmed,
    Ewmaf,
    Rdly,
    Tdly,
    Tot,
    Integral,
    Rate,
    Rmin,
    Rmax,
    Slew,
    Hold,
    Latch,
    Reset,
    Str,
    Num,
    Concat,
    Contains,
    Len,
    Lower,
    Upper,
    Has,
    Coalesce,
}

impl Op {
    fn is_stateful(self) -> bool {
        matches!(
            self,
            Self::Avg
                | Self::Ravg
                | Self::Tavg
                | Self::Tmed
                | Self::Ewmaf
                | Self::Rdly
                | Self::Tdly
                | Self::Tot
                | Self::Integral
                | Self::Rate
                | Self::Rmin
                | Self::Rmax
                | Self::Slew
                | Self::Hold
                | Self::Latch
                | Self::Reset
        )
    }
}

/// A typed result of evaluating a custom PID equation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum EquationValue {
    /// A finite numeric value.
    Number(f64),
    /// A text value (for example from `if ... then 'Idle'` or `LOOKUP`).
    Text(String),
}

impl EquationValue {
    pub fn as_number(&self) -> Option<f64> {
        match self {
            Self::Number(v) => Some(*v),
            Self::Text(_) => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Number(_) => None,
            Self::Text(s) => Some(s),
        }
    }

    pub fn is_number(&self) -> bool {
        matches!(self, Self::Number(_))
    }

    pub fn is_text(&self) -> bool {
        matches!(self, Self::Text(_))
    }
}

/// Internal evaluation outcome distinguishing a present value from missing data
/// (and recording an unresolved reference name, if that caused the missingness).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum EvalOutcome {
    Value(EquationValue),
    Missing(Option<String>),
}

/// Other values an equation can use besides the bytes of its own answer.
///
/// `BARO()` is the barometric pressure in psi. `val{Name}` is the current
/// value of the PID with that full or short name, and `[22C218]` the current
/// value of the PID with that ModeAndPID. `None` means the value is not
/// available in this round.
pub trait EquationValues {
    fn baro_psi(&self) -> Option<f64>;
    fn named(&self, name: &str) -> Option<f64>;
    fn by_pid(&self, pid: &str) -> Option<f64>;

    /// Typed lookup for `val{Name}`. Defaults to wrapping [`Self::named`].
    fn named_value(&self, name: &str) -> Option<EquationValue> {
        self.named(name).map(EquationValue::Number)
    }

    /// Typed lookup for `[pid]`. Defaults to wrapping [`Self::by_pid`].
    fn by_pid_value(&self, pid: &str) -> Option<EquationValue> {
        self.by_pid(pid).map(EquationValue::Number)
    }
}

/// No other values: `BARO()`, `val{...}` and `[...]` cannot be evaluated.
struct NoValues;

impl EquationValues for NoValues {
    fn baro_psi(&self) -> Option<f64> {
        None
    }
    fn named(&self, _name: &str) -> Option<f64> {
        None
    }
    fn by_pid(&self, _pid: &str) -> Option<f64> {
        None
    }
}

struct FunctionSpec {
    name: &'static str,
    op: Op,
    min_args: usize,
    max_args: usize,
}

impl FunctionSpec {
    const fn fixed(name: &'static str, op: Op, arguments: usize) -> Self {
        Self {
            name,
            op,
            min_args: arguments,
            max_args: arguments,
        }
    }

    const fn range(name: &'static str, op: Op, min_args: usize, max_args: usize) -> Self {
        Self {
            name,
            op,
            min_args,
            max_args,
        }
    }
}

const FUNCTIONS: &[FunctionSpec] = &[
    FunctionSpec::fixed("SIGNED", Op::Signed8, 1),
    FunctionSpec::fixed("SIGNED8", Op::Signed8, 1),
    FunctionSpec::fixed("SIGNED16", Op::Signed16, 1),
    FunctionSpec::fixed("SIGNED24", Op::Signed24, 1),
    FunctionSpec::fixed("SIGNED32", Op::Signed32, 1),
    FunctionSpec::fixed("INT16", Op::Int16, 2),
    FunctionSpec::fixed("INT24", Op::Int24, 3),
    FunctionSpec::fixed("INT32", Op::Int32, 4),
    FunctionSpec::fixed("MIN", Op::Min, 2),
    FunctionSpec::fixed("MAX", Op::Max, 2),
    FunctionSpec::fixed("ABS", Op::Abs, 1),
    FunctionSpec::fixed("INT", Op::Int, 1),
    FunctionSpec::fixed("BIT", Op::Bit, 2),
    FunctionSpec::fixed("AVG", Op::Avg, 2),
    FunctionSpec::fixed("RAVG", Op::Ravg, 1),
    FunctionSpec::fixed("TAVG", Op::Tavg, 2),
    FunctionSpec::fixed("TMED", Op::Tmed, 2),
    FunctionSpec::fixed("EWMAF", Op::Ewmaf, 2),
    FunctionSpec::fixed("RDLY", Op::Rdly, 2),
    FunctionSpec::fixed("TDLY", Op::Tdly, 2),
    FunctionSpec::fixed("TOT", Op::Tot, 2),
    FunctionSpec::fixed("INTEGRAL", Op::Integral, 1),
    FunctionSpec::fixed("RATE", Op::Rate, 1),
    FunctionSpec::range("RMIN", Op::Rmin, 1, 2),
    FunctionSpec::range("RMAX", Op::Rmax, 1, 2),
    FunctionSpec::fixed("SLEW", Op::Slew, 2),
    FunctionSpec::fixed("HOLD", Op::Hold, 2),
    FunctionSpec::fixed("LATCH", Op::Latch, 2),
    FunctionSpec::fixed("RESET", Op::Reset, 2),
    FunctionSpec::fixed("STR", Op::Str, 1),
    FunctionSpec::fixed("NUM", Op::Num, 1),
    FunctionSpec::range("CONCAT", Op::Concat, 2, usize::MAX),
    FunctionSpec::fixed("CONTAINS", Op::Contains, 2),
    FunctionSpec::fixed("LEN", Op::Len, 1),
    FunctionSpec::fixed("LOWER", Op::Lower, 1),
    FunctionSpec::fixed("UPPER", Op::Upper, 1),
    FunctionSpec::fixed("HAS", Op::Has, 1),
    FunctionSpec::range("COALESCE", Op::Coalesce, 2, usize::MAX),
];

/// Upper bound on sample-count ring buffers (`AVG`, `RDLY`) so a bad CSV
/// cannot allocate unbounded memory.
const MAX_WINDOW_SAMPLES: usize = 1024;
/// Upper bound on the stored on-intervals of a windowed `TOT`. Intervals that
/// touch are joined, so the bound is only reached when the value switches
/// between zero and non-zero more often than this inside the window; then the
/// oldest intervals are joined into coarser ones (see `TotSegment`).
const MAX_TIME_QUEUE: usize = 1024;
/// Upper bound on the timed samples of `TDLY`, `RMIN` and `RMAX`. At ten
/// readings a second it holds almost two hours in one megabyte; a longer
/// window than that loses its oldest samples instead of growing without end.
const MAX_TIMED_SAMPLES: usize = 65_536;
/// Upper bound on the stored samples of `TMED` (including `TMED(0:...)` over
/// an entire session) so memory, per-tick median work, and persisted snapshots
/// stay bounded on long drives.
pub const MAX_TMED_SAMPLES: usize = 4096;
/// One interval in which the value of `TOT` was not zero, from `start` to
/// `end`. `on` is the part of it that counts; it equals `end - start` unless
/// the interval limit joined several intervals, in which case the gaps
/// between them are not counted.
#[derive(Clone, Copy, Debug)]
struct TotSegment {
    start: f64,
    end: f64,
    on: f64,
}

impl TotSegment {
    /// Seconds of this interval inside the window that starts at `cutoff`.
    fn inside(&self, cutoff: f64) -> f64 {
        if self.end <= cutoff {
            return 0.0;
        }
        if self.start >= cutoff {
            return self.on;
        }
        let span = self.end - self.start;
        if span <= 0.0 {
            return 0.0;
        }
        if self.on >= span {
            // On for the whole interval: the part after the cutoff is exact.
            return self.end - cutoff;
        }
        // Joined intervals: assume the on-time is spread evenly.
        self.on * (self.end - cutoff) / span
    }
}

/// Drops the samples that left the window (before `cutoff`) from a
/// monotonic deque of `RMIN`/`RMAX` candidates, oldest first. The newest
/// sample stays even when the window is shorter than the time since it.
fn drop_expired(samples: &mut VecDeque<(f64, f64)>, cutoff: f64) {
    while samples.len() > 1 && samples.front().is_some_and(|&(t, _)| t < cutoff) {
        samples.pop_front();
    }
}

/// Adds a timed sample and drops the oldest one beyond [`MAX_TIMED_SAMPLES`].
fn push_sample(samples: &mut VecDeque<(f64, f64)>, now: f64, value: f64) {
    if samples.len() >= MAX_TIMED_SAMPLES {
        samples.pop_front();
    }
    samples.push_back((now, value));
}

#[derive(Clone, Debug)]
enum SlotState {
    Avg(VecDeque<f64>),
    Ravg {
        mean: f64,
        count: u64,
    },
    Tavg {
        value: f64,
        /// `None` immediately after restoring or re-anchoring so the offline
        /// gap is never applied as elapsed `dt`.
        last_time: Option<f64>,
    },
    Tmed {
        samples: VecDeque<(f64, f64)>,
    },
    Ewmaf {
        value: f64,
    },
    Rdly(VecDeque<f64>),
    Tdly {
        first_time: f64,
        /// Recent readings, oldest first, kept back to the delay.
        samples: VecDeque<(f64, f64)>,
    },
    Tot {
        total: f64,
        last_time: Option<f64>,
        segments: VecDeque<TotSegment>,
    },
    Integral {
        acc: f64,
        prev: f64,
        last_time: Option<f64>,
    },
    Rate {
        prev: f64,
        last_time: Option<f64>,
    },
    Rmin {
        best: f64,
        samples: VecDeque<(f64, f64)>,
    },
    Rmax {
        best: f64,
        samples: VecDeque<(f64, f64)>,
    },
    Slew {
        value: f64,
        last_time: Option<f64>,
    },
    Hold {
        value: EquationValue,
    },
    Latch {
        value: EquationValue,
    },
}

impl SlotState {
    /// Clears any in-session timestamp anchor so the next sample re-anchors
    /// without integrating an idle or parked gap as driving `dt`.
    fn reanchor(&mut self) {
        match self {
            Self::Tavg { last_time, .. }
            | Self::Tot { last_time, .. }
            | Self::Integral { last_time, .. }
            | Self::Rate { last_time, .. }
            | Self::Slew { last_time, .. } => {
                *last_time = None;
            }
            _ => {}
        }
    }
}

/// Format version of [`PersistedPidState`].
pub const PERSISTED_STATE_VERSION: u32 = 1;

/// One persisted on-interval of a windowed `TOT`, stored as relative ages
/// (seconds before the snapshot time).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedTotSegment {
    pub start_age: f64,
    pub end_age: f64,
    pub on: f64,
}

/// Serialized payload for a single stateful AST slot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PersistedSlotData {
    Avg {
        samples: Vec<f64>,
    },
    Ravg {
        mean: f64,
        count: u64,
    },
    Tavg {
        value: f64,
    },
    Tmed {
        /// `(age_secs_at_save, value)`, oldest first.
        samples: Vec<(f64, f64)>,
    },
    Ewmaf {
        value: f64,
    },
    Rdly {
        samples: Vec<f64>,
    },
    Tdly {
        first_age: f64,
        /// `(age_secs_at_save, value)`, oldest first.
        samples: Vec<(f64, f64)>,
    },
    Tot {
        total: f64,
        segments: Vec<PersistedTotSegment>,
    },
    Integral {
        acc: f64,
        prev: f64,
    },
    Rate {
        prev: f64,
    },
    Rmin {
        best: f64,
        samples: Vec<(f64, f64)>,
    },
    Rmax {
        best: f64,
        samples: Vec<(f64, f64)>,
    },
    Slew {
        value: f64,
    },
    Hold {
        value: EquationValue,
    },
    Latch {
        value: EquationValue,
    },
}

/// One persisted stateful slot paired with its AST node index.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedSlot {
    pub node: usize,
    pub data: PersistedSlotData,
}

/// Serialized cross-session state for one custom PID.
///
/// Keyed by the exact `equation` text so editing a formula cleanly invalidates
/// any stale slot layout instead of restoring values into the wrong AST nodes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedPidState {
    pub version: u32,
    pub equation: String,
    /// Unix epoch seconds when this snapshot was captured. Used only to age
    /// time-windowed sample buffers across disconnects; scalar state has no
    /// age expiry.
    pub saved_at_secs: f64,
    pub slots: Vec<PersistedSlot>,
}

/// Cross-round state for stateful equation functions (`AVG`, `RAVG`, `TAVG`,
/// `TMED`, `EWMAF`, `RDLY`, `TDLY`, `TOT`, `INTEGRAL`, `RATE`, `RMIN`,
/// `RMAX`, `SLEW`, `HOLD`, `LATCH`, `RESET`), keyed by `(pid_key, node_index)`.
#[derive(Debug)]
pub struct EquationState {
    origin: Instant,
    slots: HashMap<(i32, usize), SlotState>,
}

impl Default for EquationState {
    fn default() -> Self {
        Self::new()
    }
}

impl EquationState {
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
            slots: HashMap::new(),
        }
    }

    /// Monotonic elapsed seconds since this state was created.
    pub fn elapsed_secs(&self) -> f64 {
        self.origin.elapsed().as_secs_f64()
    }

    /// Clears all history across every PID (disconnect, vehicle switch, or
    /// custom PID list reload).
    pub fn reset_all(&mut self) {
        self.slots.clear();
    }

    /// Clears all stateful slots except for PIDs in `keep_keys`.
    pub fn reset_untagged(&mut self, keep_keys: &HashSet<i32>) {
        self.slots.retain(|&(key, _), _| keep_keys.contains(&key));
    }

    /// Clears all stateful slots for one PID so its next evaluation starts
    /// from scratch, ignoring older history.
    pub fn reset_pid(&mut self, pid_key: i32) {
        self.slots.retain(|&(key, _), _| key != pid_key);
    }

    /// Clears timestamp anchors on all slots for one PID so the next sample
    /// does not integrate an idle gap as elapsed `dt`.
    pub fn reanchor_pid(&mut self, pid_key: i32) {
        for (&(key, _), slot) in &mut self.slots {
            if key == pid_key {
                slot.reanchor();
            }
        }
    }

    /// Clears timestamp anchors on every stored slot (for example when live
    /// polling stops while persisted PIDs stay loaded).
    pub fn reanchor_all(&mut self) {
        for slot in self.slots.values_mut() {
            slot.reanchor();
        }
    }

    /// Whether any stateful slots are currently stored for `pid_key`.
    pub fn has_pid_state(&self, pid_key: i32) -> bool {
        self.slots.keys().any(|&(key, _)| key == pid_key)
    }

    /// Whether no stateful slots are currently stored.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Exports all stateful slots for `pid_key` into a serializable snapshot.
    /// Returns `None` when `pid_key` currently has no stored slots.
    pub fn export_pid_state(
        &self,
        pid_key: i32,
        equation: &str,
        now_secs: f64,
        wall_unix_secs: f64,
    ) -> Option<PersistedPidState> {
        let mut entries: Vec<(usize, &SlotState)> = self
            .slots
            .iter()
            .filter_map(|(&(key, node), slot)| (key == pid_key).then_some((node, slot)))
            .collect();
        if entries.is_empty() {
            return None;
        }
        entries.sort_by_key(|&(node, _)| node);
        let age = |t: f64| (now_secs - t).max(0.0);
        let slots = entries
            .into_iter()
            .map(|(node, slot)| {
                let data = match slot {
                    SlotState::Avg(buf) => PersistedSlotData::Avg {
                        samples: buf.iter().copied().collect(),
                    },
                    SlotState::Ravg { mean, count } => PersistedSlotData::Ravg {
                        mean: *mean,
                        count: *count,
                    },
                    SlotState::Tavg { value, .. } => PersistedSlotData::Tavg { value: *value },
                    SlotState::Tmed { samples } => PersistedSlotData::Tmed {
                        samples: samples.iter().map(|&(t, v)| (age(t), v)).collect(),
                    },
                    SlotState::Ewmaf { value } => PersistedSlotData::Ewmaf { value: *value },
                    SlotState::Rdly(buf) => PersistedSlotData::Rdly {
                        samples: buf.iter().copied().collect(),
                    },
                    SlotState::Tdly {
                        first_time,
                        samples,
                    } => PersistedSlotData::Tdly {
                        first_age: age(*first_time),
                        samples: samples.iter().map(|&(t, v)| (age(t), v)).collect(),
                    },
                    SlotState::Tot {
                        total, segments, ..
                    } => PersistedSlotData::Tot {
                        total: *total,
                        segments: segments
                            .iter()
                            .map(|s| PersistedTotSegment {
                                start_age: age(s.start),
                                end_age: age(s.end),
                                on: s.on,
                            })
                            .collect(),
                    },
                    SlotState::Integral { acc, prev, .. } => PersistedSlotData::Integral {
                        acc: *acc,
                        prev: *prev,
                    },
                    SlotState::Rate { prev, .. } => PersistedSlotData::Rate { prev: *prev },
                    SlotState::Rmin { best, samples } => PersistedSlotData::Rmin {
                        best: *best,
                        samples: samples.iter().map(|&(t, v)| (age(t), v)).collect(),
                    },
                    SlotState::Rmax { best, samples } => PersistedSlotData::Rmax {
                        best: *best,
                        samples: samples.iter().map(|&(t, v)| (age(t), v)).collect(),
                    },
                    SlotState::Slew { value, .. } => PersistedSlotData::Slew { value: *value },
                    SlotState::Hold { value } => PersistedSlotData::Hold {
                        value: value.clone(),
                    },
                    SlotState::Latch { value } => PersistedSlotData::Latch {
                        value: value.clone(),
                    },
                };
                PersistedSlot { node, data }
            })
            .collect();
        Some(PersistedPidState {
            version: PERSISTED_STATE_VERSION,
            equation: equation.to_string(),
            saved_at_secs: if wall_unix_secs.is_finite() {
                wall_unix_secs
            } else {
                0.0
            },
            slots,
        })
    }

    /// Restores a previously exported snapshot for `pid_key`.
    ///
    /// Returns `false` (leaving existing state untouched) if the snapshot
    /// version is unsupported or its `equation` text does not match
    /// `expected_equation`. Time-delta slots (`TAVG`, `TOT`, `INTEGRAL`,
    /// `RATE`, `SLEW`) are restored with `last_time: None` so the offline gap
    /// is never integrated as driving `dt`.
    pub fn import_pid_state(
        &mut self,
        pid_key: i32,
        expected_equation: &str,
        snapshot: &PersistedPidState,
        now_secs: f64,
        wall_unix_secs: f64,
    ) -> bool {
        if snapshot.version != PERSISTED_STATE_VERSION || snapshot.equation != expected_equation {
            return false;
        }
        let offline = if wall_unix_secs.is_finite() && snapshot.saved_at_secs.is_finite() {
            (wall_unix_secs - snapshot.saved_at_secs).max(0.0)
        } else {
            0.0
        };
        let restore_timed = |raw: &[(f64, f64)], cap: usize| -> VecDeque<(f64, f64)> {
            let mut out = VecDeque::with_capacity(raw.len().min(cap));
            let skip = raw.len().saturating_sub(cap);
            for &(age, v) in raw.iter().skip(skip) {
                if age.is_finite() && age >= 0.0 && v.is_finite() {
                    out.push_back((now_secs - (age + offline), v));
                }
            }
            out
        };
        let restore_vals = |raw: &[f64], cap: usize| -> VecDeque<f64> {
            let mut out = VecDeque::with_capacity(raw.len().min(cap));
            let skip = raw.len().saturating_sub(cap);
            for &v in raw.iter().skip(skip) {
                if v.is_finite() {
                    out.push_back(v);
                }
            }
            out
        };
        let valid_eq_val = |v: &EquationValue| match v {
            EquationValue::Number(n) => n.is_finite(),
            EquationValue::Text(_) => true,
        };

        self.reset_pid(pid_key);
        for slot in &snapshot.slots {
            let restored = match &slot.data {
                PersistedSlotData::Avg { samples } => {
                    let buf = restore_vals(samples, MAX_WINDOW_SAMPLES);
                    (!buf.is_empty()).then_some(SlotState::Avg(buf))
                }
                PersistedSlotData::Ravg { mean, count } => (mean.is_finite() && *count > 0)
                    .then_some(SlotState::Ravg {
                        mean: *mean,
                        count: *count,
                    }),
                PersistedSlotData::Tavg { value } => value.is_finite().then_some(SlotState::Tavg {
                    value: *value,
                    last_time: None,
                }),
                PersistedSlotData::Tmed { samples } => {
                    let buf = restore_timed(samples, MAX_TMED_SAMPLES);
                    (!buf.is_empty()).then_some(SlotState::Tmed { samples: buf })
                }
                PersistedSlotData::Ewmaf { value } => value
                    .is_finite()
                    .then_some(SlotState::Ewmaf { value: *value }),
                PersistedSlotData::Rdly { samples } => {
                    let buf = restore_vals(samples, MAX_WINDOW_SAMPLES + 1);
                    (!buf.is_empty()).then_some(SlotState::Rdly(buf))
                }
                PersistedSlotData::Tdly { first_age, samples } => {
                    if first_age.is_finite() && *first_age >= 0.0 {
                        let buf = restore_timed(samples, MAX_TIMED_SAMPLES);
                        Some(SlotState::Tdly {
                            first_time: now_secs - (*first_age + offline),
                            samples: buf,
                        })
                    } else {
                        None
                    }
                }
                PersistedSlotData::Tot { total, segments } => {
                    if total.is_finite() && *total >= 0.0 {
                        let mut segs = VecDeque::with_capacity(segments.len().min(MAX_TIME_QUEUE));
                        let skip = segments.len().saturating_sub(MAX_TIME_QUEUE);
                        for s in segments.iter().skip(skip) {
                            if s.start_age.is_finite()
                                && s.end_age.is_finite()
                                && s.on.is_finite()
                                && s.start_age >= 0.0
                                && s.end_age >= 0.0
                                && s.on >= 0.0
                            {
                                segs.push_back(TotSegment {
                                    start: now_secs - (s.start_age + offline),
                                    end: now_secs - (s.end_age + offline),
                                    on: s.on,
                                });
                            }
                        }
                        Some(SlotState::Tot {
                            total: *total,
                            last_time: None,
                            segments: segs,
                        })
                    } else {
                        None
                    }
                }
                PersistedSlotData::Integral { acc, prev } => (acc.is_finite() && prev.is_finite())
                    .then_some(SlotState::Integral {
                        acc: *acc,
                        prev: *prev,
                        last_time: None,
                    }),
                PersistedSlotData::Rate { prev } => prev.is_finite().then_some(SlotState::Rate {
                    prev: *prev,
                    last_time: None,
                }),
                PersistedSlotData::Rmin { best, samples } => {
                    best.is_finite().then_some(SlotState::Rmin {
                        best: *best,
                        samples: restore_timed(samples, MAX_TIMED_SAMPLES),
                    })
                }
                PersistedSlotData::Rmax { best, samples } => {
                    best.is_finite().then_some(SlotState::Rmax {
                        best: *best,
                        samples: restore_timed(samples, MAX_TIMED_SAMPLES),
                    })
                }
                PersistedSlotData::Slew { value } => value.is_finite().then_some(SlotState::Slew {
                    value: *value,
                    last_time: None,
                }),
                PersistedSlotData::Hold { value } => {
                    valid_eq_val(value).then_some(SlotState::Hold {
                        value: value.clone(),
                    })
                }
                PersistedSlotData::Latch { value } => {
                    valid_eq_val(value).then_some(SlotState::Latch {
                        value: value.clone(),
                    })
                }
            };
            if let Some(state_slot) = restored {
                self.slots.insert((pid_key, slot.node), state_slot);
            }
        }
        true
    }
}

/// Deeper than any sensible equation, shallow enough for the stack.
const MAX_DEPTH: i32 = 64;
/// The most levels of the parsed tree. Evaluation walks it recursively,
/// and a chain like A+A+...+A adds a level per operator without any
/// parenthesis, so `MAX_DEPTH` alone does not bound it.
const MAX_HEIGHT: usize = 128;

fn byte_name(index: usize) -> String {
    if index < 26 {
        return ((b'A' + index as u8) as char).to_string();
    }
    let index = index - 26;
    format!(
        "{}{}",
        (b'A' + (index / 26) as u8) as char,
        (b'A' + (index % 26) as u8) as char
    )
}

/// One `key=value` or `low~high=value` entry of LOOKUP.
#[derive(Clone, Copy, Debug)]
struct LookupEntry {
    low: usize,
    /// `Some(node)` for a `low~high` range, `None` for an exact `key` match.
    high: Option<usize>,
    /// The result expression node (number or text).
    value: usize,
}

/// The table of a LOOKUP call.
#[derive(Debug)]
struct LookupTable {
    /// The default after the first colon; `None` when it is empty, and then
    /// the input itself is the default, as in Torque.
    default: Option<usize>,
    entries: Vec<LookupEntry>,
}

#[derive(Debug)]
struct Node {
    op: Op,
    /// Number
    number: f64,
    /// Byte
    index: usize,
    /// Children, by position in the node list.
    args: Vec<usize>,
    /// Levels of the tree below and including this node.
    height: usize,
    /// Lookup
    lookup: Option<Box<LookupTable>>,
    /// Named, PidRef: the name or the ModeAndPID, as written.
    text: String,
}

impl Node {
    fn new(op: Op) -> Self {
        Self {
            op,
            number: 0.0,
            index: 0,
            args: Vec::new(),
            height: 1,
            lookup: None,
            text: String::new(),
        }
    }
}

/// The parsed form of an equation.
#[derive(Debug)]
struct Program {
    nodes: Vec<Node>,
    root: usize,
}

/// Recursive descent over the grammar
///
/// Operator precedence as Torque reads equations. The operators themselves
/// are listed publicly: the Torque wiki page "Equations"
/// (https://wiki.torque-bhp.com/view/Equations) and the Torque forum thread
/// "Comprehensive list of PID operators and functions". The precedence is
/// the one observed by trying equations in Torque: '^' binds loosest of
/// all, so `2*3^2` is `(2*3)^2`, and a leading minus belongs to the left
/// operand, so `-2^2` is `(-2)^2`. '^' is right-associative (`2^3^2` is
/// 512), and '&' binds looser than the shifts and than '+' and '*'. The
/// public lists name no '|'; it is taken as bitwise OR, binding as tightly
/// as '&'.
///
/// ```text
///   expr    := power
///   power   := bitwise ('^' power)?
///   bitwise := shift (('&' | '|') shift)*
///   shift   := sum (('<' | '>') sum)*
///   sum     := product (('+' | '-') product)*
///   product := unary (('*' | '/') unary)*
///   unary   := ('-' | '+') unary | primary
///   primary := number | byte | '(' expr ')' | '{' expr ':' expr '}'
///            | function '(' expr (':' expr)* ')' | lookup
///   lookup  := 'LOOKUP' '(' expr ':' default (':' entry)* ')'
///   default := empty | expr | quoted
///   entry   := expr '=' value | expr '~' expr '=' value
///   value   := expr | quoted
///   quoted  := "'" text "'"
/// ```
struct Parser<'a> {
    s: &'a [u8],
    nodes: Vec<Node>,
    pos: usize,
    bytes_needed: usize,
    error: String,
}

type Parsed = Option<usize>;

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            s: text.as_bytes(),
            nodes: Vec::new(),
            pos: 0,
            bytes_needed: 0,
            error: String::new(),
        }
    }

    fn parse(mut self) -> Result<(Program, usize), String> {
        let root = self.expression(0);
        if root.is_some() {
            self.skip_space();
            if self.pos < self.s.len() {
                self.fail(l("Unerwartetes Zeichen", "Unexpected character"));
            }
        }
        match root {
            Some(root) if self.error.is_empty() => Ok((
                Program {
                    nodes: self.nodes,
                    root,
                },
                self.bytes_needed,
            )),
            _ => Err(self.error),
        }
    }

    fn skip_space(&mut self) {
        while self.pos < self.s.len() && is_space(self.s[self.pos]) {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> u8 {
        self.skip_space();
        self.s.get(self.pos).copied().unwrap_or(0)
    }

    fn fail(&mut self, what: &str) -> Parsed {
        if self.error.is_empty() {
            self.error = format!(
                "{what}{}{}",
                l(" an Stelle ", " at position "),
                self.pos + 1
            );
        }
        None
    }

    fn add(&mut self, mut node: Node) -> Parsed {
        node.height = 1 + node
            .args
            .iter()
            .map(|&a| self.nodes[a].height)
            .max()
            .unwrap_or(0);
        if node.height > MAX_HEIGHT {
            return self.fail(l(
                "Gleichung zu tief verschachtelt",
                "Equation nested too deeply",
            ));
        }
        self.nodes.push(node);
        Some(self.nodes.len() - 1)
    }

    fn binary(&mut self, op: Op, a: usize, b: usize) -> Parsed {
        let mut n = Node::new(op);
        n.args = vec![a, b];
        self.add(n)
    }

    /// Consumes ASCII keyword `kw` (case-insensitive) at a word boundary.
    fn eat_keyword(&mut self, kw: &str) -> bool {
        self.skip_space();
        let rest = &self.s[self.pos..];
        if rest.len() < kw.len() {
            return false;
        }
        if !rest[..kw.len()].eq_ignore_ascii_case(kw.as_bytes()) {
            return false;
        }
        if rest
            .get(kw.len())
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'{')
        {
            return false;
        }
        self.pos += kw.len();
        true
    }

    fn peek_comparison(&mut self) -> Option<(Op, usize)> {
        self.skip_space();
        let rest = &self.s[self.pos..];
        if rest.len() < 2 {
            return None;
        }
        if rest
            .get(2)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'{')
        {
            return None;
        }
        let op = match [rest[0].to_ascii_uppercase(), rest[1].to_ascii_uppercase()] {
            [b'L', b'T'] => Op::Lt,
            [b'L', b'E'] => Op::Le,
            [b'G', b'T'] => Op::Gt,
            [b'G', b'E'] => Op::Ge,
            [b'E', b'Q'] => Op::Eq,
            [b'N', b'E'] => Op::Ne,
            _ => return None,
        };
        Some((op, 2))
    }

    fn expression(&mut self, depth: i32) -> Parsed {
        self.if_expr(depth)
    }

    /// Whether a `THEN` keyword appears ahead at the current parenthesis depth
    /// (outside single-quoted strings). Used only to disambiguate `IF + ...`
    /// or `IF - ...` between byte variable `IF` (index 239) and `if -A ... then`.
    fn has_then_ahead(&self, from: usize) -> bool {
        let mut i = from;
        let mut paren = 0usize;
        while i < self.s.len() {
            let b = self.s[i];
            if b == b'\'' {
                i += 1;
                while i < self.s.len() && self.s[i] != b'\'' {
                    i += 1;
                }
                i = (i + 1).min(self.s.len());
                continue;
            }
            match b {
                b'(' | b'{' | b'[' => paren += 1,
                b')' | b'}' | b']' => {
                    if paren == 0 {
                        return false;
                    }
                    paren -= 1;
                }
                _ if paren == 0 && b.is_ascii_alphabetic() => {
                    let start = i;
                    while i < self.s.len() && self.s[i].is_ascii_alphanumeric() {
                        i += 1;
                    }
                    if self.s[start..i].eq_ignore_ascii_case(b"THEN") {
                        return true;
                    }
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
        false
    }

    /// Consumes the `if` keyword only when it starts a conditional expression,
    /// leaving byte variable `IF` (index 239, used in long EV BMS answers such
    /// as `INT16(IE:IF)`) untouched.
    fn eat_if_keyword(&mut self) -> bool {
        let saved = self.pos;
        if !self.eat_keyword("IF") {
            return false;
        }
        let after = self.pos;
        self.skip_space();
        let next = self.s.get(self.pos).copied().unwrap_or(0);
        // Delimiters and binary-only operators mean `IF` is a byte variable.
        if matches!(
            next,
            0 | b')'
                | b':'
                | b','
                | b'}'
                | b']'
                | b'='
                | b'~'
                | b'*'
                | b'/'
                | b'<'
                | b'>'
                | b'&'
                | b'|'
                | b'^'
        ) {
            self.pos = saved;
            return false;
        }
        // `+` / `-` can be binary (`IF - 40`) or unary (`if -A lt 0 then ...`).
        if (next == b'+' || next == b'-') && !self.has_then_ahead(self.pos + 1) {
            self.pos = saved;
            return false;
        }
        // An infix keyword right after `IF` (`IF lt 5`, `IF else 0`) means
        // `IF` is the byte variable, not a nested `if`.
        if next.is_ascii_alphabetic() {
            let start = self.pos;
            let mut end = start;
            while end < self.s.len() && self.s[end].is_ascii_alphanumeric() {
                end += 1;
            }
            let word = &self.s[start..end];
            if [
                &b"LT"[..],
                b"LE",
                b"GT",
                b"GE",
                b"EQ",
                b"NE",
                b"AND",
                b"OR",
                b"THEN",
                b"ELSE",
            ]
            .iter()
            .any(|kw| word.eq_ignore_ascii_case(kw))
            {
                self.pos = saved;
                return false;
            }
        }
        self.pos = after;
        true
    }

    fn if_expr(&mut self, depth: i32) -> Parsed {
        if self.eat_if_keyword() {
            if depth > MAX_DEPTH {
                return self.fail(l(
                    "Gleichung zu tief verschachtelt",
                    "Equation nested too deeply",
                ));
            }
            let cond = self.expression(depth + 1)?;
            if !self.eat_keyword("THEN") {
                return self.fail(l("THEN erwartet", "THEN expected"));
            }
            let then_branch = self.expression(depth + 1)?;
            let mut n = Node::new(Op::If);
            if self.eat_keyword("ELSE") {
                let else_branch = self.expression(depth + 1)?;
                n.args = vec![cond, then_branch, else_branch];
            } else {
                n.args = vec![cond, then_branch];
            }
            return self.add(n);
        }
        self.logical_or(depth)
    }

    fn logical_or(&mut self, depth: i32) -> Parsed {
        let mut left = self.logical_and(depth)?;
        while self.eat_keyword("OR") {
            let right = self.logical_and(depth)?;
            left = self.binary(Op::Or, left, right)?;
        }
        Some(left)
    }

    fn logical_and(&mut self, depth: i32) -> Parsed {
        let mut left = self.logical_not(depth)?;
        while self.eat_keyword("AND") {
            let right = self.logical_not(depth)?;
            left = self.binary(Op::And, left, right)?;
        }
        Some(left)
    }

    fn logical_not(&mut self, depth: i32) -> Parsed {
        if self.eat_keyword("NOT") {
            if depth > MAX_DEPTH {
                return self.fail(l(
                    "Gleichung zu tief verschachtelt",
                    "Equation nested too deeply",
                ));
            }
            let inner = self.logical_not(depth + 1)?;
            let mut n = Node::new(Op::Not);
            n.args = vec![inner];
            return self.add(n);
        }
        self.comparison(depth)
    }

    fn comparison(&mut self, depth: i32) -> Parsed {
        let left = self.power(depth)?;
        let Some((op, len)) = self.peek_comparison() else {
            return Some(left);
        };
        self.pos += len;
        let right = self.power(depth)?;
        if self.peek_comparison().is_some() {
            return self.fail(l(
                "Verkettete Vergleiche sind nicht erlaubt (nutze 'and')",
                "Chained comparisons are not allowed (use 'and')",
            ));
        }
        self.binary(op, left, right)
    }

    fn power(&mut self, depth: i32) -> Parsed {
        if depth > MAX_DEPTH {
            return self.fail(l(
                "Gleichung zu tief verschachtelt",
                "Equation nested too deeply",
            ));
        }
        let left = self.bitwise(depth)?;
        if self.peek() != b'^' {
            return Some(left);
        }
        self.pos += 1;
        let right = self.power(depth + 1)?;
        self.binary(Op::Power, left, right)
    }

    fn bitwise(&mut self, depth: i32) -> Parsed {
        let mut left = self.shift(depth)?;
        loop {
            let c = self.peek();
            if c != b'&' && c != b'|' {
                return Some(left);
            }
            self.pos += 1;
            let right = self.shift(depth)?;
            left = self.binary(if c == b'&' { Op::BitAnd } else { Op::BitOr }, left, right)?;
        }
    }

    fn shift(&mut self, depth: i32) -> Parsed {
        if depth > MAX_DEPTH {
            return self.fail(l(
                "Gleichung zu tief verschachtelt",
                "Equation nested too deeply",
            ));
        }
        let mut left = self.sum(depth)?;
        loop {
            let c = self.peek();
            if c != b'<' && c != b'>' {
                return Some(left);
            }
            self.pos += 1;
            let right = self.sum(depth)?;
            left = self.binary(
                if c == b'<' {
                    Op::ShiftLeft
                } else {
                    Op::ShiftRight
                },
                left,
                right,
            )?;
        }
    }

    fn sum(&mut self, depth: i32) -> Parsed {
        let mut left = self.product(depth)?;
        loop {
            let c = self.peek();
            if c != b'+' && c != b'-' {
                return Some(left);
            }
            self.pos += 1;
            let right = self.product(depth)?;
            left = self.binary(if c == b'+' { Op::Add } else { Op::Subtract }, left, right)?;
        }
    }

    fn product(&mut self, depth: i32) -> Parsed {
        let mut left = self.unary(depth)?;
        loop {
            let c = self.peek();
            if c != b'*' && c != b'/' {
                return Some(left);
            }
            self.pos += 1;
            let right = self.unary(depth)?;
            left = self.binary(
                if c == b'*' { Op::Multiply } else { Op::Divide },
                left,
                right,
            )?;
        }
    }

    fn unary(&mut self, depth: i32) -> Parsed {
        if depth > MAX_DEPTH {
            return self.fail(l(
                "Gleichung zu tief verschachtelt",
                "Equation nested too deeply",
            ));
        }
        let c = self.peek();
        if c == b'+' {
            self.pos += 1;
            return self.unary(depth + 1);
        }
        if c == b'-' {
            self.pos += 1;
            let inner = self.unary(depth + 1)?;
            let mut n = Node::new(Op::Negate);
            n.args = vec![inner];
            return self.add(n);
        }
        self.primary(depth)
    }

    fn byte_node(&mut self, index: usize) -> Parsed {
        self.bytes_needed = self.bytes_needed.max(index + 1);
        let mut n = Node::new(Op::Byte);
        n.index = index;
        self.add(n)
    }

    /// A single-quoted text literal `'...'`, without the quotes.
    fn quoted(&mut self) -> Option<String> {
        self.pos += 1; // opening quote
        let start = self.pos;
        while self.pos < self.s.len() && self.s[self.pos] != b'\'' {
            self.pos += 1;
        }
        if self.pos >= self.s.len() {
            self.fail(l(
                "Schließendes Anführungszeichen fehlt",
                "Missing closing quote",
            ));
            return None;
        }
        let text = String::from_utf8_lossy(&self.s[start..self.pos]).into_owned();
        self.pos += 1;
        Some(text)
    }

    /// A LOOKUP result: any expression (including a single-quoted text literal).
    fn lookup_value(&mut self, depth: i32) -> Parsed {
        self.expression(depth + 1)
    }

    /// A LOOKUP key: an expression, or a range `low~high` of expressions.
    fn lookup_key(&mut self, depth: i32) -> Option<(usize, Option<usize>)> {
        let low = self.expression(depth + 1)?;
        if self.peek() == b'~' {
            self.pos += 1;
            let high = self.expression(depth + 1)?;
            Some((low, Some(high)))
        } else {
            Some((low, None))
        }
    }

    /// `LOOKUP(expr:default:key=value:...)`, `start` at the name.
    fn lookup(&mut self, start: usize, depth: i32) -> Parsed {
        if depth > MAX_DEPTH {
            return self.fail(l(
                "Gleichung zu tief verschachtelt",
                "Equation nested too deeply",
            ));
        }
        self.pos += 1; // '('
        let input = self.expression(depth + 1)?;
        if self.peek() != b':' {
            self.pos = start;
            return self.fail(l("Doppelpunkt erwartet", "Colon expected"));
        }
        self.pos += 1;
        let mut table = LookupTable {
            default: None,
            entries: Vec::new(),
        };
        // The default: empty, a quoted text or an expression.
        let c = self.peek();
        if c != b':' && c != b')' {
            table.default = Some(self.lookup_value(depth)?);
        }
        loop {
            let sep = self.peek();
            if sep == b')' {
                self.pos += 1;
                break;
            }
            if sep != b':' {
                return self.fail(l(
                    "Schliessende Klammer fehlt",
                    "Missing closing parenthesis",
                ));
            }
            self.pos += 1;
            if self.peek() == b')' {
                // A trailing colon before ')' adds no entry and is ignored.
                self.pos += 1;
                break;
            }
            let (low, high) = self.lookup_key(depth)?;
            if self.peek() != b'=' {
                return self.fail(l("Unerwartetes Zeichen", "Unexpected character"));
            }
            self.pos += 1;
            let value = self.lookup_value(depth)?;
            table.entries.push(LookupEntry { low, high, value });
        }
        let mut call = Node::new(Op::Lookup);
        call.args = vec![input];
        if let Some(node) = table.default {
            call.args.push(node);
        }
        for entry in &table.entries {
            call.args.push(entry.low);
            if let Some(high) = entry.high {
                call.args.push(high);
            }
            call.args.push(entry.value);
        }
        call.lookup = Some(Box::new(table));
        self.add(call)
    }

    fn identifier(&mut self) -> String {
        let start = self.pos;
        while self.pos < self.s.len() && self.s[self.pos].is_ascii_alphanumeric() {
            self.pos += 1;
        }
        String::from_utf8_lossy(&self.s[start..self.pos]).into_owned()
    }

    fn primary(&mut self, depth: i32) -> Parsed {
        let c = self.peek();
        if c == 0 {
            return self.fail(l("Gleichung endet zu früh", "Equation ends too early"));
        }
        if c == b'\'' {
            let text = self.quoted()?;
            let mut n = Node::new(Op::Text);
            n.text = text;
            return self.add(n);
        }
        if c == b'[' {
            // [22C218]: the value of the PID with this ModeAndPID.
            self.pos += 1;
            self.skip_space();
            let start = self.pos;
            while self.pos < self.s.len() && self.s[self.pos].is_ascii_hexdigit() {
                self.pos += 1;
            }
            let text = String::from_utf8_lossy(&self.s[start..self.pos]).into_owned();
            self.skip_space();
            if text.is_empty() || self.s.get(self.pos) != Some(&b']') {
                return self.fail(l("Unbekannter Name", "Unknown name"));
            }
            self.pos += 1;
            let mut n = Node::new(Op::PidRef);
            n.text = text.to_ascii_uppercase();
            return self.add(n);
        }
        if c == b'(' {
            self.pos += 1;
            let inner = self.expression(depth + 1)?;
            if self.peek() != b')' {
                return self.fail(l(
                    "Schließende Klammer fehlt",
                    "Missing closing parenthesis",
                ));
            }
            self.pos += 1;
            return Some(inner);
        }
        if c.is_ascii_digit() || c == b'.' {
            let start = self.pos;
            while self.pos < self.s.len()
                && (self.s[self.pos].is_ascii_digit() || self.s[self.pos] == b'.')
            {
                self.pos += 1;
            }
            let text = String::from_utf8_lossy(&self.s[start..self.pos]).into_owned();
            let Some(value) = parse_number(&text) else {
                self.pos = start;
                return self.fail(l("Ungültige Zahl", "Invalid number"));
            };
            let mut n = Node::new(Op::Number);
            n.number = value;
            return self.add(n);
        }
        if c == b'{' {
            // {expr:bit}: bit `bit` of `expr`, equivalent to BIT(expr:bit).
            self.pos += 1;
            let value = self.expression(depth + 1)?;
            if self.peek() != b':' {
                return self.fail(l("Doppelpunkt erwartet", "Colon expected"));
            }
            self.pos += 1;
            let bit = self.expression(depth + 1)?;
            if self.peek() != b'}' {
                return self.fail(l("Schließende Klammer fehlt", "Missing closing brace"));
            }
            self.pos += 1;
            return self.binary(Op::Bit, value, bit);
        }
        if c.is_ascii_alphabetic() {
            let start = self.pos;
            let name = self.identifier().to_ascii_uppercase();
            let next = self.peek();
            if next == b'{' {
                if name != "VAL" {
                    self.pos = start;
                    return self.fail(l("Unbekannter Name", "Unknown name"));
                }
                // val{Name}: the value of the PID with this full or short name.
                self.pos += 1;
                let name_start = self.pos;
                while self.pos < self.s.len() && self.s[self.pos] != b'}' {
                    self.pos += 1;
                }
                if self.pos >= self.s.len() {
                    return self.fail(l("Schließende Klammer fehlt", "Missing closing brace"));
                }
                let text = String::from_utf8_lossy(&self.s[name_start..self.pos])
                    .trim()
                    .to_string();
                self.pos += 1;
                if text.is_empty() {
                    self.pos = start;
                    return self.fail(l("Unbekannter Name", "Unknown name"));
                }
                let mut n = Node::new(Op::Named);
                n.text = text;
                return self.add(n);
            }
            if next != b'(' {
                let Some(index) = TorqueEquation::byte_index(&name) else {
                    self.pos = start;
                    return self.fail(l("Unbekannter Name", "Unknown name"));
                };
                return self.byte_node(index);
            }
            if name == "LOOKUP" {
                return self.lookup(start, depth);
            }
            if name == "BARO" {
                self.pos += 1; // '('
                if self.peek() != b')' {
                    self.pos = start;
                    return self.fail(l(
                        "Falsche Anzahl von Argumenten",
                        "Wrong number of arguments",
                    ));
                }
                self.pos += 1;
                return self.add(Node::new(Op::Baro));
            }
            let Some(spec) = FUNCTIONS.iter().rev().find(|f| f.name == name) else {
                self.pos = start;
                return self.fail(l("Unbekannte Funktion", "Unknown function"));
            };
            self.pos += 1; // '('
            let mut call = Node::new(spec.op);
            loop {
                let arg = self.expression(depth + 1)?;
                call.args.push(arg);
                let sep = self.peek();
                // Torque separates arguments with ':'; a comma is taken too.
                if sep == b':' || sep == b',' {
                    self.pos += 1;
                    continue;
                }
                if sep == b')' {
                    self.pos += 1;
                    break;
                }
                return self.fail(l(
                    "Schließende Klammer fehlt",
                    "Missing closing parenthesis",
                ));
            }
            if call.args.len() < spec.min_args || call.args.len() > spec.max_args {
                self.pos = start;
                return self.fail(l(
                    "Falsche Anzahl von Argumenten",
                    "Wrong number of arguments",
                ));
            }
            return self.add(call);
        }
        self.fail(l("Unerwartetes Zeichen", "Unexpected character"))
    }
}

/// Whole number part as a 64-bit integer, if it fits comfortably.
fn to_integer(v: f64) -> Option<i64> {
    if !v.is_finite() || v.abs() >= 9.0e18 {
        return None;
    }
    Some(v.trunc() as i64)
}

struct Evaluator<'a> {
    program: &'a Program,
    data: &'a [u8],
    values: &'a dyn EquationValues,
    state: Option<&'a mut EquationState>,
    pid_key: i32,
    now_secs: f64,
}

type Evaluated = Result<EvalOutcome, String>;

fn fail(de: &'static str, en: &'static str) -> String {
    l(de, en).to_string()
}

fn format_number(v: f64) -> String {
    if v == 0.0 {
        "0".to_string()
    } else {
        v.to_string()
    }
}

fn parse_text_number(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    let v = trimmed.parse::<f64>().ok()?;
    v.is_finite().then_some(v)
}

fn integer(v: f64) -> Result<i64, String> {
    to_integer(v).ok_or_else(|| {
        fail(
            "Zahl zu groß für eine Bitoperation.",
            "Number too large for a bit operation.",
        )
    })
}

fn signed_bits(v: f64, bits: u32) -> Result<f64, String> {
    let n = integer(v)?;
    let mask = (1u64 << bits) - 1;
    let raw = (n as u64) & mask;
    let sign = 1u64 << (bits - 1);
    Ok(if raw >= sign {
        raw as f64 - 2.0_f64.powi(bits as i32)
    } else {
        raw as f64
    })
}

fn shift_count(v: f64) -> Result<i32, String> {
    let n = integer(v)?;
    if !(0..=62).contains(&n) {
        return Err(fail(
            "Verschiebung außerhalb von 0 bis 62 Bit.",
            "Shift outside 0 to 62 bits.",
        ));
    }
    Ok(n as i32)
}

enum EvalNum {
    Value(f64),
    Missing(Option<String>),
}

enum EvalText {
    Value(String),
    Missing(Option<String>),
}

fn ok_num(v: f64) -> Evaluated {
    Ok(EvalOutcome::Value(EquationValue::Number(v)))
}

fn ok_text(s: String) -> Evaluated {
    Ok(EvalOutcome::Value(EquationValue::Text(s)))
}

impl Evaluator<'_> {
    fn eval_number(&mut self, index: usize) -> Result<EvalNum, String> {
        match self.eval(index)? {
            EvalOutcome::Missing(r) => Ok(EvalNum::Missing(r)),
            EvalOutcome::Value(EquationValue::Number(v)) => Ok(EvalNum::Value(v)),
            EvalOutcome::Value(EquationValue::Text(_)) => Err(fail(
                "Zahl erwartet, Text erhalten.",
                "Number expected, got text.",
            )),
        }
    }

    fn eval_text(&mut self, index: usize) -> Result<EvalText, String> {
        match self.eval(index)? {
            EvalOutcome::Missing(r) => Ok(EvalText::Missing(r)),
            EvalOutcome::Value(EquationValue::Text(s)) => Ok(EvalText::Value(s)),
            EvalOutcome::Value(EquationValue::Number(_)) => Err(fail(
                "Text erwartet (nutze STR(...)).",
                "Text expected (use STR(...)).",
            )),
        }
    }

    fn join_bytes(&mut self, node: &Node) -> Evaluated {
        let mut total = 0.0;
        for &arg in &node.args {
            let b = match self.eval_number(arg)? {
                EvalNum::Value(v) => v,
                EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
            };
            let n = integer(b)?;
            total = total * 256.0 + ((n as u64) & 0xFF) as f64;
        }
        ok_num(total)
    }

    fn eval(&mut self, index: usize) -> Evaluated {
        let node = &self.program.nodes[index];
        match node.op {
            Op::Number => return ok_num(node.number),
            Op::Text => return ok_text(node.text.clone()),
            Op::Baro => {
                return Ok(match self.values.baro_psi() {
                    Some(v) => EvalOutcome::Value(EquationValue::Number(v)),
                    None => EvalOutcome::Missing(None),
                });
            }
            Op::Named | Op::PidRef => {
                let found = if node.op == Op::Named {
                    self.values.named_value(&node.text)
                } else {
                    self.values.by_pid_value(&node.text)
                };
                return Ok(match found {
                    Some(v) => EvalOutcome::Value(v),
                    None => EvalOutcome::Missing(Some(node.text.clone())),
                });
            }
            Op::Byte => {
                return match self.data.get(node.index) {
                    Some(&b) => ok_num(f64::from(b)),
                    None => Err(format!(
                        "{}{}{}{}{}",
                        l("Antwort zu kurz: Byte ", "Answer too short: byte "),
                        byte_name(node.index),
                        l(" fehlt (", " is missing ("),
                        self.data.len(),
                        l(" Datenbytes erhalten).", " data bytes received).")
                    )),
                };
            }
            Op::If => {
                let cond = match self.eval_number(node.args[0])? {
                    EvalNum::Value(v) => v,
                    EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                if cond != 0.0 {
                    return self.eval(node.args[1]);
                }
                if node.args.len() >= 3 {
                    return self.eval(node.args[2]);
                }
                return Ok(EvalOutcome::Missing(None));
            }
            Op::Or => {
                let a = match self.eval_number(node.args[0])? {
                    EvalNum::Value(v) => v,
                    EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                if a != 0.0 {
                    return ok_num(1.0);
                }
                let b = match self.eval_number(node.args[1])? {
                    EvalNum::Value(v) => v,
                    EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                return ok_num(if b != 0.0 { 1.0 } else { 0.0 });
            }
            Op::And => {
                let a = match self.eval_number(node.args[0])? {
                    EvalNum::Value(v) => v,
                    EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                if a == 0.0 {
                    return ok_num(0.0);
                }
                let b = match self.eval_number(node.args[1])? {
                    EvalNum::Value(v) => v,
                    EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                return ok_num(if b != 0.0 { 1.0 } else { 0.0 });
            }
            Op::Not => {
                let a = match self.eval_number(node.args[0])? {
                    EvalNum::Value(v) => v,
                    EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                return ok_num(if a == 0.0 { 1.0 } else { 0.0 });
            }
            Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::Eq | Op::Ne => {
                let a = match self.eval(node.args[0])? {
                    EvalOutcome::Value(v) => v,
                    EvalOutcome::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                let b = match self.eval(node.args[1])? {
                    EvalOutcome::Value(v) => v,
                    EvalOutcome::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                let matched = match (a, b) {
                    (EquationValue::Number(x), EquationValue::Number(y)) => match node.op {
                        Op::Lt => x < y,
                        Op::Le => x <= y,
                        Op::Gt => x > y,
                        Op::Ge => x >= y,
                        Op::Eq => x == y,
                        Op::Ne => x != y,
                        _ => unreachable!(),
                    },
                    (EquationValue::Text(x), EquationValue::Text(y)) => match node.op {
                        Op::Lt => x < y,
                        Op::Le => x <= y,
                        Op::Gt => x > y,
                        Op::Ge => x >= y,
                        Op::Eq => x == y,
                        Op::Ne => x != y,
                        _ => unreachable!(),
                    },
                    _ => {
                        return Err(fail(
                            "Zahl und Text können nicht verglichen werden.",
                            "Cannot compare a number and text.",
                        ));
                    }
                };
                return ok_num(if matched { 1.0 } else { 0.0 });
            }
            Op::Has => {
                return match self.eval(node.args[0])? {
                    EvalOutcome::Value(_) => ok_num(1.0),
                    EvalOutcome::Missing(_) => ok_num(0.0),
                };
            }
            Op::Coalesce => {
                let mut first_missing = None;
                for &arg in &node.args {
                    match self.eval(arg)? {
                        EvalOutcome::Value(v) => return Ok(EvalOutcome::Value(v)),
                        EvalOutcome::Missing(r) => {
                            if first_missing.is_none() {
                                first_missing = r;
                            }
                        }
                    }
                }
                return Ok(EvalOutcome::Missing(first_missing));
            }
            Op::Str => {
                return match self.eval(node.args[0])? {
                    EvalOutcome::Missing(r) => Ok(EvalOutcome::Missing(r)),
                    EvalOutcome::Value(EquationValue::Text(s)) => ok_text(s),
                    EvalOutcome::Value(EquationValue::Number(n)) => {
                        if !n.is_finite() {
                            return Err(fail(
                                "Ergebnis ist keine endliche Zahl.",
                                "Result is not a finite number.",
                            ));
                        }
                        ok_text(format_number(n))
                    }
                };
            }
            Op::Num => {
                return match self.eval(node.args[0])? {
                    EvalOutcome::Missing(r) => Ok(EvalOutcome::Missing(r)),
                    EvalOutcome::Value(EquationValue::Number(n)) => ok_num(n),
                    EvalOutcome::Value(EquationValue::Text(s)) => match parse_text_number(&s) {
                        Some(n) => ok_num(n),
                        None => Err(fail(
                            "Text ist keine gültige Zahl.",
                            "Text is not a valid number.",
                        )),
                    },
                };
            }
            Op::Concat => {
                let mut joined = String::new();
                for &arg in &node.args {
                    match self.eval_text(arg)? {
                        EvalText::Value(s) => joined.push_str(&s),
                        EvalText::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                    }
                }
                return ok_text(joined);
            }
            Op::Contains => {
                let haystack = match self.eval_text(node.args[0])? {
                    EvalText::Value(s) => s,
                    EvalText::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                let needle = match self.eval_text(node.args[1])? {
                    EvalText::Value(s) => s,
                    EvalText::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                return ok_num(if haystack.contains(&needle) { 1.0 } else { 0.0 });
            }
            Op::Len => {
                let s = match self.eval_text(node.args[0])? {
                    EvalText::Value(s) => s,
                    EvalText::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                return ok_num(s.chars().count() as f64);
            }
            Op::Lower => {
                let s = match self.eval_text(node.args[0])? {
                    EvalText::Value(s) => s,
                    EvalText::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                return ok_text(s.to_lowercase());
            }
            Op::Upper => {
                let s = match self.eval_text(node.args[0])? {
                    EvalText::Value(s) => s,
                    EvalText::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                return ok_text(s.to_uppercase());
            }
            Op::Negate => {
                let a = match self.eval_number(node.args[0])? {
                    EvalNum::Value(v) => v,
                    EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                return ok_num(-a);
            }
            Op::Signed8 | Op::Signed16 | Op::Signed24 | Op::Signed32 => {
                let a = match self.eval_number(node.args[0])? {
                    EvalNum::Value(v) => v,
                    EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                let bits = match node.op {
                    Op::Signed8 => 8,
                    Op::Signed16 => 16,
                    Op::Signed24 => 24,
                    _ => 32,
                };
                return ok_num(signed_bits(a, bits)?);
            }
            Op::Int16 | Op::Int24 | Op::Int32 => return self.join_bytes(node),
            Op::Abs => {
                let a = match self.eval_number(node.args[0])? {
                    EvalNum::Value(v) => v,
                    EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                return ok_num(a.abs());
            }
            Op::Int => {
                let a = match self.eval_number(node.args[0])? {
                    EvalNum::Value(v) => v,
                    EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                return ok_num(a.trunc());
            }
            Op::Lookup => return self.lookup(node),
            Op::Reset => return self.eval_reset(node),
            Op::Hold => return self.eval_hold(index, node),
            Op::Latch => return self.eval_latch(index, node),
            op if op.is_stateful() => return self.eval_stateful(index, node),
            _ => {}
        }
        // Everything else takes two numeric arguments.
        let a = match self.eval_number(node.args[0])? {
            EvalNum::Value(v) => v,
            EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
        };
        let b = match self.eval_number(node.args[1])? {
            EvalNum::Value(v) => v,
            EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
        };
        let out = match node.op {
            Op::Add => a + b,
            Op::Subtract => a - b,
            Op::Multiply => a * b,
            Op::Divide => {
                if b == 0.0 {
                    return Err(fail("Division durch null.", "Division by zero."));
                }
                a / b
            }
            Op::ShiftLeft | Op::ShiftRight => {
                let n = integer(a)?;
                let count = shift_count(b)?;
                // Scaling by a power of two is exact for these magnitudes and
                // avoids the undefined behaviour of shifting negative numbers;
                // floor makes the right shift arithmetic, as on two's
                // complement integers.
                if node.op == Op::ShiftLeft {
                    n as f64 * 2.0_f64.powi(count)
                } else {
                    (n as f64 * 2.0_f64.powi(-count)).floor()
                }
            }
            Op::Min => a.min(b),
            Op::Max => a.max(b),
            Op::Bit => {
                let n = integer(a)?;
                let count = shift_count(b)?;
                (((n as u64) >> count) & 1) as f64
            }
            Op::BitAnd | Op::BitOr => {
                // Bitwise AND and OR work on whole numbers, so both operands are
                // truncated toward zero first.
                let x = integer(a)?;
                let y = integer(b)?;
                (if node.op == Op::BitAnd { x & y } else { x | y }) as f64
            }
            Op::Power => a.powf(b),
            _ => return Err(fail("Unbekannte Operation.", "Unknown operation.")),
        };
        ok_num(out)
    }

    /// Clears every stateful slot inside the AST subtree rooted at `root`.
    fn clear_subtree_slots(&mut self, root: usize) {
        let Some(state) = self.state.as_deref_mut() else {
            return;
        };
        let mut stack = vec![root];
        while let Some(idx) = stack.pop() {
            state.slots.remove(&(self.pid_key, idx));
            let node = &self.program.nodes[idx];
            stack.extend(node.args.iter().copied());
            if let Some(table) = &node.lookup {
                if let Some(def) = table.default {
                    stack.push(def);
                }
                for entry in &table.entries {
                    stack.push(entry.low);
                    if let Some(high) = entry.high {
                        stack.push(high);
                    }
                    stack.push(entry.value);
                }
            }
        }
    }

    /// `RESET(expr:cond)`: evaluates `cond` first; when `cond` is a non-zero
    /// number, clears every stateful slot inside `expr` before evaluating
    /// `expr`. When `cond` is missing, does NOT reset (so a transient missing
    /// reading cannot wipe long-term state).
    fn eval_reset(&mut self, node: &Node) -> Evaluated {
        match self.eval_number(node.args[1])? {
            EvalNum::Value(c) => {
                if !c.is_finite() {
                    return Err(fail(
                        "Ergebnis ist keine endliche Zahl.",
                        "Result is not a finite number.",
                    ));
                }
                if c != 0.0 {
                    self.clear_subtree_slots(node.args[0]);
                }
            }
            EvalNum::Missing(_) => {}
        }
        self.eval(node.args[0])
    }

    /// `HOLD(expr:freeze_cond)`: passes `expr` through (and remembers it) while
    /// `freeze_cond == 0`; while `freeze_cond != 0`, freezes and returns the
    /// last stored value (number or text) without evaluating `expr`. Before any
    /// valid value has been seen, returns missing.
    fn eval_hold(&mut self, index: usize, node: &Node) -> Evaluated {
        let frozen = match self.eval_number(node.args[1])? {
            EvalNum::Value(c) => {
                if !c.is_finite() {
                    return Err(fail(
                        "Ergebnis ist keine endliche Zahl.",
                        "Result is not a finite number.",
                    ));
                }
                c != 0.0
            }
            EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
        };
        let key = (self.pid_key, index);
        if frozen {
            if let Some(state) = self.state.as_deref()
                && let Some(SlotState::Hold { value }) = state.slots.get(&key)
            {
                return Ok(EvalOutcome::Value(value.clone()));
            }
            return Ok(EvalOutcome::Missing(None));
        }
        match self.eval(node.args[0])? {
            EvalOutcome::Value(v) => {
                if let EquationValue::Number(n) = v
                    && !n.is_finite()
                {
                    return Err(fail(
                        "Ergebnis ist keine endliche Zahl.",
                        "Result is not a finite number.",
                    ));
                }
                if let Some(state) = self.state.as_deref_mut() {
                    state
                        .slots
                        .insert(key, SlotState::Hold { value: v.clone() });
                }
                Ok(EvalOutcome::Value(v))
            }
            EvalOutcome::Missing(r) => Ok(EvalOutcome::Missing(r)),
        }
    }

    /// `LATCH(expr:trigger)`: captures and stores `expr` (number or text)
    /// whenever `trigger != 0`, and otherwise returns the last captured value
    /// while `expr` keeps updating freely. Missing `trigger` behaves like 0
    /// (does not overwrite or drop the captured value). Before any trigger has
    /// captured a value, returns missing.
    fn eval_latch(&mut self, index: usize, node: &Node) -> Evaluated {
        let triggered = match self.eval_number(node.args[1])? {
            EvalNum::Value(c) => {
                if !c.is_finite() {
                    return Err(fail(
                        "Ergebnis ist keine endliche Zahl.",
                        "Result is not a finite number.",
                    ));
                }
                c != 0.0
            }
            EvalNum::Missing(_) => false,
        };
        let key = (self.pid_key, index);
        if triggered {
            match self.eval(node.args[0])? {
                EvalOutcome::Value(v) => {
                    if let EquationValue::Number(n) = v
                        && !n.is_finite()
                    {
                        return Err(fail(
                            "Ergebnis ist keine endliche Zahl.",
                            "Result is not a finite number.",
                        ));
                    }
                    if let Some(state) = self.state.as_deref_mut() {
                        state
                            .slots
                            .insert(key, SlotState::Latch { value: v.clone() });
                    }
                    return Ok(EvalOutcome::Value(v));
                }
                EvalOutcome::Missing(r) => {
                    if let Some(state) = self.state.as_deref()
                        && let Some(SlotState::Latch { value }) = state.slots.get(&key)
                    {
                        return Ok(EvalOutcome::Value(value.clone()));
                    }
                    return Ok(EvalOutcome::Missing(r));
                }
            }
        }
        if let Some(state) = self.state.as_deref()
            && let Some(SlotState::Latch { value }) = state.slots.get(&key)
        {
            return Ok(EvalOutcome::Value(value.clone()));
        }
        Ok(EvalOutcome::Missing(None))
    }

    fn eval_stateful(&mut self, index: usize, node: &Node) -> Evaluated {
        let non_finite = || {
            fail(
                "Ergebnis ist keine endliche Zahl.",
                "Result is not a finite number.",
            )
        };
        let (param, val) = if node.args.len() == 1 {
            let v = match self.eval_number(node.args[0])? {
                EvalNum::Value(v) => v,
                EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
            };
            if !v.is_finite() {
                return Err(non_finite());
            }
            (0.0, v)
        } else {
            let p = match self.eval_number(node.args[0])? {
                EvalNum::Value(v) => v,
                EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
            };
            let v = match self.eval_number(node.args[1])? {
                EvalNum::Value(v) => v,
                EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
            };
            if !p.is_finite() || !v.is_finite() {
                return Err(non_finite());
            }
            (p, v)
        };

        if node.op == Op::Tmed && param < 0.0 {
            return Err(fail(
                "TMED verlangt eine nicht-negative Zeitspanne.",
                "TMED requires a non-negative time window.",
            ));
        }

        let Some(state) = self.state.as_deref_mut() else {
            // Stateless fallback (e.g. one-shot scan): first-sample semantics.
            return ok_num(match node.op {
                Op::Tot | Op::Integral | Op::Rate | Op::Tdly => 0.0,
                _ => val,
            });
        };

        let key = (self.pid_key, index);
        let now = self.now_secs;

        let out = match node.op {
            Op::Avg => {
                let cap = param.clamp(1.0, MAX_WINDOW_SAMPLES as f64).trunc() as usize;
                let slot = state
                    .slots
                    .entry(key)
                    .or_insert_with(|| SlotState::Avg(VecDeque::new()));
                if !matches!(slot, SlotState::Avg(_)) {
                    *slot = SlotState::Avg(VecDeque::new());
                }
                let SlotState::Avg(buf) = slot else {
                    unreachable!()
                };
                buf.push_back(val);
                while buf.len() > cap {
                    buf.pop_front();
                }
                let sum: f64 = buf.iter().sum();
                sum / buf.len() as f64
            }
            Op::Ravg => {
                let slot = state.slots.entry(key).or_insert(SlotState::Ravg {
                    mean: 0.0,
                    count: 0,
                });
                if !matches!(slot, SlotState::Ravg { .. }) {
                    *slot = SlotState::Ravg {
                        mean: 0.0,
                        count: 0,
                    };
                }
                let SlotState::Ravg { mean, count } = slot else {
                    unreachable!()
                };
                *count = count.saturating_add(1);
                *mean += (val - *mean) / (*count as f64);
                *mean
            }
            Op::Tavg => {
                let tau = param;
                match state.slots.get_mut(&key) {
                    Some(SlotState::Tavg { value, last_time }) if tau > 0.0 => {
                        if let Some(prev_time) = *last_time {
                            let dt = (now - prev_time).max(0.0);
                            if dt > 0.0 {
                                let alpha = 1.0 - (-dt / tau).exp();
                                *value += alpha * (val - *value);
                            }
                        }
                        *last_time = Some(now);
                        *value
                    }
                    _ => {
                        state.slots.insert(
                            key,
                            SlotState::Tavg {
                                value: val,
                                last_time: Some(now),
                            },
                        );
                        val
                    }
                }
            }
            Op::Tmed => {
                let window = param;
                let slot = state.slots.entry(key).or_insert_with(|| SlotState::Tmed {
                    samples: VecDeque::new(),
                });
                if !matches!(slot, SlotState::Tmed { .. }) {
                    *slot = SlotState::Tmed {
                        samples: VecDeque::new(),
                    };
                }
                let SlotState::Tmed { samples } = slot else {
                    unreachable!()
                };
                if window > 0.0 {
                    let cutoff = now - window;
                    while samples.front().is_some_and(|&(t, _)| t < cutoff) {
                        samples.pop_front();
                    }
                }
                if samples.len() >= MAX_TMED_SAMPLES {
                    samples.pop_front();
                }
                samples.push_back((now, val));
                let mut vals: Vec<f64> = samples.iter().map(|&(_, v)| v).collect();
                let n = vals.len();
                if n == 1 {
                    vals[0]
                } else if n % 2 == 1 {
                    *vals.select_nth_unstable_by(n / 2, f64::total_cmp).1
                } else {
                    let (left, &mut upper, _) = vals.select_nth_unstable_by(n / 2, f64::total_cmp);
                    let lower = left.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    0.5 * (lower + upper)
                }
            }
            Op::Ewmaf => {
                let w = param.clamp(0.0, 1.0);
                match state.slots.get_mut(&key) {
                    Some(SlotState::Ewmaf { value }) => {
                        *value = w * val + (1.0 - w) * *value;
                        *value
                    }
                    _ => {
                        state.slots.insert(key, SlotState::Ewmaf { value: val });
                        val
                    }
                }
            }
            Op::Rdly => {
                let delay = param.clamp(0.0, MAX_WINDOW_SAMPLES as f64).trunc() as usize;
                if delay == 0 {
                    state
                        .slots
                        .insert(key, SlotState::Rdly(VecDeque::from([val])));
                    return ok_num(val);
                }
                let slot = state
                    .slots
                    .entry(key)
                    .or_insert_with(|| SlotState::Rdly(VecDeque::new()));
                if !matches!(slot, SlotState::Rdly(_)) {
                    *slot = SlotState::Rdly(VecDeque::new());
                }
                let SlotState::Rdly(buf) = slot else {
                    unreachable!()
                };
                buf.push_back(val);
                while buf.len() > delay + 1 {
                    buf.pop_front();
                }
                buf.front().copied().unwrap_or(val)
            }
            Op::Tdly => {
                // TDLY(seconds:value): the value as it was `seconds` ago.
                // The Torque wiki (https://wiki.torque-bhp.com/view/Equations)
                // describes it as "Time based delay - causes data to be delayed
                // by 'seconds' amount before being returned. Returns 0 until
                // data buffer is full".
                let delay = param.max(0.0);
                let slot = state.slots.entry(key).or_insert_with(|| SlotState::Tdly {
                    first_time: now,
                    samples: VecDeque::new(),
                });
                if !matches!(slot, SlotState::Tdly { .. }) {
                    *slot = SlotState::Tdly {
                        first_time: now,
                        samples: VecDeque::new(),
                    };
                }
                let SlotState::Tdly {
                    first_time,
                    samples,
                } = slot
                else {
                    unreachable!()
                };
                push_sample(samples, now, val);
                let cutoff = now - delay;
                // Keep the newest sample at or before the cutoff, and drop
                // everything older than it.
                while samples.len() > 1 && samples.get(1).is_some_and(|&(t, _)| t <= cutoff) {
                    samples.pop_front();
                }
                if delay <= 0.0 {
                    val
                } else if now - *first_time < delay {
                    0.0
                } else {
                    samples
                        .iter()
                        .rev()
                        .find(|&&(t, _)| t <= cutoff)
                        .map_or(0.0, |&(_, v)| v)
                }
            }
            Op::Tot => {
                let window = param;
                match state.slots.get_mut(&key) {
                    Some(SlotState::Tot {
                        total,
                        last_time,
                        segments,
                    }) => {
                        if let Some(prev_time) = *last_time {
                            let dt = (now - prev_time).max(0.0);
                            if val != 0.0 && dt > 0.0 {
                                *total += dt;
                                match segments.back_mut() {
                                    // Still on since the last interval ended:
                                    // lengthen it instead of storing another one.
                                    Some(last) if last.end >= prev_time => {
                                        last.end = now;
                                        last.on += dt;
                                    }
                                    _ => segments.push_back(TotSegment {
                                        start: prev_time,
                                        end: now,
                                        on: dt,
                                    }),
                                }
                                while segments.len() > MAX_TIME_QUEUE {
                                    let Some(oldest) = segments.pop_front() else {
                                        break;
                                    };
                                    if let Some(next) = segments.front_mut() {
                                        next.start = oldest.start;
                                        next.on += oldest.on;
                                    }
                                }
                            }
                        }
                        *last_time = Some(now);
                        if window <= 0.0 {
                            *total
                        } else {
                            let cutoff = now - window;
                            while segments.front().is_some_and(|s| s.end <= cutoff) {
                                segments.pop_front();
                            }
                            segments.iter().map(|s| s.inside(cutoff)).sum()
                        }
                    }
                    _ => {
                        state.slots.insert(
                            key,
                            SlotState::Tot {
                                total: 0.0,
                                last_time: Some(now),
                                segments: VecDeque::new(),
                            },
                        );
                        0.0
                    }
                }
            }
            Op::Integral => match state.slots.get_mut(&key) {
                Some(SlotState::Integral {
                    acc,
                    prev,
                    last_time,
                }) => {
                    if let Some(prev_time) = *last_time {
                        let dt = (now - prev_time).max(0.0);
                        if dt > 0.0 {
                            *acc += 0.5 * (*prev + val) * dt;
                        }
                    }
                    *prev = val;
                    *last_time = Some(now);
                    *acc
                }
                _ => {
                    state.slots.insert(
                        key,
                        SlotState::Integral {
                            acc: 0.0,
                            prev: val,
                            last_time: Some(now),
                        },
                    );
                    0.0
                }
            },
            Op::Rate => match state.slots.get_mut(&key) {
                Some(SlotState::Rate { prev, last_time }) => {
                    let rate = if let Some(prev_time) = *last_time {
                        let dt = now - prev_time;
                        if dt > 0.0 { (val - *prev) / dt } else { 0.0 }
                    } else {
                        0.0
                    };
                    *prev = val;
                    *last_time = Some(now);
                    rate
                }
                _ => {
                    state.slots.insert(
                        key,
                        SlotState::Rate {
                            prev: val,
                            last_time: Some(now),
                        },
                    );
                    0.0
                }
            },
            Op::Rmin => {
                let window = param;
                let slot = state.slots.entry(key).or_insert_with(|| SlotState::Rmin {
                    best: val,
                    samples: VecDeque::new(),
                });
                if !matches!(slot, SlotState::Rmin { .. }) {
                    *slot = SlotState::Rmin {
                        best: val,
                        samples: VecDeque::new(),
                    };
                }
                let SlotState::Rmin { best, samples } = slot else {
                    unreachable!()
                };
                if window <= 0.0 {
                    if val < *best {
                        *best = val;
                    }
                    *best
                } else {
                    let cutoff = now - window;
                    drop_expired(samples, cutoff);
                    // Monotonic deque: an older sample that is not smaller
                    // than this one can never be the minimum again while
                    // this newer one is in the window.
                    while samples.back().is_some_and(|&(_, v)| v >= val) {
                        samples.pop_back();
                    }
                    push_sample(samples, now, val);
                    drop_expired(samples, cutoff);
                    samples.front().map_or(val, |&(_, v)| v)
                }
            }
            Op::Rmax => {
                let window = param;
                let slot = state.slots.entry(key).or_insert_with(|| SlotState::Rmax {
                    best: val,
                    samples: VecDeque::new(),
                });
                if !matches!(slot, SlotState::Rmax { .. }) {
                    *slot = SlotState::Rmax {
                        best: val,
                        samples: VecDeque::new(),
                    };
                }
                let SlotState::Rmax { best, samples } = slot else {
                    unreachable!()
                };
                if window <= 0.0 {
                    if val > *best {
                        *best = val;
                    }
                    *best
                } else {
                    let cutoff = now - window;
                    drop_expired(samples, cutoff);
                    // Monotonic deque: an older sample that is not larger
                    // than this one can never be the maximum again while
                    // this newer one is in the window.
                    while samples.back().is_some_and(|&(_, v)| v <= val) {
                        samples.pop_back();
                    }
                    push_sample(samples, now, val);
                    drop_expired(samples, cutoff);
                    samples.front().map_or(val, |&(_, v)| v)
                }
            }
            Op::Slew => {
                let max_per_sec = param;
                match state.slots.get_mut(&key) {
                    Some(SlotState::Slew { value, last_time }) => {
                        if let Some(prev_time) = *last_time {
                            let dt = (now - prev_time).max(0.0);
                            if max_per_sec > 0.0 && dt > 0.0 {
                                let limit = max_per_sec * dt;
                                let step = (val - *value).clamp(-limit, limit);
                                *value += step;
                            }
                        }
                        *last_time = Some(now);
                        *value
                    }
                    _ => {
                        state.slots.insert(
                            key,
                            SlotState::Slew {
                                value: val,
                                last_time: Some(now),
                            },
                        );
                        val
                    }
                }
            }
            _ => return Err(fail("Unbekannte Operation.", "Unknown operation.")),
        };
        ok_num(out)
    }

    /// LOOKUP: an exact key first, then a range (both ends included), then
    /// the default, as Torque searches its table.
    fn lookup(&mut self, node: &Node) -> Evaluated {
        let Some(table) = &node.lookup else {
            return Err(fail("Unbekannte Operation.", "Unknown operation."));
        };
        let input = match self.eval(node.args[0])? {
            EvalOutcome::Value(v) => v,
            EvalOutcome::Missing(r) => return Ok(EvalOutcome::Missing(r)),
        };
        for entry in &table.entries {
            if entry.high.is_none() {
                let key = match self.eval(entry.low)? {
                    EvalOutcome::Value(v) => v,
                    EvalOutcome::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                let matched = match (&input, &key) {
                    (EquationValue::Number(a), EquationValue::Number(b)) => a == b,
                    (EquationValue::Text(a), EquationValue::Text(b)) => a == b,
                    _ => {
                        return Err(fail(
                            "Zahl und Text können nicht verglichen werden.",
                            "Cannot compare a number and text.",
                        ));
                    }
                };
                if matched {
                    return self.eval(entry.value);
                }
            }
        }
        for entry in &table.entries {
            if let Some(high_node) = entry.high {
                let EquationValue::Number(input_num) = input else {
                    return Err(fail(
                        "Zahl erwartet, Text erhalten.",
                        "Number expected, got text.",
                    ));
                };
                let a = match self.eval_number(entry.low)? {
                    EvalNum::Value(v) => v,
                    EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                let b = match self.eval_number(high_node)? {
                    EvalNum::Value(v) => v,
                    EvalNum::Missing(r) => return Ok(EvalOutcome::Missing(r)),
                };
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                if input_num >= lo && input_num <= hi {
                    return self.eval(entry.value);
                }
            }
        }
        match table.default {
            Some(default) => self.eval(default),
            None => Ok(EvalOutcome::Value(input)),
        }
    }
}

/// A parsed equation. Parse once, evaluate for every answer.
#[derive(Clone, Debug, Default)]
pub struct TorqueEquation {
    program: Option<Arc<Program>>,
    bytes_needed: usize,
    text: String,
    error: String,
}

impl TorqueEquation {
    pub fn new(text: &str) -> Self {
        let mut eq = Self {
            text: text.to_string(),
            ..Self::default()
        };
        let trimmed = trim(text);
        if trimmed.is_empty() {
            eq.error = l("Leere Gleichung", "Empty equation").to_string();
            return eq;
        }
        match Parser::new(trimmed).parse() {
            Ok((program, bytes_needed)) => {
                eq.program = Some(Arc::new(program));
                eq.bytes_needed = bytes_needed;
            }
            Err(error) => eq.error = error,
        }
        eq
    }

    pub fn ok(&self) -> bool {
        self.program.is_some()
    }

    /// Why parsing failed, active language. Empty if `ok()`.
    pub fn error(&self) -> &str {
        &self.error
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Number of data bytes the equation reads at most (highest letter + 1).
    pub fn bytes_needed(&self) -> usize {
        self.bytes_needed
    }

    /// Evaluates against the data bytes (A = data[0]) expecting a finite
    /// number. `Err` if a byte is missing, a division by zero happens, the
    /// result is text or missing, or the number is not finite.
    pub fn evaluate(&self, data: &[u8]) -> Result<f64, String> {
        self.evaluate_with(data, &NoValues)
    }

    /// [`Self::evaluate`], with the other values that `BARO()`, `val{Name}`
    /// and `[pid]` refer to.
    pub fn evaluate_with(&self, data: &[u8], values: &dyn EquationValues) -> Result<f64, String> {
        self.run_number(data, values, None, 0, 0.0)
    }

    /// [`Self::evaluate`], with persistent cross-round state and a caller-supplied
    /// timestamp in seconds (for deterministic tests).
    pub fn evaluate_at(
        &self,
        data: &[u8],
        state: &mut EquationState,
        pid_key: i32,
        now_secs: f64,
    ) -> Result<f64, String> {
        self.run_number(data, &NoValues, Some(state), pid_key, now_secs)
    }

    /// [`Self::evaluate_with`], with persistent cross-round state and a
    /// timestamp in seconds.
    pub fn evaluate_with_state(
        &self,
        data: &[u8],
        values: &dyn EquationValues,
        state: &mut EquationState,
        pid_key: i32,
        now_secs: f64,
    ) -> Result<f64, String> {
        self.run_number(data, values, Some(state), pid_key, now_secs)
    }

    /// Evaluates to a typed [`EquationValue`] (number or text), or `Ok(None)`
    /// when the result is missing (for example an omitted `else` or a missing
    /// referenced value).
    pub fn evaluate_value(&self, data: &[u8]) -> Result<Option<EquationValue>, String> {
        self.evaluate_value_with(data, &NoValues)
    }

    /// [`Self::evaluate_value`], with other values from `values`.
    pub fn evaluate_value_with(
        &self,
        data: &[u8],
        values: &dyn EquationValues,
    ) -> Result<Option<EquationValue>, String> {
        self.run_value(data, values, None, 0, 0.0)
    }

    /// [`Self::evaluate_value`], with persistent cross-round state and a
    /// timestamp in seconds.
    pub fn evaluate_value_at(
        &self,
        data: &[u8],
        state: &mut EquationState,
        pid_key: i32,
        now_secs: f64,
    ) -> Result<Option<EquationValue>, String> {
        self.run_value(data, &NoValues, Some(state), pid_key, now_secs)
    }

    /// [`Self::evaluate_value_with`], with persistent cross-round state and a
    /// timestamp in seconds.
    pub fn evaluate_value_with_state(
        &self,
        data: &[u8],
        values: &dyn EquationValues,
        state: &mut EquationState,
        pid_key: i32,
        now_secs: f64,
    ) -> Result<Option<EquationValue>, String> {
        self.run_value(data, values, Some(state), pid_key, now_secs)
    }

    pub(crate) fn evaluate_outcome(
        &self,
        data: &[u8],
        values: &dyn EquationValues,
        state: Option<&mut EquationState>,
        pid_key: i32,
        now_secs: f64,
    ) -> Result<EvalOutcome, String> {
        let Some(program) = &self.program else {
            return Err(self.error.clone());
        };
        let mut ev = Evaluator {
            program,
            data,
            values,
            state,
            pid_key,
            now_secs,
        };
        let outcome = ev.eval(program.root)?;
        if let EvalOutcome::Value(EquationValue::Number(n)) = outcome
            && !n.is_finite()
        {
            return Err(fail(
                "Ergebnis ist keine endliche Zahl.",
                "Result is not a finite number.",
            ));
        }
        Ok(outcome)
    }

    fn run_value(
        &self,
        data: &[u8],
        values: &dyn EquationValues,
        state: Option<&mut EquationState>,
        pid_key: i32,
        now_secs: f64,
    ) -> Result<Option<EquationValue>, String> {
        match self.evaluate_outcome(data, values, state, pid_key, now_secs)? {
            EvalOutcome::Value(v) => Ok(Some(v)),
            EvalOutcome::Missing(_) => Ok(None),
        }
    }

    fn run_number(
        &self,
        data: &[u8],
        values: &dyn EquationValues,
        state: Option<&mut EquationState>,
        pid_key: i32,
        now_secs: f64,
    ) -> Result<f64, String> {
        match self.evaluate_outcome(data, values, state, pid_key, now_secs)? {
            EvalOutcome::Value(EquationValue::Number(v)) => Ok(v),
            EvalOutcome::Value(EquationValue::Text(_)) => Err(fail(
                "Ergebnis ist Text, keine Zahl.",
                "Result is text, not a number.",
            )),
            EvalOutcome::Missing(Some(name)) => {
                Err(format!("{}: {name}", l("Unbekannter Name", "Unknown name")))
            }
            EvalOutcome::Missing(None) => Err(fail("Kein Wert.", "No value.")),
        }
    }

    /// Whether the equation uses any stateful over-time function.
    pub fn uses_state(&self) -> bool {
        self.program
            .as_ref()
            .is_some_and(|p| p.nodes.iter().any(|n| n.op.is_stateful()))
    }

    /// Whether the equation uses `BARO()`.
    pub fn uses_baro(&self) -> bool {
        self.program
            .as_ref()
            .is_some_and(|p| p.nodes.iter().any(|n| n.op == Op::Baro))
    }

    /// Whether the equation refers to other PIDs with `val{...}` or `[pid]`.
    pub fn uses_references(&self) -> bool {
        self.program.as_ref().is_some_and(|p| {
            p.nodes
                .iter()
                .any(|n| matches!(n.op, Op::Named | Op::PidRef))
        })
    }

    /// Index of a byte name: "A" -> 0, "Z" -> 25, "AA" -> 26. `None` if it is
    /// not one or two letters.
    pub fn byte_index(name: &str) -> Option<usize> {
        let n = name.to_ascii_uppercase();
        let b = n.as_bytes();
        let letter = |c: u8| c.is_ascii_uppercase();
        match b {
            [a] if letter(*a) => Some(usize::from(a - b'A')),
            [a, c] if letter(*a) && letter(*c) => {
                Some(26 + usize::from(a - b'A') * 26 + usize::from(c - b'A'))
            }
            _ => None,
        }
    }
}
