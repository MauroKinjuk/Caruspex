// What the functions over time of an own value hold (a total, a smoothed
// level) is kept for the car where the owner asked for it, and goes on at the
// next measurement, also after the app was closed. A file of its own beside
// the imported values: the interface writes the garage, the worker this one.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use caruspex_record::CustomPid;
use serde::{Deserialize, Serialize};

use super::Worker;
use crate::settings::write_atomically;

const FILE_NAME: &str = "kept_values.json";
/// While measuring it is written this often, so that a crash or an empty
/// battery costs two minutes and not weeks.
const EVERY: Duration = Duration::from_secs(120);
/// Beyond this a value is not kept: a formula with many long windows.
const MAX_STATE: usize = 1 << 20;

/// The worker writes this file, and the garage takes out a car that is gone.
static FILE: Mutex<()> = Mutex::new(());

/// One value of a car. The keys of imported values are given anew with every
/// start, so it is found by what identifies it. With another equation the
/// state means nothing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct KeptValue {
    name: String,
    request: String,
    header: String,
    equation: String,
    /// Seconds since 1970.
    saved: f64,
    state: String,
}

impl KeptValue {
    fn is_of(&self, pid: &CustomPid) -> bool {
        self.name == pid.name && self.request == pid.request && self.header == pid.header
    }
}

/// By the id of the car in the garage.
type Cars = BTreeMap<String, Vec<KeptValue>>;

/// A file that cannot be read counts as empty: it is only a convenience.
fn load(path: &Path) -> Cars {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn store(path: &Path, cars: &Cars) {
    let done = if cars.is_empty() {
        std::fs::remove_file(path).map_err(|e| e.to_string())
    } else {
        serde_json::to_vec(cars)
            .map_err(|e| e.to_string())
            .and_then(|text| write_atomically(path, &text))
    };
    if let Err(e) = done {
        eprintln!("{}: {e}", path.display());
    }
}

/// Changes the file, when there is something to change.
fn change(path: &Path, edit: impl FnOnce(&mut Cars)) {
    let _one = FILE.lock();
    let before = load(path);
    let mut cars = before.clone();
    edit(&mut cars);
    cars.retain(|_, values| !values.is_empty());
    if cars != before {
        store(path, &cars);
    }
}

/// Forgets the cars that are not in the garage any more.
pub(crate) fn only_cars(config_dir: &Path, is_there: impl Fn(&str) -> bool) {
    let path = config_dir.join(FILE_NAME);
    if path.exists() {
        change(&path, |cars| cars.retain(|id, _| is_there(id)));
    }
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

#[derive(Default)]
pub(super) struct Kept {
    /// None: nothing is written (tests).
    path: Option<PathBuf>,
    /// Read from the file and not taken up yet, by key.
    waiting: HashMap<i32, KeptValue>,
    /// `waiting` is what the file has for the values that hold nothing.
    looked: bool,
    written: Option<Instant>,
}

impl Kept {
    pub(super) fn keep_in(&mut self, config_dir: Option<&Path>) {
        self.path = config_dir.map(|dir| dir.join(FILE_NAME));
    }
}

impl Worker {
    /// The values whose state is kept, when it is known which car this is.
    fn kept_pids(&self) -> Vec<CustomPid> {
        if self.kept.path.is_none() || self.own.car.is_empty() {
            return Vec::new();
        }
        let keys = self.own.keep.iter();
        keys.filter_map(|&key| self.find_custom(key)).collect()
    }

    /// Writes down what the kept values hold now. Before anything that makes
    /// them forget it, and now and then while measuring.
    pub(super) fn put_by(&mut self) {
        self.kept.written = Some(Instant::now());
        self.kept.looked = false;
        self.kept.waiting.clear();
        if self.equation_state.is_empty() {
            return;
        }
        let elapsed = self.equation_state.elapsed_secs();
        let saved = now();
        let held: Vec<KeptValue> = self
            .kept_pids()
            .into_iter()
            .filter_map(|pid| {
                let state = self.equation_state.save(pid.key, elapsed)?;
                (state.len() <= MAX_STATE).then_some(KeptValue {
                    name: pid.name,
                    request: pid.request,
                    header: pid.header,
                    equation: pid.equation,
                    saved,
                    state,
                })
            })
            .collect();
        if let Some(path) = &self.kept.path
            && !held.is_empty()
        {
            change(path, |cars| {
                let values = cars.entry(self.own.car.clone()).or_default();
                for new in held {
                    let same = |v: &KeptValue| {
                        v.name == new.name && v.request == new.request && v.header == new.header
                    };
                    values.retain(|v| !same(v));
                    values.push(new);
                }
            });
        }
    }

    /// While measuring, every two minutes.
    pub(super) fn put_by_when_due(&mut self) {
        if self.own.keep.is_empty() {
            return;
        }
        if self.kept.written.get_or_insert_with(Instant::now).elapsed() >= EVERY {
            self.put_by();
        }
    }

    /// Before a reading: what holds nothing yet goes on with what was kept.
    pub(super) fn take_up(&mut self) {
        if self.own.keep.is_empty() {
            return;
        }
        if !self.kept.looked {
            self.kept.looked = true;
            self.kept.waiting.clear();
            let pids = self.kept_pids();
            let Some(path) = &self.kept.path else { return };
            let values = {
                let _one = FILE.lock();
                load(path).remove(&self.own.car).unwrap_or_default()
            };
            for pid in pids {
                if self.equation_state.has(pid.key) {
                    continue;
                }
                let kept = values.iter().find(|v| v.is_of(&pid));
                if let Some(value) = kept.filter(|v| v.equation == pid.equation) {
                    self.kept.waiting.insert(pid.key, value.clone());
                }
            }
        }
        if self.kept.waiting.is_empty() {
            return;
        }
        let elapsed = self.equation_state.elapsed_secs();
        for (key, value) in self.kept.waiting.drain() {
            let gap = now() - value.saved;
            self.equation_state.restore(key, &value.state, elapsed, gap);
        }
    }

    /// The owner chose other values to keep, or this is another car. `was`
    /// is what was set before.
    pub(super) fn keep_others(&mut self, was: &super::OwnValues) {
        let same_car = was.car == self.own.car;
        if same_car && was.keep == self.own.keep {
            return;
        }
        self.kept.looked = false;
        // What ran for a few seconds before the car was known makes room for
        // what was kept, and there is only something kept where the owner
        // had asked for it before.
        let new: Vec<CustomPid> = self
            .kept_pids()
            .into_iter()
            .filter(|p| !same_car || !was.keep.contains(&p.key))
            .collect();
        let gone: Vec<CustomPid> = was
            .keep
            .iter()
            .filter(|k| same_car && !self.own.keep.contains(k))
            .filter_map(|&k| self.find_custom(k))
            .collect();
        let Some(path) = &self.kept.path else { return };
        if new.is_empty() && gone.is_empty() {
            return;
        }
        let car = &self.own.car;
        let mut known = Vec::new();
        change(path, |cars| {
            if let Some(values) = cars.get_mut(car) {
                values.retain(|v| !gone.iter().any(|p| v.is_of(p)));
                known.clone_from(values);
            }
        });
        for pid in new {
            let kept = known.iter().find(|v| v.is_of(&pid));
            if kept.is_some_and(|v| v.equation == pid.equation) {
                self.equation_state.reset_pid(pid.key);
            }
        }
    }
}
