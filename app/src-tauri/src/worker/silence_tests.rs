// A simulated car on 29-bit CAN whose engine answers no question of its own
// for a while after every request to all units, as measured on a Fiat Doblo
// (issue 427): 5.2 s, the body computer answers at once.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use caruspex_link::Transport;
use caruspex_record::{CustomPid, USER_KEY_BASE};
use serde_json::Value;

use super::tests::Collect;
use super::*;

const BOOST: i32 = USER_KEY_BASE;
const OIL: i32 = USER_KEY_BASE + 1;
const BATTERY: i32 = USER_KEY_BASE + 2;
const ABSENT: i32 = USER_KEY_BASE + 3;
const RPM: i32 = 0x0C;

/// When a request went out, to which header and what.
type Sent = Arc<Mutex<Vec<(Instant, String, String)>>>;

struct Doblo {
    /// In milliseconds.
    silence: Arc<AtomicU64>,
    header: String,
    /// The answers name their sender.
    senders: bool,
    asked_all: Option<Instant>,
    answer: Vec<u8>,
    sent: Sent,
}

impl Transport for Doblo {
    fn write(&mut self, data: &[u8]) -> bool {
        let line = String::from_utf8_lossy(data).trim().to_string();
        if let Some(header) = line.strip_prefix("ATSH") {
            self.header = header.trim().to_string();
        }
        let now = Instant::now();
        let request = !line.starts_with("AT") && !line.starts_with("ST");
        if request {
            let sent = (now, self.header.clone(), line.clone());
            self.sent.lock().unwrap().push(sent);
        }
        let silent = self
            .asked_all
            .is_some_and(|t| now.duration_since(t) < ms(self.silence.load(Ordering::Relaxed)));
        let answer = match (self.header.as_str(), line.as_str()) {
            (_, "ATZ" | "ATI") => "ELM327 v2.3",
            (_, "ATDPN") => "7",
            (_, "ATDP") => "ISO 15765-4 (CAN 29/500)",
            (_, l) if l.starts_with("AT") => "OK",
            (_, l) if l.starts_with("ST") => "?",
            ("DA10F1", _) if silent => "NO DATA",
            ("DA10F1", "2218E4") => "6218E43C",
            ("DA10F1", "2218E2") => "6218E250",
            ("DA40F1", "221004") => "6210047B",
            ("DA10F1" | "DA40F1" | "DA99F1", _) => "NO DATA",
            (_, "0100") => "4100983B0011",
            (_, "07") => "4700",
            (_, l) if l.starts_with("010C") => "410C0FA0",
            _ => "NO DATA",
        };
        match line.as_str() {
            "ATH1" => self.senders = true,
            "ATH0" | "ATZ" => self.senders = false,
            _ => {}
        }
        let data = request && answer != "NO DATA" && self.senders;
        let answer = if data {
            let unit = if self.header == "DA40F1" { "40" } else { "10" };
            format!("18DAF1{unit}{:02X}{answer}", answer.len() / 2)
        } else {
            answer.to_string()
        };
        if request && !self.header.starts_with("DA") {
            self.asked_all = Some(now);
        }
        self.answer = format!("{answer}\r\r>").into_bytes();
        true
    }
    fn read(&mut self, _timeout_ms: u64) -> Vec<u8> {
        std::mem::take(&mut self.answer)
    }
    fn flush_input(&mut self) {}
    fn name(&self) -> String {
        "doblo".into()
    }
}

struct Car {
    worker: Worker,
    sink: Arc<Collect>,
    sent: Sent,
    silence: Arc<AtomicU64>,
}

/// `silence`: how long the engine is silent. Caruspex waits a tenth more, as
/// it does with the 5.2 s measured.
fn car(silence: Duration) -> Car {
    let sink = Arc::new(Collect::default());
    let mut worker = Worker::new(sink.clone(), Arc::new(AtomicBool::new(false)));
    worker.apply_settings(AppSettings {
        watch_faults: true,
        ..AppSettings::default()
    });
    let pid = |key, unit: &str, request: &str| CustomPid {
        key,
        name: request.into(),
        request: request.into(),
        header: format!("18DA{unit}F1"),
        equation: "A".into(),
        ..CustomPid::default()
    };
    *worker.user_pids.lock().unwrap() = vec![
        pid(BOOST, "10", "2218E4"),
        pid(OIL, "10", "2218E2"),
        pid(BATTERY, "40", "221004"),
        pid(ABSENT, "99", "221234"),
    ];
    let sent = Sent::default();
    let silence = Arc::new(AtomicU64::new(silence.as_millis() as u64));
    worker.handle(Job::OpenTransport {
        transport: Box::new(Doblo {
            silence: silence.clone(),
            header: String::new(),
            senders: false,
            asked_all: None,
            answer: Vec::new(),
            sent: sent.clone(),
        }),
        protocol_order: "7".into(),
    });
    assert!(worker.elm.can_29bit());
    sink.take();
    sent.lock().unwrap().clear();
    Car {
        worker,
        sink,
        sent,
        silence,
    }
}

/// The engine is silent for 400 ms.
fn scaled() -> Car {
    let mut car = car(Duration::from_millis(400));
    car.worker.silence.window = Duration::from_millis(440);
    car.worker.silence.again = Duration::from_millis(300);
    car
}

impl Car {
    fn measure(&mut self, pids: &[i32], custom: &[i32]) {
        self.worker.handle(Job::StartLive(pids.to_vec()));
        self.worker.handle(Job::StartCustomPoll(custom.to_vec()));
    }
    /// The loop as the worker thread runs it.
    fn run(&mut self, time: Duration) -> Vec<Value> {
        let end = Instant::now() + time;
        while Instant::now() < end {
            self.worker.run_due_timers();
            let next = self.worker.next_deadline().unwrap_or(end).min(end);
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        self.worker.send_waiting();
        Collect::live_rows(&self.sink.take())
    }
    fn sent_to(&self, header: &str) -> Vec<(Instant, String)> {
        let sent = self.sent.lock().unwrap();
        sent.iter()
            .filter(|(_, h, _)| h == header)
            .map(|(t, _, l)| (*t, l.clone()))
            .collect()
    }
}

fn of(rows: &[Value], key: i32) -> Vec<&Value> {
    rows.iter().filter(|r| r["pid"] == key).collect()
}

fn values(rows: &[Value], key: i32) -> usize {
    let empty = |r: &&&Value| r["text"].as_str().unwrap_or_default().is_empty();
    of(rows, key).iter().filter(empty).count()
}

const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// With the time measured on the real car.
#[test]
fn values_of_an_engine_that_is_silent_for_five_seconds_come_when_chosen_alone() {
    let mut car = car(ms(5200));
    // Chosen beside a standard value: a sentence instead of an empty line.
    car.measure(&[RPM], &[BOOST, OIL, BATTERY]);
    let rows = car.run(ms(400));
    assert!(values(&rows, RPM) > 3, "{rows:?}");
    assert!(values(&rows, BATTERY) > 3, "{rows:?}");
    for key in [BOOST, OIL] {
        assert_eq!(values(&rows, key), 0);
        let said = of(&rows, key);
        assert!(!said.is_empty());
        let reason = said[0]["reason"].as_str().unwrap().to_lowercase();
        assert!(reason.contains("standard"), "{reason}");
    }
    // Alone they come, as soon as the engine speaks again.
    car.measure(&[], &[BOOST, OIL]);
    let rows = car.run(ms(6500));
    assert!(values(&rows, BOOST) > 3, "{rows:?}");
    assert!(values(&rows, OIL) > 3);
}

#[test]
fn a_known_silent_unit_gets_one_question_and_is_then_left_alone() {
    let mut car = scaled();
    car.measure(&[], &[BOOST]);
    assert!(values(&car.run(ms(700)), BOOST) > 0);
    // The next request to all: a new look for fault codes.
    car.sent.lock().unwrap().clear();
    car.worker.watch.every = ms(900);
    let rows = car.run(ms(1900));
    let looks = car.sent_to("DB33F1");
    assert!(looks.len() >= 2, "{looks:?}");
    assert!(looks.iter().all(|(_, l)| l == "07"), "{looks:?}");
    let asked = car.sent_to("DA10F1");
    for (all, _) in &looks {
        let early = |(t, _): &&(Instant, String)| t > all && t.duration_since(*all) < ms(400);
        assert!(asked.iter().filter(early).count() <= 1, "{asked:?}");
    }
    // Nothing is shown for that one, every other brought a value.
    assert_eq!(values(&rows, BOOST), of(&rows, BOOST).len());
    assert!(values(&rows, BOOST) > 5);
}

#[test]
fn the_look_for_new_faults_comes_as_punctually_as_ever() {
    let mut car = scaled();
    car.measure(&[], &[BOOST]);
    car.run(ms(700));
    // Due in the middle of the silence, when nothing else is asked.
    car.worker.watch.every = ms(200);
    car.sent.lock().unwrap().clear();
    car.run(ms(1100));
    let looks = car.sent_to("DB33F1");
    assert!(looks.len() >= 4, "{looks:?}");
    for pair in looks.windows(2) {
        let gap = pair[1].0.duration_since(pair[0].0);
        assert!(gap < ms(290), "{gap:?}");
    }
}

#[test]
fn a_silent_unit_does_not_slow_the_standard_values() {
    let mut car = scaled();
    car.measure(&[RPM], &[BOOST, OIL]);
    car.run(ms(200));
    car.sent.lock().unwrap().clear();
    let rows = car.run(ms(1000));
    // It is asked now and then, not in every other round.
    let asked = car.sent_to("DA10F1").len();
    assert!((2..=10).contains(&asked), "{asked}");
    let standard = car.sent_to("DB33F1").len();
    assert!(standard > 3 * asked, "{standard} {asked}");
    assert!(!of(&rows, BOOST).is_empty());
    // Once it was heard alone, the sentence says so for certain.
    let unsure = of(&rows, BOOST)[0]["reason"].clone();
    car.measure(&[], &[BOOST]);
    car.run(ms(700));
    car.measure(&[RPM], &[BOOST]);
    let rows = car.run(ms(200));
    let said = of(&rows, BOOST);
    assert!(!said.is_empty());
    assert_ne!(said.last().unwrap()["reason"], unsure);
}

/// Other cars: exactly the questions of before, in the order of before.
#[test]
fn a_unit_that_answers_at_once_is_asked_as_always() {
    let mut car = car(Duration::ZERO);
    car.worker.watch.every = Duration::from_secs(3600);
    car.measure(&[RPM], &[BOOST, BATTERY]);
    for _ in 0..41 {
        car.worker.poll_tick();
    }
    let sent = car.sent.lock().unwrap().clone();
    let sent: Vec<&str> = sent.iter().map(|(_, _, l)| l.as_str()).collect();
    assert_eq!(sent[0], "07");
    let custom = |l: &&&str| l.starts_with("22");
    assert_eq!(sent.iter().filter(custom).count(), 2 * 20, "{sent:?}");
    let standard = |l: &&&str| l.starts_with("010C");
    assert_eq!(sent.iter().filter(standard).count(), 20, "{sent:?}");
    assert_eq!(sent.len(), 1 + 40 + 20);
    car.worker.send_waiting();
    let rows = Collect::live_rows(&car.sink.take());
    assert_eq!(values(&rows, BOOST), 20);
    assert!(
        rows.iter()
            .all(|r| r["reason"].as_str().unwrap_or_default().is_empty())
    );
}

/// It missed three questions for another reason, such as the ignition: that
/// must not leave it waiting for good.
#[test]
fn a_unit_wrongly_taken_for_silent_is_asked_as_always_again() {
    let mut car = car(ms(150));
    car.worker.silence.window = ms(700);
    // Silent for 150 ms: no answer at once, but one in the time after it.
    car.measure(&[], &[BOOST]);
    car.run(ms(400));
    assert!(car.worker.silence.silent());
    // From now on the engine answers at once.
    car.silence.store(0, Ordering::Relaxed);
    car.worker.watch.every = ms(300);
    car.run(ms(700));
    assert!(!car.worker.silence.silent());
    car.sent.lock().unwrap().clear();
    car.run(ms(600));
    let asked = car.sent_to("DA10F1").len();
    assert!(asked > 10, "{asked}");
}

/// Nobody at that address: read alone it says nothing about a silence.
#[test]
fn a_unit_that_is_not_there_is_no_silent_one() {
    let mut car = scaled();
    car.measure(&[], &[ABSENT, BATTERY]);
    let rows = car.run(ms(800));
    assert!(of(&rows, ABSENT).is_empty(), "{rows:?}");
    assert!(values(&rows, BATTERY) > 5);
    car.measure(&[RPM], &[ABSENT, BATTERY]);
    let rows = car.run(ms(200));
    assert!(of(&rows, ABSENT).is_empty(), "{rows:?}");
    // The next connection may be another car.
    assert!(car.worker.silence.known() > 0);
    car.worker.silence.forget();
    assert_eq!(car.worker.silence.known(), 0);
}
