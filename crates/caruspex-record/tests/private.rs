//! Whatever leaves the program goes through one of a few functions: a shared
//! recording, a problem report, the log window and its copy, a KKL report.
//! Cars, serial numbers and names made up with a fixed seed go through all of
//! them in every form the traffic has, and nothing of them may come out. A
//! failure names the round and not what was found: with the fixed seed the
//! round is enough to see it again.

mod common;

use caruspex_link::{HeaderFormat, split_messages};
use caruspex_record::{
    Known, LogView, RecordedDirection, RecordedEvent, Recording, Trace, VIN_KEEP, clean_shown,
    clean_text, mask_private, share_recording,
};

/// xorshift: the same numbers on every computer.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }

    fn of(&mut self, from: &str, count: usize) -> String {
        let from: Vec<char> = from.chars().collect();
        (0..count).map(|_| from[self.below(from.len())]).collect()
    }
}

const LETTERS: &str = "ABCDEFGHJKLMNPRSTUVWXYZ";
/// No 0: that is what a hidden character becomes.
const DIGITS: &str = "123456789";

fn vin(rng: &mut Rng) -> String {
    let maker = ["WVW", "WAU", "VF1", "ZFA", "1FA", "JTD", "KMH", "WBA"][rng.below(8)];
    let model = rng.of(LETTERS, 5);
    let check = rng.of(DIGITS, 1);
    let year = rng.of("ABCDEFGHJKLMNPRSTVWXY123456789", 1);
    let plant = rng.of(LETTERS, 1);
    format!("{maker}{model}{check}{year}{plant}{}", rng.of(DIGITS, 6))
}

fn hex(bytes: &[u8], space: &str) -> String {
    let all: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
    all.join(space)
}

/// The lines in which an adapter prints this answer.
fn lines(rng: &mut Rng, message: &[u8]) -> Vec<String> {
    let space = ["", " "][rng.below(2)];
    let can = |header: &str| {
        let head = |rest: String| match header {
            "" => rest,
            _ => format!("{header}{space}{rest}"),
        };
        let length = message.len();
        let mut out = vec![head(format!(
            "1{:X}{space}{:02X}{space}{}",
            length >> 8,
            length & 0xFF,
            hex(&message[..6], space)
        ))];
        for (n, part) in message[6..].chunks(7).enumerate() {
            let mut part = part.to_vec();
            part.resize(7, [0x00, 0x55, 0xAA][length % 3]);
            out.push(head(format!(
                "2{:X}{space}{}",
                (n + 1) % 16,
                hex(&part, space)
            )));
        }
        out
    };
    match rng.below(6) {
        0 => can("7E8"),
        1 => can("18DAF110"),
        // Headers off: the length, then numbered lines.
        2 => {
            let mut out = vec![format!("{:03X}", message.len())];
            out.push(format!("0:{space}{}", hex(&message[..6], space)));
            for (n, part) in message[6..].chunks(7).enumerate() {
                out.push(format!("{:X}:{space}{}", (n + 1) % 16, hex(part, space)));
            }
            out
        }
        // K-line, in one piece, with and without header and checksum.
        3 => vec![hex(message, space)],
        4 => vec![format!(
            "{:02X}{space}F1{space}10{space}{}{space}{:02X}",
            0x80 + message.len(),
            hex(message, space),
            rng.below(256)
        )],
        // The old form: four bytes to a line.
        _ if message.starts_with(&[0x49, 0x02]) => {
            let mut all = vec![0, 0, 0];
            all.extend_from_slice(&message[3..]);
            all.chunks(4)
                .enumerate()
                .map(|(n, part)| {
                    let number = u8::try_from(n + 1).unwrap();
                    let line = [&[0x49, 0x02, number], part].concat();
                    match message.len() % 2 {
                        0 => hex(&line, space),
                        _ => format!("486B10{}E1", hex(&line, "")),
                    }
                })
                .collect()
        }
        _ => vec![hex(message, space)],
    }
}

/// A request, its answer and what must not come out of it.
fn exchange(rng: &mut Rng, vin: &str) -> (String, Vec<String>, String) {
    let ident = |start: &[u8], text: &str| [start, text.as_bytes()].concat();
    let serial = rng.of(&format!("{LETTERS}{DIGITS}"), 14);
    let tail = vin[VIN_KEEP..].to_string();
    let (request, message, secret) = match rng.below(9) {
        0 => ("0902", ident(&[0x49, 0x02, 0x01], vin), tail),
        1 => ("22F190", ident(&[0x62, 0xF1, 0x90], vin), tail),
        2 => ("1A90", ident(&[0x5A, 0x90], vin), tail),
        3 => ("22F18C", ident(&[0x62, 0xF1, 0x8C], &serial), serial),
        4 => ("22F15A", ident(&[0x62, 0xF1, 0x5A], &serial), serial),
        5 => ("22F198", ident(&[0x62, 0xF1, 0x98], &serial), serial),
        6 => ("1A98", ident(&[0x5A, 0x98], &serial), serial),
        7 => ("090D", ident(&[0x49, 0x0D, 0x01], &serial), serial),
        // A truck: the announcement, then numbered frames.
        _ => {
            let mut bytes = format!("{vin}*").into_bytes();
            bytes.resize(21, 0xFF);
            let mut out = vec!["18ECFF0020120003FFECFE00".to_string()];
            for (n, part) in bytes.chunks(7).enumerate() {
                out.push(format!("18EBFF00{:02X}{}", n + 1, hex(part, "")));
            }
            return ("00FEEC".to_string(), out, tail);
        }
    };
    let lines = lines(rng, &message);
    (request.to_string(), lines, secret)
}

/// Whether three characters in a row of `secret` stand in the lines, as text
/// or as bytes, within one line or over the frames of a message. Hex digits
/// are bytes and not text: "55 4D" has nothing to do with a serial number
/// that ends in 554. What the start of the VIN has too may stay.
fn leak(lines: &[String], secret: &str, vin: &str) -> Option<String> {
    let mut seen: Vec<Vec<u8>> = Vec::new();
    for line in lines {
        let plain: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        for start in 0..2 {
            let bytes = plain.as_bytes().get(start..).unwrap_or_default();
            seen.push(
                bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .filter_map(|p| u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok())
                    .collect(),
            );
        }
        let hex = |word: &&str| {
            let mut signs = word.bytes().filter(u8::is_ascii_alphanumeric);
            signs.all(|b| b.is_ascii_hexdigit())
        };
        let words = line.split_whitespace().filter(|word| !hex(word));
        seen.extend(words.map(|word| word.as_bytes().to_vec()));
    }
    for format in [
        HeaderFormat::None,
        HeaderFormat::Can11,
        HeaderFormat::Can29,
        HeaderFormat::KLine,
        HeaderFormat::J1850,
    ] {
        let messages = split_messages(lines, format);
        seen.extend(messages.into_iter().map(|m| m.bytes));
    }
    secret
        .as_bytes()
        .windows(3)
        .filter(|part| !vin.as_bytes()[..VIN_KEEP].windows(3).any(|w| w == *part))
        .find(|part| seen.iter().any(|s| s.windows(3).any(|w| w == *part)))
        .map(|part| String::from_utf8_lossy(part).into_owned())
}

#[test]
fn the_check_itself_finds_what_is_there() {
    let mut rng = Rng(24);
    for _ in 0..500 {
        let vin = vin(&mut rng);
        let (request, lines, secret) = exchange(&mut rng, &vin);
        assert!(leak(&lines, &secret, &vin).is_some(), "{request} {lines:?}");
    }
}

#[test]
fn nothing_private_is_in_a_shared_recording() {
    let _lang = common::german();
    let mut rng = Rng(20_261_228);
    for round in 0..1500 {
        let vin = vin(&mut rng);
        let mut events = Vec::new();
        let mut secrets = Vec::new();
        let mut t = 0.0;
        let mut event = |direction, data: &[u8]| {
            t += 0.05;
            events.push(RecordedEvent {
                t,
                direction,
                data: data.to_vec(),
            });
        };
        for _ in 0..=rng.below(3) {
            event(RecordedDirection::Tx, b"010C\r");
            event(RecordedDirection::Rx, b"410C1AF8\r\r>");
            let (request, lines, secret) = exchange(&mut rng, &vin);
            event(RecordedDirection::Tx, format!("{request}\r").as_bytes());
            // The answer comes in pieces, cut anywhere.
            let answer = format!("{}\r\r>", lines.join("\r")).into_bytes();
            let cut = rng.below(answer.len());
            event(RecordedDirection::Rx, &answer[..cut]);
            event(RecordedDirection::Rx, &answer[cut..]);
            secrets.push(secret);
        }
        event(RecordedDirection::Note, format!("VIN {vin}").as_bytes());
        let recording = Recording {
            version: 1,
            events,
            ..Recording::default()
        };
        let shared = share_recording(&recording, &[]);
        let after = caruspex_record::parse_recording(&shared.file).unwrap();
        assert_eq!(after.events.len(), recording.events.len());
        let all: Vec<u8> = after.events.iter().flat_map(|e| e.data.clone()).collect();
        // Answer by answer, as the program would read it.
        for answer in String::from_utf8_lossy(&all).split('>') {
            let lines: Vec<String> = answer.split('\r').map(str::to_string).collect();
            for secret in &secrets {
                let found = leak(&lines, secret, &vin).is_some();
                assert!(!found, "round {round}: something is left in {lines:?}");
            }
        }
        assert!(String::from_utf8_lossy(&all).contains("410C1AF8"));
    }
}

#[test]
fn nothing_private_is_in_a_report_or_in_the_log_window() {
    let _lang = common::german();
    let mut rng = Rng(485);
    let mut window = LogView::default();
    for round in 0..1500 {
        let vin = vin(&mut rng);
        let name = format!("{} OBD", rng.of("abcdefghiklmnoprstuvwxyz", 7));
        let known = Known {
            vins: &[&vin],
            names: &[&name],
            ..Known::default()
        };
        let mut trace = Trace::new();
        let (request, lines, secret) = exchange(&mut rng, &vin);
        let raw = format!("  > {request}   ->   {} | ", lines.join(" | "));
        trace.push("  > 010C   ->   410C1AF8 | ");
        trace.log(1, &format!("{name}: {vin} does not answer"));
        trace.step(2, &format!("open {name}"));
        // Also as a round that comes again, whole and broken off.
        for _ in 0..rng.below(5) {
            trace.push(&raw);
            trace.push("  > 03   ->   NO DATA | ");
        }
        trace.push(&raw);
        trace.push(&format!("  > ATI   ->   {name} | "));
        let mut out = trace.clean(&known);
        out.extend(trace.history(&known));
        out.push(window.line(&raw));
        let greeting = window.line(&format!("Verbinde mit {name} ..."));
        out.push(clean_shown(&format!("12:34:56  {greeting}"), &known));
        for line in &out {
            let parts: Vec<String> = line.split(['|', '>']).map(str::to_string).collect();
            let found = leak(&parts, &secret, &vin).is_some();
            assert!(!found, "round {round}: something is left in {line}");
            assert!(!line.contains(&name), "round {round}: {line}");
        }
        assert!(out[0].contains("410C1AF8"), "{}", out[0]);
    }
}

#[test]
fn nothing_private_is_left_in_a_text() {
    let mut rng = Rng(1886);
    for round in 0..3000 {
        let vin = vin(&mut rng);
        let tail = &vin[VIN_KEEP..];
        let space = ["", " "][rng.below(2)];
        let written = match rng.below(5) {
            0 => vin.clone(),
            1 => vin.to_ascii_lowercase(),
            2 => format!("x{vin}"),
            3 => format!("{vin}{}", rng.of(LETTERS, 2)),
            _ => hex(vin.as_bytes(), space),
        };
        let text = format!("Unit 17: {written}, {}", rng.of("abc 123", 9));
        for clean in [
            clean_text(&text, &Known::default()),
            mask_private(&text),
            LogView::default().line(&text),
        ] {
            let lines = std::slice::from_ref(&clean);
            let found = [tail.to_string(), tail.to_ascii_lowercase()]
                .iter()
                .any(|tail| leak(lines, tail, &vin).is_some());
            assert!(!found, "round {round}: something is left in {clean}");
        }
    }
}
