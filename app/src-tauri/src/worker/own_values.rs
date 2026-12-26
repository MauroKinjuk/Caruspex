// What the owner set for the own and manufacturer values of a car: which are
// never asked, and which stand in for a standard PID the car does not answer
// or answers worse. The interface keeps it with the car (state/ownValues.ts)
// and hands it over by the keys of this start.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use caruspex_data::ecu_addresses::alarm_units;
use caruspex_data::pids::find_pid;
use caruspex_i18n::l;
use caruspex_protocols::LiveValue;
use caruspex_record::{
    CustomPid, CustomReading, PersistedPidState, USER_KEY_BASE, equation_sources,
};
use serde::Deserialize;
use serde_json::json;

use super::Worker;
use super::convert::to_row;
use crate::rows::LiveRow;
use crate::texts::args;

/// How often persisted equation state is checkpointed while live polling
/// runs, so an unexpected stop does not lose long-term history.
const STATE_CHECKPOINT_INTERVAL: Duration = Duration::from_secs(60);

fn unix_now_secs() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OwnValues {
    /// Not asked and not worked out, whatever page is open.
    pub off: HashSet<i32>,
    pub stand_ins: Vec<StandIn>,
    /// Custom PID keys whose stateful equation slots persist for this car,
    /// mapped to their stable garage ref (`own|...` / `pack|...`).
    pub persist: HashMap<i32, String>,
    /// Active garage car id (empty when the connected car is not in the garage).
    pub car_id: String,
    /// Saved equation state snapshots loaded from garage/localStorage, keyed
    /// by runtime PID key. Consumed on hydrate and cleared before storing.
    pub saved_state: HashMap<i32, PersistedPidState>,
}

/// The value `key` is delivered as the standard PID `pid`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StandIn {
    pub pid: i32,
    pub key: i32,
    /// Also when the car has the standard PID; it is read then only while the
    /// value has none.
    pub always: bool,
    /// From the unit of the value to the one of the PID.
    pub factor: f64,
    pub offset: f64,
}

/// The values the start page shows as tiles.
const TILES: [i32; 4] = [0x05, 0x2F, 0x42, 0xA6];

impl StandIn {
    /// The value as the standard PID: its name, unit, scale and limits.
    fn as_standard(&self, value: f64) -> Option<LiveValue> {
        let spec = find_pid(self.pid)?;
        let first = spec.values.first()?;
        let value = value * self.factor + self.offset;
        value.is_finite().then(|| LiveValue {
            pid: self.pid,
            key: first.key,
            sub: first.sub,
            name: first.name.to_string(),
            unit: first.unit.to_string(),
            value,
            warn: first.warns(value),
            category: spec.category,
            display_min: first.display_min,
            display_max: first.display_max,
            ..LiveValue::default()
        })
    }
}

impl Worker {
    pub(super) fn set_own_values(&mut self, mut own: OwnValues) {
        let incoming_saved = std::mem::take(&mut own.saved_state);
        let alarm = alarm_units(self.car_family.as_deref().unwrap_or_default());
        own.stand_ins.retain(|s| {
            !own.off.contains(&s.key)
                && find_pid(s.pid)
                    .and_then(|p| p.values.first())
                    .is_some_and(|v| v.text.is_none())
                && self
                    .find_custom(s.key)
                    .is_some_and(|p| !p.asks_one_of(&alarm))
        });

        let car_changed = self.hydrated_car_id.as_deref() != Some(own.car_id.as_str());
        if car_changed {
            if self.equation_state_dirty {
                self.save_persisted_state();
            }
            self.equation_state.reset_all();
            self.hydrated_keys.clear();
            self.hydrated_car_id = Some(own.car_id.clone());
        }
        self.hydrated_keys.retain(|k| own.persist.contains_key(k));
        if !incoming_saved.is_empty() {
            let now_secs = self.equation_state.elapsed_secs();
            let wall_secs = unix_now_secs();
            for (&key, snapshot) in &incoming_saved {
                if !own.persist.contains_key(&key)
                    || self.hydrated_keys.contains(&key)
                    || self.equation_state.has_pid_state(key)
                {
                    continue;
                }
                if let Some(pid) = self.find_custom(key) {
                    self.equation_state.import_pid_state(
                        key,
                        &pid.equation,
                        snapshot,
                        now_secs,
                        wall_secs,
                    );
                    self.hydrated_keys.insert(key);
                }
            }
        }

        if own == self.own {
            return;
        }
        let before = self.polled_with_sources();
        let new: Vec<i32> = own
            .stand_ins
            .iter()
            .filter(|s| !self.own.stand_ins.contains(s))
            .map(|s| s.pid)
            .collect();
        self.own = own;
        self.share_out();
        self.forget_unread(&before);
        if !self.obd_ready || self.truck_connected() {
            return;
        }
        self.leave_unused_sessions();
        self.tell_stand_ins();
        // The tiles were filled right after connecting, before the car was
        // known and with it what stands in for them.
        if !self.poll_timer.active && !self.supported.is_empty() {
            for pid in TILES.into_iter().filter(|p| new.contains(p)) {
                self.read_tile(pid);
            }
        }
    }

    /// Whether this one is read in place of its standard PID.
    fn stands_in(&self, s: &StandIn) -> bool {
        s.always || (!self.supported.is_empty() && !self.supported.contains(&s.pid))
    }

    fn stand_in_for(&self, pid: i32) -> Option<&StandIn> {
        self.own
            .stand_ins
            .iter()
            .find(|s| s.pid == pid && self.stands_in(s))
    }

    /// Splits what the pages asked for into the standard PIDs and the values
    /// that stand in for one.
    pub(super) fn share_out(&mut self) {
        self.poll_pids = Vec::new();
        self.standing = Vec::new();
        for &pid in &self.asked_pids.clone() {
            match self.stand_in_for(pid).cloned() {
                Some(s) => self.standing.push(s),
                None => self.poll_pids.push(pid),
            }
        }
        self.poll_index = 0;
    }

    /// The car has said which standard PIDs it has.
    pub(super) fn learn_supported(&mut self, supported: &BTreeSet<i32>) {
        if supported.is_empty() || self.supported == *supported {
            return;
        }
        self.supported.clone_from(supported);
        self.share_out();
        self.tell_stand_ins();
    }

    /// The standard PIDs the car lacks and a value stands in for: the pages
    /// offer them like the others.
    fn tell_stand_ins(&self) {
        let pids: Vec<i32> = self
            .own
            .stand_ins
            .iter()
            .filter(|s| self.stands_in(s) && !self.supported.contains(&s.pid))
            .map(|s| s.pid)
            .collect();
        self.emit("stand_ins", json!({ "pids": pids }));
    }

    /// The manufacturer and own values the loop reads: the ones the pages
    /// asked for and the ones that stand in for a standard PID.
    pub(super) fn polled_custom(&self) -> Vec<i32> {
        let mut keys: Vec<i32> = Vec::new();
        let standing = self.standing.iter().map(|s| s.key);
        for key in self.custom_poll_keys.iter().copied().chain(standing) {
            if !self.own.off.contains(&key) && !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys
    }

    /// These values without the ones that are switched off, behind them the
    /// ones they are worked out from. The number says where those begin, and
    /// the list which value lacks a source on purpose, and why.
    pub(super) fn with_sources(&self, keys: &[i32]) -> (Vec<CustomPid>, usize, Vec<(i32, String)>) {
        let mut list: Vec<CustomPid> = keys
            .iter()
            .filter(|k| !self.own.off.contains(k))
            .filter_map(|&k| self.find_custom(k))
            .collect();
        let asked = list.len();
        let mut held: Vec<(i32, String)> = Vec::new();
        // No built-in value is worked out from another one.
        let refers = |p: &CustomPid| p.key >= USER_KEY_BASE && p.equation.contains(['[', '{']);
        if !list.iter().any(refers) {
            return (list, asked, held);
        }
        let Ok(pool) = self.user_pids.lock() else {
            return (list, asked, held);
        };
        let alarm = alarm_units(self.car_family.as_deref().unwrap_or_default());
        for i in 0..asked {
            if !refers(&list[i]) {
                continue;
            }
            let key = list[i].key;
            let mut seen = vec![key];
            let mut open = vec![list[i].equation.clone()];
            while let Some(equation) = open.pop() {
                for source in equation_sources(&equation, &pool) {
                    if seen.contains(&source.key) {
                        continue;
                    }
                    seen.push(source.key);
                    let there = list.iter().any(|p| p.key == source.key);
                    let why = if self.own.off.contains(&source.key) {
                        Some(l(
                            "Die Quelle „%1“ ist ausgeschaltet.",
                            "The source \"%1\" is switched off.",
                        ))
                    } else if !there && source.asks_one_of(&alarm) {
                        Some(l(
                            "Die Quelle „%1“ fragt ein Steuergerät, das die Alarmanlage auslösen kann. Sie wird nur gelesen, wenn du sie selbst ankreuzt.",
                            "The source \"%1\" asks a control unit that can set off the alarm. It is only read when you tick it yourself.",
                        ))
                    } else {
                        None
                    };
                    if let Some(why) = why {
                        if held.iter().all(|(k, _)| *k != key) {
                            held.push((key, args(why, &[&source.name])));
                        }
                        continue;
                    }
                    if !there {
                        list.push(source.clone());
                    }
                    open.push(source.equation.clone());
                }
            }
        }
        (list, asked, held)
    }

    /// Everything the loop reads, with the sources.
    pub(super) fn polled_with_sources(&self) -> Vec<i32> {
        let list = self.with_sources(&self.polled_custom()).0;
        list.iter().map(|p| p.key).collect()
    }

    /// Collects serialized snapshots of all tagged persistent PIDs that
    /// currently hold live equation state.
    pub(super) fn collect_persisted_states(&self) -> BTreeMap<String, PersistedPidState> {
        let mut out = BTreeMap::new();
        if self.own.persist.is_empty() {
            return out;
        }
        let now_secs = self.equation_state.elapsed_secs();
        let wall_secs = unix_now_secs();
        for (&key, ref_name) in &self.own.persist {
            let Some(pid) = self.find_custom(key) else {
                continue;
            };
            if let Some(snap) =
                self.equation_state
                    .export_pid_state(key, &pid.equation, now_secs, wall_secs)
            {
                out.insert(ref_name.clone(), snap);
            }
        }
        out
    }

    /// Emits `equation_state_saved` so the interface persists snapshots to
    /// `garage.json` (or `localStorage` when no garage car is selected).
    pub(super) fn save_persisted_state(&mut self) {
        let states = self.collect_persisted_states();
        if !states.is_empty() {
            self.emit(
                "equation_state_saved",
                json!({ "carId": self.own.car_id, "states": states }),
            );
        }
        self.equation_state_dirty = false;
        self.last_state_checkpoint = Instant::now();
    }

    /// Periodically checkpoints dirty persisted state during live polling.
    pub(super) fn maybe_checkpoint_persisted_state(&mut self) {
        if self.equation_state_dirty
            && self.last_state_checkpoint.elapsed() >= STATE_CHECKPOINT_INTERVAL
        {
            self.save_persisted_state();
        }
    }

    /// Writes persisted state directly to `garage.json` during worker shutdown
    /// (when the webview is already closed and cannot handle events).
    pub(super) fn flush_persisted_state_to_garage(&mut self) {
        let states = self.collect_persisted_states();
        if !states.is_empty()
            && !self.own.car_id.is_empty()
            && let Some(path) = &self.garage_path
        {
            let _ = crate::garage::update_saved_equation_state(path, &self.own.car_id, &states);
        }
        self.equation_state_dirty = false;
    }

    /// Clears all untagged PIDs while keeping tagged persistent PIDs intact.
    pub(super) fn reset_untagged_equation_state(&mut self) {
        if self.own.persist.is_empty() {
            self.equation_state.reset_all();
        } else {
            let keep: HashSet<i32> = self.own.persist.keys().copied().collect();
            self.equation_state.reset_untagged(&keep);
        }
    }

    /// Explicitly resets one custom PID's live equation state.
    pub(super) fn reset_custom_pid_state(&mut self, key: i32) {
        self.equation_state.reset_pid(key);
        self.hydrated_keys.remove(&key);
    }

    /// Values over time start anew once they are not read any more, unless
    /// tagged to persist for this car (in which case their state is saved and
    /// their timestamp anchors are cleared so the idle gap is never integrated).
    pub(super) fn forget_unread(&mut self, before: &[i32]) {
        let now = self.polled_with_sources();
        let leaving_persisted = before
            .iter()
            .any(|k| !now.contains(k) && self.own.persist.contains_key(k));
        if leaving_persisted {
            self.save_persisted_state();
        }
        if now.is_empty() {
            self.reset_untagged_equation_state();
            self.equation_state.reanchor_all();
            return;
        }
        for key in before.iter().filter(|k| !now.contains(k)) {
            if self.own.persist.contains_key(key) {
                self.equation_state.reanchor_pid(*key);
            } else {
                self.equation_state.reset_pid(*key);
            }
        }
    }

    pub(super) fn leave_unused_sessions(&mut self) {
        if !self.needs_session(&self.polled_custom()) {
            self.sessions.leave_all(&mut self.elm);
        }
    }

    /// The rows of the standard PIDs these readings stand in for. Where one
    /// has no value the car is asked for the PID itself, when it has it.
    pub(super) fn stand_in_rows(
        &mut self,
        list: &[CustomPid],
        readings: &[CustomReading],
    ) -> Vec<LiveRow> {
        let mut values = Vec::new();
        for s in self.standing.clone() {
            let Some(at) = list.iter().position(|p| p.key == s.key) else {
                continue;
            };
            let own = readings[at].ok.then_some(readings[at].value.value);
            let value = match own.and_then(|v| s.as_standard(v)) {
                None if self.supported.contains(&s.pid) => self.with_obd(|o| o.read_live(s.pid)),
                value => value,
            };
            values.extend(value);
        }
        #[cfg(desktop)]
        self.keep_for_ai(&values);
        values.iter().map(to_row).collect()
    }

    /// One reading of the values the start page shows as tiles, so they are
    /// not empty until a measurement runs.
    pub(super) fn read_tiles(&mut self) {
        for pid in TILES {
            self.read_tile(pid);
        }
    }

    fn read_tile(&mut self, pid: i32) {
        let own = self.stand_in_for(pid).cloned().and_then(|s| {
            let (_, readings, _) = self.ask_custom(&[s.key]);
            let reading = readings.first().filter(|r| r.ok)?;
            s.as_standard(reading.value.value)
        });
        let has = self.supported.is_empty() || self.supported.contains(&pid);
        let value = match own {
            None if has => self.with_obd(|o| o.read_live(pid)),
            own => own,
        };
        if let Some(value) = value {
            self.emit_live(&[to_row(&value)]);
        }
    }
}
