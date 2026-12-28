// Control units on 29-bit CAN that answer no question of their own for some
// seconds after every request to all units at once. Measured on a Fiat Doblo
// (issue 427): the engine is silent for 5.2 s, the body computer answers at
// once. Standard values are such requests, so beside them a manufacturer value
// of that unit never comes. Only what a unit does decides: one that answers
// right after such a request is left alone for good.
use std::time::{Duration, Instant};

use caruspex_i18n::l;
use caruspex_record::{CustomPid, CustomReading, DirectAsk, single_unit};

use super::Worker;

/// The 5.2 s measured, and a little more.
const WINDOW: Duration = Duration::from_millis(5500);
/// The part of that time in which an answer shows that a unit is not silent.
const AT_ONCE: u32 = 5;
/// Beside standard values a silent unit is asked again this often: it may
/// have been switched off, or be another car's by now.
const AGAIN: Duration = Duration::from_secs(10);
/// Questions without an answer that count, not a single lost frame.
const MISSES: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Unknown,
    /// Answers right after a request to all, or never.
    Ordinary,
    /// No answer yet, and every question came too soon to tell why.
    Suspected,
    /// Silent after a request to all, and there when left alone.
    Silent,
}

struct Unit {
    id: u32,
    kind: Kind,
    /// Questions without an answer, soon after a request to all and later.
    soon: u8,
    later: u8,
    asked: Option<Instant>,
}

pub(super) struct Silence {
    units: Vec<Unit>,
    /// The next tick of the live loop has nothing to ask before this.
    pub(super) pause: Option<Instant>,
    /// Shorter in tests.
    pub(super) window: Duration,
    pub(super) again: Duration,
}

impl Default for Silence {
    fn default() -> Self {
        Self {
            units: Vec::new(),
            pause: None,
            window: WINDOW,
            again: AGAIN,
        }
    }
}

impl Silence {
    /// Another connection, perhaps another car.
    pub(super) fn forget(&mut self) {
        self.units.clear();
        self.pause = None;
    }

    /// A new measurement asks every unit at once.
    pub(super) fn new_measurement(&mut self) {
        self.pause = None;
        for unit in &mut self.units {
            unit.asked = None;
        }
    }

    #[cfg(test)]
    pub(super) fn known(&self) -> usize {
        self.units.len()
    }

    #[cfg(test)]
    pub(super) fn silent(&self) -> bool {
        self.units.iter().any(|u| u.kind == Kind::Silent)
    }

    fn note(&mut self, asks: &[DirectAsk]) {
        for ask in asks {
            let at = self.units.iter().position(|u| u.id == ask.unit);
            let at = at.unwrap_or_else(|| {
                self.units.push(Unit {
                    id: ask.unit,
                    kind: Kind::Unknown,
                    soon: 0,
                    later: 0,
                    asked: None,
                });
                self.units.len() - 1
            });
            let unit = &mut self.units[at];
            unit.asked = Some(Instant::now());
            let soon = ask.over.is_some_and(|t| t < self.window);
            // The silence ends a little before the window does, so an answer
            // late in it is none of a unit that answers at once.
            let at_once = ask.over.is_some_and(|t| t < self.window / AT_ONCE);
            let later = ask.sent.is_none_or(|t| t >= self.window);
            match (ask.answered, unit.kind) {
                (_, Kind::Ordinary) => {}
                (true, _) if at_once => unit.kind = Kind::Ordinary,
                (true, Kind::Suspected) => unit.kind = Kind::Silent,
                (true, _) => unit.later = 0,
                (false, Kind::Silent) => {}
                (false, _) if soon => {
                    unit.soon = unit.soon.saturating_add(1);
                    if unit.soon >= MISSES {
                        unit.kind = Kind::Suspected;
                    }
                }
                (false, _) if later => {
                    unit.later = unit.later.saturating_add(1);
                    if unit.later >= MISSES {
                        unit.kind = Kind::Ordinary;
                    }
                }
                (false, _) => {}
            }
        }
    }

    fn unit(&self, pid: &CustomPid) -> Option<&Unit> {
        let id = single_unit(pid)?;
        self.units
            .iter()
            .find(|u| u.id == id && matches!(u.kind, Kind::Suspected | Kind::Silent))
    }
}

impl Worker {
    /// What this round asks of these manufacturer values. Without standard
    /// values beside them a silent unit gets one question after a request to
    /// all, in case it is not silent after all, and is then left alone until
    /// it answers again. Beside them it is asked now and then, so that it does
    /// not take half of their rounds. Everything else is asked as always.
    pub(super) fn without_silent_units(&mut self, mut keys: Vec<i32>) -> Vec<i32> {
        self.silence.pause = None;
        let known = |u: &Unit| matches!(u.kind, Kind::Suspected | Kind::Silent);
        if keys.is_empty() || !self.silence.units.iter().any(known) {
            return keys;
        }
        let window = self.silence.window;
        let since = self.elm.since_broadcast();
        let Some(since) = since.filter(|&t| t < window) else {
            return keys;
        };
        let alone = self.poll_pids.is_empty();
        let again = self.silence.again;
        let mut tried = Vec::new();
        keys.retain(|&key| {
            if !self.custom_poll_keys.contains(&key) {
                return true; // stands in for a standard value
            }
            let pid = self.find_custom(key);
            let Some(unit) = pid.as_ref().and_then(|p| self.silence.unit(p)) else {
                return true;
            };
            if alone && unit.kind == Kind::Silent {
                let first = unit.asked.is_none_or(|t| t.elapsed() > since);
                let ask = first && !tried.contains(&unit.id);
                tried.push(unit.id);
                ask
            } else if alone {
                true
            } else {
                unit.asked.is_none_or(|t| t.elapsed() >= again)
            }
        });
        if keys.is_empty() && alone {
            // The look for new fault codes comes as punctually as ever.
            let now = Instant::now();
            let end = now + (window - since);
            self.silence.pause = Some(self.next_fault_look().map_or(end, |t| t.clamp(now, end)));
        }
        keys
    }

    /// What the control units did in this round, and beside standard values
    /// why there is none of a silent unit instead of an empty line.
    pub(super) fn note_direct(
        &mut self,
        asks: &[DirectAsk],
        list: &[CustomPid],
        readings: &mut [CustomReading],
    ) {
        if self.interrupted() || self.elm.known_lost() || self.elm.silent() {
            return;
        }
        self.silence.note(asks);
        if self.poll_pids.is_empty() || !self.poll_timer.active {
            return;
        }
        for (pid, r) in list.iter().zip(readings) {
            if r.ok || r.answered || r.no_value || r.withheld {
                continue;
            }
            let Some(unit) = self.silence.unit(pid) else {
                continue;
            };
            r.withheld = true;
            r.error = if unit.kind == Kind::Silent {
                l(
                    "Dieses Steuergerät schweigt nach jeder Standardabfrage einige Sekunden: Bitte nur Herstellerwerte auswählen, dann kommt der Wert.",
                    "This control unit stays silent for some seconds after every standard request: please choose manufacturer values only, then the value comes.",
                )
            } else {
                l(
                    "Neben Standardwerten antwortet dieses Steuergerät nicht: Bitte einmal nur Herstellerwerte auswählen, manche schweigen nach jeder Standardabfrage.",
                    "This control unit does not answer beside standard values: please try manufacturer values only, some stay silent after every standard request.",
                )
            }
            .to_string();
        }
    }
}
