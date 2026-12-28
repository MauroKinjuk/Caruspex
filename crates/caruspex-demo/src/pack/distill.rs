//! Distill a recorded ELM327 dialogue into a vehicle pack.

use std::collections::{BTreeMap, BTreeSet};

/// One recorded direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DistillDir {
    Tx,
    Rx,
    Note,
}

#[derive(Clone, Debug)]
pub struct DistillEvent {
    pub t: f64,
    pub dir: DistillDir,
    pub data: Vec<u8>,
}

/// Options of the distiller.
#[derive(Clone, Debug, Default)]
pub struct DistillOptions {
    /// Keep the VIN of the recording in the pack. By default the VIN is
    /// anonymized, because packs are meant to be shared: the first 11
    /// characters stay, the last six get an anonymous serial, and the check
    /// digit (position 9) is calculated again.
    pub include_vin: bool,
    /// The recording file as it is on disk. Every replacement is checked
    /// against it, so that no replacement already occurs in the input.
    pub source_text: String,
    /// The connection name from the recording header (port, Bluetooth or
    /// network address). It is not written to the pack, but if its text
    /// shows up in an answer it is replaced.
    pub transport: String,
    /// Lines of the recording that could not be read.
    pub skipped_lines: i32,
    /// The recording ends with an incomplete line.
    pub truncated: bool,
}

const VIN_CHARS: &[u8] = b"0123456789ABCDEFGHJKLMNPRSTUVWXYZ";

fn vin_value(c: u8) -> Option<u32> {
    Some(match c {
        b'0'..=b'9' => u32::from(c - b'0'),
        b'A' | b'J' => 1,
        b'B' | b'K' | b'S' => 2,
        b'C' | b'L' | b'T' => 3,
        b'D' | b'M' | b'U' => 4,
        b'E' | b'N' | b'V' => 5,
        b'F' | b'W' => 6,
        b'G' | b'P' | b'X' => 7,
        b'H' | b'Y' => 8,
        b'R' | b'Z' => 9,
        _ => return None,
    })
}

/// ISO 3779 check digit of a 17 character VIN.
fn vin_check_digit(vin: &[u8]) -> Option<u8> {
    const WEIGHTS: [u32; 17] = [8, 7, 6, 5, 4, 3, 2, 10, 0, 9, 8, 7, 6, 5, 4, 3, 2];
    if vin.len() != 17 {
        return None;
    }
    let mut sum = 0;
    for (c, w) in vin.iter().zip(WEIGHTS) {
        sum += vin_value(*c)? * w;
    }
    let rest = sum % 11;
    Some(if rest == 10 { b'X' } else { b'0' + rest as u8 })
}

fn vin_char(b: u8) -> bool {
    (b.is_ascii_uppercase() && !matches!(b, b'I' | b'O' | b'Q')) || b.is_ascii_digit()
}

/// Looks like a VIN: 17 VIN characters with letters and digits.
fn plausible_vin(bytes: &[u8]) -> bool {
    bytes.len() == 17
        && bytes.iter().all(|&b| vin_char(b))
        && bytes.iter().any(u8::is_ascii_digit)
        && bytes.iter().any(u8::is_ascii_uppercase)
}

/// The VIN with the given serial in positions 12 to 17. When the original
/// VIN has a valid ISO 3779 check digit, position 9 is recalculated; for
/// European VINs without a check digit (such as WVWZZZ...), position 9
/// stays as it was. Make, model, year and plant stay.
fn vin_with_serial(vin: &[u8], serial: &[u8]) -> Option<Vec<u8>> {
    if vin.len() != 17 || serial.len() != 6 {
        return None;
    }
    let had_valid_check = vin_check_digit(vin) == Some(vin[8]);
    let mut out = vin.to_vec();
    out[11..17].copy_from_slice(serial);
    if had_valid_check {
        out[8] = vin_check_digit(&out)?;
    }
    Some(out)
}

fn compact(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase()
}

fn hex_only(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_hexdigit())
}

fn protocol_digit(text: &str) -> Option<String> {
    let digit = text.trim().trim_start_matches(['A', 'a']).chars().next()?;
    if digit.is_ascii_digit() && digit != '0' {
        Some(digit.to_string())
    } else {
        None
    }
}

fn lines_of(text: &str) -> Vec<String> {
    text.split(['\r', '\n'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != ">")
        .collect()
}

fn hex_bytes_of(text: &str) -> Option<Vec<u8>> {
    if !hex_only(text) || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16))
        .collect::<Result<Vec<u8>, _>>()
        .ok()
}

fn is_legacy(protocol: &str) -> bool {
    matches!(protocol, "1" | "2" | "3" | "4" | "5")
}

fn is_can29(protocol: &str) -> bool {
    matches!(protocol, "7" | "9")
}

fn hex_text(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

/// What a printed answer line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Frame {
    /// A complete answer in one line.
    Single,
    /// First frame of an ISO-TP answer, with the announced length.
    First(usize),
    /// Consecutive ISO-TP frame, or a numbered line without headers.
    Next(u8),
    /// The length line of a multi-frame answer without headers.
    Length(usize),
    /// Flow control, ignored.
    Flow,
}

/// One printed answer line.
#[derive(Clone, Debug)]
struct AnswerLine {
    /// The line as printed, trimmed.
    raw: String,
    source: String,
    frame: Frame,
    bytes: Vec<u8>,
}

fn parse_answer_line(line: &str, protocol: &str, headers: bool) -> Option<AnswerLine> {
    let upper = line.trim().to_ascii_uppercase();
    if !headers {
        // Multi-frame answers without headers: "014" gives the length, and
        // "0:4902..." the numbered parts.
        if let Some((index, rest)) = upper.split_once(':')
            && index.len() == 1
            && let Ok(seq) = u8::from_str_radix(index, 16)
        {
            return Some(AnswerLine {
                raw: upper.clone(),
                source: String::new(),
                frame: Frame::Next(seq),
                bytes: hex_bytes_of(&compact(rest))?,
            });
        }
        let text = compact(&upper);
        if text.len() == 3 && hex_only(&text) {
            let len = usize::from_str_radix(&text, 16).ok()?;
            return Some(AnswerLine {
                raw: upper.clone(),
                source: String::new(),
                frame: Frame::Length(len),
                bytes: Vec::new(),
            });
        }
        return Some(AnswerLine {
            raw: upper.clone(),
            source: String::new(),
            frame: Frame::Single,
            bytes: hex_bytes_of(&text)?,
        });
    }
    let text = compact(&upper);
    if is_legacy(protocol) {
        // Three header bytes, data, checksum.
        let bytes = hex_bytes_of(&text)?;
        if bytes.len() < 5 {
            return None;
        }
        let mut data = bytes[3..].to_vec();
        data.pop();
        return Some(AnswerLine {
            raw: upper.clone(),
            source: format!("{:02X}", bytes[2]),
            frame: Frame::Single,
            bytes: data,
        });
    }
    let id_len = if is_can29(protocol) { 8 } else { 3 };
    if text.len() <= id_len {
        return None;
    }
    let source = text[..id_len].to_string();
    if !hex_only(&source) {
        return None;
    }
    let frame = hex_bytes_of(&text[id_len..])?;
    let pci = *frame.first()?;
    let (kind, bytes) = match pci >> 4 {
        0 => {
            let len = (pci & 0x0F) as usize;
            if len == 0 || frame.len() < 1 + len {
                return None;
            }
            (Frame::Single, frame[1..1 + len].to_vec())
        }
        1 => {
            let low = *frame.get(1)?;
            let len = (((pci & 0x0F) as usize) << 8) | low as usize;
            (Frame::First(len), frame.get(2..)?.to_vec())
        }
        2 => (Frame::Next(pci & 0x0F), frame[1..].to_vec()),
        3 => (Frame::Flow, Vec::new()),
        _ => return None,
    };
    Some(AnswerLine {
        raw: upper.clone(),
        source,
        frame: kind,
        bytes,
    })
}

/// One reassembled answer of one sender.
#[derive(Clone, Debug)]
struct Answer {
    source: String,
    bytes: Vec<u8>,
    /// The printed lines, when the answer came in several messages.
    lines: Vec<String>,
}

#[derive(Default)]
struct Notes {
    incomplete: usize,
    repeated: usize,
}

/// Reassembles ISO-TP answers (CAN) of one exchange.
fn can_answers(lines: &[AnswerLine], notes: &mut Notes) -> Vec<Answer> {
    struct Open {
        source: String,
        len: usize,
        bytes: Vec<u8>,
        lines: Vec<String>,
        next: u8,
        numbered: bool,
    }
    let mut out = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    let mut pending_length: Option<usize> = None;
    let finish = |o: Open, out: &mut Vec<Answer>, notes: &mut Notes| {
        if o.bytes.len() < o.len {
            notes.incomplete += 1;
            return;
        }
        let mut bytes = o.bytes;
        bytes.truncate(o.len);
        out.push(Answer {
            source: o.source,
            bytes,
            lines: o.lines,
        });
    };
    for line in lines {
        match line.frame {
            Frame::Flow => {}
            Frame::Length(len) => {
                if let Some(o) = open.pop() {
                    finish(o, &mut out, notes);
                }
                pending_length = Some(len);
            }
            Frame::Single => out.push(Answer {
                source: line.source.clone(),
                bytes: line.bytes.clone(),
                lines: Vec::new(),
            }),
            Frame::First(len) => {
                if let Some(i) = open.iter().position(|o| o.source == line.source) {
                    let o = open.remove(i);
                    finish(o, &mut out, notes);
                }
                open.push(Open {
                    source: line.source.clone(),
                    len,
                    bytes: line.bytes.clone(),
                    lines: vec![line.raw.clone()],
                    next: 1,
                    numbered: false,
                });
            }
            Frame::Next(seq) => {
                let numbered = (line.source.is_empty() && pending_length.is_some())
                    || open.iter().any(|o| o.source == line.source && o.numbered);
                if numbered && seq == 0 && !open.iter().any(|o| o.source.is_empty()) {
                    // "0:" starts the numbered parts after the length line.
                    let len = pending_length.take().unwrap_or(usize::MAX);
                    open.push(Open {
                        source: String::new(),
                        len,
                        bytes: line.bytes.clone(),
                        lines: vec![line.raw.clone()],
                        next: 1,
                        numbered: true,
                    });
                    continue;
                }
                let Some(o) = open.iter_mut().rev().find(|o| o.source == line.source) else {
                    notes.incomplete += 1;
                    continue;
                };
                if seq == o.next & 0x0F {
                    o.bytes.extend_from_slice(&line.bytes);
                    o.lines.push(line.raw.clone());
                    o.next = o.next.wrapping_add(1);
                } else if seq == o.next.wrapping_sub(1) & 0x0F {
                    // The same part again.
                    notes.repeated += 1;
                } else {
                    // A part is missing: the answer is incomplete.
                    let i = open.iter().position(|x| x.source == line.source);
                    if let Some(i) = i {
                        open.remove(i);
                    }
                    notes.incomplete += 1;
                }
            }
        }
    }
    for o in open {
        finish(o, &mut out, notes);
    }
    out
}

/// Legacy (J1850, K-line) answers of one exchange. Mode 09 messages of one
/// sender are joined in the order of their sequence byte; several messages
/// of the code modes stay as printed lines.
fn legacy_answers(lines: &[AnswerLine], headers: bool, notes: &mut Notes) -> Vec<Answer> {
    let parsed: Vec<&AnswerLine> = lines.iter().filter(|l| !l.bytes.is_empty()).collect();
    let mut out: Vec<Answer> = Vec::new();
    let mut used = vec![false; parsed.len()];
    let is_mode09 = |b: &[u8]| b.len() >= 3 && b[0] == 0x49;
    let is_codes = |b: &[u8]| !b.is_empty() && matches!(b[0], 0x43 | 0x47 | 0x4A);
    for (i, line) in parsed.iter().enumerate() {
        if used[i] {
            continue;
        }
        if is_mode09(&line.bytes) {
            // Collect the segments of this answer: same sender, same info
            // type, sequence going up.
            let pid = line.bytes[1];
            let mut segments: Vec<&AnswerLine> = vec![line];
            used[i] = true;
            let mut last_seq = line.bytes[2];
            for (j, other) in parsed.iter().enumerate().skip(i + 1) {
                if used[j] || !is_mode09(&other.bytes) || other.bytes[1] != pid {
                    continue;
                }
                if headers && other.source != line.source {
                    continue;
                }
                if other.bytes[2] <= last_seq {
                    if headers {
                        continue;
                    }
                    break;
                }
                last_seq = other.bytes[2];
                segments.push(other);
                used[j] = true;
            }
            if segments.len() == 1 && line.bytes.len() <= 7 && last_seq > 1 {
                // A lone later segment without its first one.
                notes.incomplete += 1;
            }
            let mut data = Vec::new();
            for s in &segments {
                data.extend_from_slice(&s.bytes[3..]);
            }
            let mut bytes = vec![0x49, pid, segments[0].bytes[2]];
            if pid == 0x02 && data.len() >= 3 && data[..3] == [0, 0, 0] {
                bytes.extend_from_slice(&data[3..]);
            } else {
                bytes.extend_from_slice(&data);
            }
            let lines = if segments.len() > 1 {
                segments.iter().map(|s| s.raw.clone()).collect()
            } else {
                Vec::new()
            };
            out.push(Answer {
                source: line.source.clone(),
                bytes,
                lines,
            });
            continue;
        }
        if is_codes(&line.bytes) {
            let sid = line.bytes[0];
            let mut group: Vec<&AnswerLine> = vec![line];
            used[i] = true;
            for (j, other) in parsed.iter().enumerate().skip(i + 1) {
                if used[j] || other.bytes.first() != Some(&sid) {
                    continue;
                }
                if headers && other.source != line.source {
                    continue;
                }
                group.push(other);
                used[j] = true;
            }
            let mut bytes = vec![sid];
            for g in &group {
                bytes.extend_from_slice(&g.bytes[1..]);
            }
            let lines = if group.len() > 1 {
                group.iter().map(|g| g.raw.clone()).collect()
            } else {
                Vec::new()
            };
            out.push(Answer {
                source: line.source.clone(),
                bytes,
                lines,
            });
            continue;
        }
        used[i] = true;
        out.push(Answer {
            source: line.source.clone(),
            bytes: line.bytes.clone(),
            lines: Vec::new(),
        });
    }
    out
}

/// One request and the answer lines that followed it.
struct Exchange {
    command: String,
    header: String,
    headers_on: bool,
    lines: Vec<String>,
}

/// Pairs requests with their answers and follows the header settings.
fn exchanges(events: &[DistillEvent]) -> (Vec<Exchange>, Option<String>) {
    let mut header = String::new();
    let mut headers_on = false;
    let mut protocol = None;
    let mut pending: Option<String> = None;
    let mut out: Vec<Exchange> = Vec::new();
    // The exchange that still receives answer lines, until the next request.
    let mut open: Option<usize> = None;
    for event in events {
        match event.dir {
            DistillDir::Tx => {
                let cmd = compact(&String::from_utf8_lossy(&event.data));
                open = None;
                if cmd.is_empty() {
                    continue;
                }
                pending = Some(cmd);
            }
            DistillDir::Rx => {
                let text = String::from_utf8_lossy(&event.data);
                let Some(cmd) = pending.clone() else {
                    if let Some(index) = open {
                        out[index].lines.extend(lines_of(&text));
                    }
                    continue;
                };
                let mut lines = lines_of(&text);
                if lines.first().is_some_and(|first| compact(first) == cmd) {
                    lines.remove(0);
                    if lines.is_empty() && !text.contains('>') {
                        // Only the echo so far; the answer follows.
                        continue;
                    }
                }
                if let Some(rest) = cmd.strip_prefix("ATSH") {
                    header = rest.to_string();
                }
                if let Some(rest) = cmd.strip_prefix("ATH") {
                    headers_on = rest == "1";
                }
                if cmd == "ATD" || cmd == "ATZ" || cmd == "ATWS" {
                    headers_on = false;
                    header.clear();
                }
                if let Some(rest) = cmd
                    .strip_prefix("ATSP")
                    .or_else(|| cmd.strip_prefix("ATTP"))
                    && let Some(digit) = protocol_digit(rest)
                {
                    protocol = Some(digit);
                }
                pending = None;
                if cmd.starts_with("AT") || cmd.starts_with("ST") {
                    continue;
                }
                out.push(Exchange {
                    command: cmd,
                    header: header.clone(),
                    headers_on,
                    lines,
                });
                open = Some(out.len() - 1);
            }
            DistillDir::Note => {}
        }
    }
    (out, protocol)
}

/// A stored reply: payload bytes, or the lines as the car printed them.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Stored {
    Bytes(Vec<u8>),
    Lines(Vec<String>),
}

#[derive(Default)]
struct UnitOut {
    supported: BTreeSet<u8>,
    values: BTreeMap<u8, Vec<Vec<u8>>>,
    requests: Vec<(String, String, Stored)>,
    vin: Option<String>,
}

/// Data bytes of a mode 01 PID (SAE J1979), for splitting answers to
/// requests that ask for several PIDs at once.
fn mode01_length(pid: u8) -> Option<usize> {
    Some(match pid {
        0x01 | 0x41 => 4,
        0x04 | 0x05 | 0x06 | 0x07 | 0x08 | 0x09 | 0x0A | 0x0B | 0x0D | 0x0E | 0x0F | 0x11
        | 0x12 | 0x13 | 0x1C | 0x1D | 0x1E | 0x2C | 0x2D | 0x2E | 0x2F | 0x30 | 0x33 | 0x45
        | 0x46 | 0x47 | 0x48 | 0x49 | 0x4A | 0x4B | 0x4C | 0x51 | 0x52 | 0x5A | 0x5B | 0x5C
        | 0x5F | 0x61 | 0x62 => 1,
        0x02 | 0x03 | 0x0C | 0x10 | 0x1F | 0x21 | 0x22 | 0x23 | 0x31 | 0x32 | 0x3C | 0x3D
        | 0x3E | 0x3F | 0x42 | 0x43 | 0x44 | 0x4D | 0x4E | 0x53 | 0x54 | 0x55 | 0x56 | 0x57
        | 0x58 | 0x59 | 0x5D | 0x5E | 0x63 | 0x65 => 2,
        0x00 | 0x20 | 0x40 | 0x60 | 0x80 | 0xA0 | 0xC0 => 4,
        0x24..=0x2B | 0x34..=0x3B | 0x4F | 0x50 | 0xA6 => 4,
        0x64 | 0x66 => 5,
        _ => return None,
    })
}

/// Builds a pack JSON from recorded events.
pub fn distill(
    protocol_id: &str,
    events: &[DistillEvent],
    options: DistillOptions,
) -> Result<(String, String), String> {
    let (exchanges, from_commands) = exchanges(events);
    let protocol = from_commands
        .or_else(|| protocol_digit(protocol_id))
        .ok_or_else(|| {
            "the recording does not say which protocol was used (no protocol id and no ATSP)"
                .to_string()
        })?;
    let legacy = is_legacy(&protocol);

    let mut units: BTreeMap<String, UnitOut> = BTreeMap::new();
    let mut seen = 0usize;
    let mut notes = Notes::default();
    let mut skipped_pids: BTreeSet<String> = BTreeSet::new();
    // Payloads of every answer, for finding identifiers.
    let mut payloads: Vec<(String, Vec<u8>)> = Vec::new();
    for exchange in &exchanges {
        let cmd = &exchange.command;
        if !hex_only(cmd) || !cmd.len().is_multiple_of(2) {
            continue;
        }
        let parsed: Vec<AnswerLine> = exchange
            .lines
            .iter()
            .filter_map(|l| parse_answer_line(l, &protocol, exchange.headers_on))
            .collect();
        let mut answers = if legacy {
            legacy_answers(&parsed, exchange.headers_on, &mut notes)
        } else {
            can_answers(&parsed, &mut notes)
        };
        if answers.is_empty() {
            continue;
        }
        seen += 1;
        if !exchange.headers_on {
            // Without headers the senders are not printed. Several answers
            // in one exchange come from several units, in a fixed order.
            for (index, answer) in answers.iter_mut().enumerate() {
                answer.source = format!("#{index}");
            }
        }
        for answer in answers {
            let Answer {
                source,
                bytes,
                lines,
            } = answer;
            if bytes.is_empty() {
                continue;
            }
            payloads.push((cmd.clone(), bytes.clone()));
            let unit = units.entry(source).or_default();
            if cmd.starts_with("01") && cmd.len() >= 4 {
                let pids: Vec<u8> = (2..cmd.len())
                    .step_by(2)
                    .filter_map(|i| u8::from_str_radix(&cmd[i..i + 2], 16).ok())
                    .collect();
                // 41, then PID and data for each PID; a unit answers with one
                // 41, and some cars repeat the 41 before every PID.
                if bytes[0] != 0x41 {
                    continue;
                }
                let mut rest = &bytes[1..];
                let mut assigned: BTreeSet<u8> = BTreeSet::new();
                while !rest.is_empty() {
                    if rest[0] == 0x41 && rest.len() >= 2 && pids.contains(&rest[1]) {
                        rest = &rest[1..];
                    }
                    let pid = rest[0];
                    if !pids.contains(&pid) {
                        break;
                    }
                    rest = &rest[1..];
                    if pid.is_multiple_of(0x20) {
                        if rest.len() < 4 {
                            break;
                        }
                        let mask = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]);
                        for bit in 0..31 {
                            if mask & (1 << (31 - bit)) != 0 {
                                unit.supported.insert(pid.wrapping_add(bit as u8 + 1));
                            }
                        }
                        assigned.insert(pid);
                        rest = &rest[4..];
                        continue;
                    }
                    let left = pids
                        .iter()
                        .filter(|p| !assigned.contains(*p) && !p.is_multiple_of(0x20))
                        .count();
                    match mode01_length(pid) {
                        Some(len) if rest.len() >= len => {
                            unit.values
                                .entry(pid)
                                .or_default()
                                .push(rest[..len].to_vec());
                            unit.supported.insert(pid);
                            assigned.insert(pid);
                            rest = &rest[len..];
                        }
                        Some(_) if left <= 1 || pids.len() == 1 => {
                            // Shorter than the table says: keep what is there.
                            if !rest.is_empty() {
                                unit.values.entry(pid).or_default().push(rest.to_vec());
                                unit.supported.insert(pid);
                            }
                            assigned.insert(pid);
                            break;
                        }
                        None if left <= 1 || pids.len() == 1 => {
                            unit.values.entry(pid).or_default().push(rest.to_vec());
                            unit.supported.insert(pid);
                            assigned.insert(pid);
                            break;
                        }
                        _ => {
                            // Unknown length or short answer in a multi-PID
                            // answer: the rest cannot be split safely.
                            for p in pids.iter().filter(|p| !assigned.contains(*p)) {
                                skipped_pids.insert(format!("{p:02X}"));
                            }
                            break;
                        }
                    }
                }
                continue;
            }
            if cmd == "0902"
                && let Some(vin) = vin_from_mode09(&bytes)
            {
                unit.vin = Some(vin);
            }
            // Keep the answer as a request too, so the pack answers 0902
            // the way the car did.
            if !cmd.starts_with("01") {
                // Legacy answers of several messages are kept as the car
                // printed them; CAN answers are stored reassembled, and the
                // demo car frames them again.
                let stored = if legacy && lines.len() > 1 {
                    Stored::Lines(lines)
                } else {
                    Stored::Bytes(bytes)
                };
                unit.requests
                    .push((exchange.header.clone(), cmd.clone(), stored));
            }
        }
    }

    // Every VIN: from 0902, and from the other answers that carry one.
    let mut vins: Vec<Vec<u8>> = Vec::new();
    let add_vin = |v: Vec<u8>, vins: &mut Vec<Vec<u8>>| {
        if plausible_vin(&v) && !vins.contains(&v) {
            vins.push(v);
        }
    };
    for unit in units.values() {
        if let Some(v) = &unit.vin {
            add_vin(v.as_bytes().to_vec(), &mut vins);
        }
    }
    for (cmd, bytes) in &payloads {
        if let Some(data) = vin_answer_data(bytes) {
            for window in data.windows(17) {
                add_vin(window.to_vec(), &mut vins);
            }
        }
        let _ = cmd;
    }
    // VIN-shaped text anywhere in an answer, including European VINs that
    // do not use the ISO 3779 check digit (such as WVWZZZ...).
    for (_, bytes) in &payloads {
        let kept_reply = matches!(classify_id_reply(bytes), Some((false, _, _)));
        // Skip the service and DID header bytes so a printable DID byte such
        // as 0x34 ('4') in 62 12 34 is not glued to the front of a VIN.
        let scan_slice = if bytes.first() == Some(&0x62) && bytes.len() > 3 {
            &bytes[3..]
        } else if matches!(bytes.first(), Some(0x49 | 0x5A | 0x61)) && bytes.len() > 2 {
            &bytes[2..]
        } else {
            bytes.as_slice()
        };
        for run in ascii_runs(scan_slice, 17) {
            for start in 0..=run.len() - 17 {
                if looks_like_vin_in_run(run, start, kept_reply) {
                    add_vin(run[start..start + 17].to_vec(), &mut vins);
                }
            }
        }
    }

    let recorded_vin = vins.first().cloned();
    let mut ids = Identifiers::default();
    collect_identifiers(&payloads, &mut ids);

    if units.is_empty() {
        return Err("the recording contains no answered OBD request".to_string());
    }
    // Privacy: replace every identifying value in the pack.
    let mut corpus = options.source_text.clone();
    if corpus.is_empty() {
        for e in events {
            corpus.push_str(&String::from_utf8_lossy(&e.data));
            corpus.push('\n');
        }
    }
    let notes_text: Vec<String> = events
        .iter()
        .filter(|e| e.dir == DistillDir::Note)
        .map(|e| String::from_utf8_lossy(&e.data).trim().to_string())
        .collect();
    let (json, report) = anonymize(
        &protocol,
        &recorded_vin,
        &mut units,
        &corpus,
        &vins,
        &ids,
        &options,
        &notes_text,
    )?;

    let values: usize = units.values().map(|u| u.values.len()).sum();
    let requests: usize = units.values().map(|u| u.requests.len()).sum();
    let mut summary = format!(
        "protocol {protocol}, vin {}, {values} mode 01 values, {requests} other requests, {seen} answers seen",
        match (&recorded_vin, options.include_vin) {
            (None, _) => "none",
            (Some(_), true) => "present",
            (Some(_), false) => "anonymized",
        }
    );
    if notes.incomplete > 0 {
        summary.push_str(&format!(
            "\n{} incomplete multi-frame answer(s) left out",
            notes.incomplete
        ));
    }
    if notes.repeated > 0 {
        summary.push_str(&format!("\n{} repeated frame(s) ignored", notes.repeated));
    }
    if !skipped_pids.is_empty() {
        summary.push_str(&format!(
            "\nmode 01 PIDs not split from a multi-PID answer: {}",
            skipped_pids.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    if options.skipped_lines > 0 {
        summary.push_str(&format!(
            "\nwarning: {} line(s) of the recording could not be read and were skipped",
            options.skipped_lines
        ));
    }
    if options.truncated {
        summary.push_str("\nwarning: the recording ends with an incomplete line");
    }
    summary.push_str(&report);
    super::VehiclePack::from_json(&json)
        .map_err(|e| format!("distilled pack does not load: {e}"))?;
    Ok((json, summary))
}

fn stored_json(s: &Stored) -> String {
    match s {
        Stored::Bytes(b) => format!("{{ \"bytes\": \"{}\" }}", hex_text(b)),
        Stored::Lines(lines) => {
            let items = lines
                .iter()
                .map(|l| format!("\"{}\"", l.replace('\\', "\\\\").replace('"', "\\\"")))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{{ \"lines\": [{items}] }}")
        }
    }
}

/// VIN in a mode 09 info type 02 answer.
fn vin_from_mode09(bytes: &[u8]) -> Option<String> {
    if !bytes.starts_with(&[0x49, 0x02]) {
        return None;
    }
    let text: Vec<u8> = bytes
        .iter()
        .copied()
        .filter(|b| b.is_ascii_alphanumeric())
        .collect();
    if text.len() >= 17 {
        Some(String::from_utf8_lossy(&text[text.len() - 17..]).into_owned())
    } else {
        None
    }
}

/// The data of an answer that carries a VIN: 09 02, 22 F1 90, 22 F8 02,
/// 1A 90, 1A 88.
fn vin_answer_data(bytes: &[u8]) -> Option<&[u8]> {
    if bytes.starts_with(&[0x49, 0x02]) {
        Some(&bytes[2..])
    } else if bytes.starts_with(&[0x62, 0xF1, 0x90]) || bytes.starts_with(&[0x62, 0xF8, 0x02]) {
        Some(&bytes[3..])
    } else if bytes.starts_with(&[0x5A, 0x90]) || bytes.starts_with(&[0x5A, 0x88]) {
        Some(&bytes[2..])
    } else {
        None
    }
}

/// Runs of printable ASCII in a payload.
fn ascii_runs(bytes: &[u8], min: usize) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = None;
    for i in 0..=bytes.len() {
        let printable = i < bytes.len() && (0x20..0x7F).contains(&bytes[i]);
        match (printable, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if i - s >= min {
                    out.push(&bytes[s..i]);
                }
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// Identifiers found in the answers, by kind.
#[derive(Default)]
struct Identifiers {
    /// Unique identifiers of this vehicle or of the workshop: (kind, bytes).
    private: Vec<(String, Vec<u8>)>,
    /// Identifiers of the model or software, kept: (kind, text).
    kept: Vec<(String, String)>,
}

fn push_unique<T: PartialEq>(list: &mut Vec<T>, item: T) {
    if !list.contains(&item) {
        list.push(item);
    }
}

fn describe(data: &[u8]) -> String {
    if !data.is_empty() && data.iter().all(|b| (0x20..0x7F).contains(b)) {
        String::from_utf8_lossy(data).trim().to_string()
    } else {
        hex_text(data)
    }
}

/// Renders the distilled units into pack JSON text.
fn render_pack_json(
    protocol: &str,
    recorded_vin: &Option<Vec<u8>>,
    units: &BTreeMap<String, UnitOut>,
) -> String {
    let mut unit_json = Vec::new();
    for (index, (source, unit)) in units.iter().enumerate() {
        let count = index + 1;
        let printed = if source.starts_with('#') {
            ""
        } else {
            source.as_str()
        };
        let (req_h, rsp_h) = unit_headers(protocol, printed, count);
        let mut supported: Vec<String> =
            unit.supported.iter().map(|p| format!("{p:02X}")).collect();
        supported.insert(0, "00".to_string());
        supported.dedup();
        let supported_json = supported
            .iter()
            .map(|p| format!("\"{p}\""))
            .collect::<Vec<_>>()
            .join(", ");
        // The loader wants every supported PID to have a value or to be
        // listed in no_data. A PID the recording never read gets no_data.
        let no_data: Vec<String> = unit
            .supported
            .iter()
            .filter(|p| !unit.values.contains_key(*p))
            .map(|p| format!("\"{p:02X}\""))
            .collect();
        let no_data_json = if no_data.is_empty() {
            String::new()
        } else {
            format!(",\n        \"no_data\": [{}]", no_data.join(", "))
        };
        let mut value_json = Vec::new();
        for (pid, samples) in &unit.values {
            // Changing values are a reply sequence, which counts the
            // requests for this reply, and keeps every byte.
            let reply = if samples.iter().all(|s| s == &samples[0]) {
                format!("{{ \"bytes\": \"{}\" }}", hex_text(&samples[0]))
            } else {
                let items = samples
                    .iter()
                    .map(|s| format!("{{ \"bytes\": \"{}\" }}", hex_text(s)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{{ \"sequence\": [{items}], \"repeat\": false }}")
            };
            value_json.push(format!("          \"{pid:02X}\": {reply}"));
        }
        let mut request_json = Vec::new();
        let mut done = BTreeSet::new();
        for (hdr, req, _) in &unit.requests {
            if !done.insert(format!("{hdr}:{req}")) {
                continue;
            }
            let replies: Vec<&Stored> = unit
                .requests
                .iter()
                .filter(|(h, r, _)| h == hdr && r == req)
                .map(|(_, _, reply)| reply)
                .collect();
            let body = if replies.iter().all(|r| *r == replies[0]) {
                stored_json(replies[0])
            } else {
                let items = replies
                    .iter()
                    .map(|r| stored_json(r))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{{ \"sequence\": [{items}], \"repeat\": false }}")
            };
            if hdr.is_empty() {
                request_json.push(format!(
                    "        {{ \"request\": \"{req}\", \"reply\": {body} }}"
                ));
            } else {
                request_json.push(format!(
                    "        {{ \"request\": \"{req}\", \"header\": \"{hdr}\", \"reply\": {body} }}"
                ));
            }
        }
        let mut text = format!(
            "    {{\n      \"name\": \"ECU{count}\",\n      \"request_header\": \"{req_h}\",\n      \"response_header\": \"{rsp_h}\",\n      \"functional\": true,\n      \"mode01\": {{\n        \"supported\": [{supported_json}]{no_data_json},\n        \"values\": {{{nl}{values}{nl}        }}\n      }}",
            nl = if value_json.is_empty() { "" } else { "\n" },
            values = value_json.join(",\n"),
        );
        if !request_json.is_empty() {
            text.push_str(&format!(
                ",\n      \"requests\": [\n{}\n      ]",
                request_json.join(",\n")
            ));
        }
        text.push_str("\n    }");
        unit_json.push(text);
    }
    let vin_json = match recorded_vin {
        Some(v) => format!("\"{}\"", String::from_utf8_lossy(v)),
        None => "null".to_string(),
    };
    format!(
        "{{\n  \"format\": 1,\n  \"id\": \"from-recording\",\n  \"name\": {{ \"en\": \"From recording\" }},\n  \"protocol\": \"{protocol}\",\n  \"vin\": {vin_json},\n  \"units\": [\n{}\n  ]\n}}\n",
        unit_json.join(",\n")
    )
}

/// True for a 17-character VIN candidate in an arbitrary answer: either it has
/// a valid ISO 3779 check digit, or it is a bounded 17-character token with a
/// valid WMI region, letters in the first 11 characters and four trailing
/// digits (as in European VINs such as WVWZZZ...).
fn looks_like_vin_in_run(run: &[u8], start: usize, kept_reply: bool) -> bool {
    let w = &run[start..start + 17];
    if !plausible_vin(w) {
        return false;
    }
    if vin_check_digit(w) == Some(w[8]) {
        return true;
    }
    if kept_reply {
        return false;
    }
    let left_ok = start == 0 || !run[start - 1].is_ascii_alphanumeric();
    let right_ok = start + 17 == run.len() || !run[start + 17].is_ascii_alphanumeric();
    let letters_in_prefix = w[..11].iter().filter(|b| b.is_ascii_uppercase()).count();
    left_ok
        && right_ok
        && w[0] != b'0'
        && letters_in_prefix >= 2
        && w[13..17].iter().all(u8::is_ascii_digit)
}

/// Classifies a known identification answer of OBD-II mode 09, UDS 22 or KWP 1A.
/// Returns (is_private, label, payload_offset).
fn classify_id_reply(bytes: &[u8]) -> Option<(bool, &'static str, usize)> {
    if bytes.first() == Some(&0x49) && bytes.len() > 2 {
        let (private, name) = match bytes[1] {
            0x04 => (false, "calibration ID (09 04)"),
            0x06 => (false, "CVN (09 06)"),
            0x0A => (false, "ECU name (09 0A)"),
            0x0D => (true, "engine serial number (09 0D)"),
            _ => return None,
        };
        return Some((private, name, 2));
    }
    if bytes.first() == Some(&0x62) && bytes.len() > 3 {
        let did = u16::from_be_bytes([bytes[1], bytes[2]]);
        let (private, name) = match did {
            0xF18C => (true, "ECU serial number (22 F18C)"),
            0xF18B => (true, "manufacturing date (22 F18B)"),
            0xF19D => (true, "installation date (22 F19D)"),
            0xF198 => (true, "repair shop code or tester serial (22 F198)"),
            0xF199 => (true, "programming date (22 F199)"),
            0xF19A => (true, "calibration shop code or equipment serial (22 F19A)"),
            0xF19B => (true, "calibration date (22 F19B)"),
            0xF183..=0xF185 => (true, "fingerprint (22 F183 to F185)"),
            0xF80D => (true, "engine serial number (22 F80D)"),
            0xF804 => (false, "calibration ID (22 F804)"),
            0xF806 => (false, "CVN (22 F806)"),
            0xF80A => (false, "ECU name (22 F80A)"),
            0xF180..=0xF182 | 0xF187..=0xF18A | 0xF18E | 0xF191..=0xF197 | 0xF19C | 0xF19E => {
                (false, "software, hardware or part number (22 F180 to F19E)")
            }
            _ => return None,
        };
        return Some((private, name, 3));
    }
    if bytes.first() == Some(&0x5A) && bytes.len() > 2 {
        let (private, name) = match bytes[1] {
            0x8C => (true, "ECU serial number (1A 8C)"),
            0x8B => (true, "manufacturing date (1A 8B)"),
            0x9D => (true, "installation date (1A 9D)"),
            0x98 => (true, "repair shop code or tester serial (1A 98)"),
            0x99 => (true, "programming date (1A 99)"),
            0x9A => (true, "calibration shop code or equipment serial (1A 9A)"),
            0x9B => (true, "calibration date (1A 9B)"),
            0x83..=0x85 => (true, "fingerprint (1A 83 to 85)"),
            0x80..=0x82 | 0x87..=0x8A | 0x8E | 0x91..=0x97 | 0x9C | 0x9E => {
                (false, "software, hardware or part number (1A 80 to 9E)")
            }
            _ => return None,
        };
        return Some((private, name, 2));
    }
    None
}

fn is_private_id_request(cmd: &str) -> bool {
    matches!(
        cmd,
        "090D"
            | "22F183"
            | "22F184"
            | "22F185"
            | "22F18B"
            | "22F18C"
            | "22F198"
            | "22F199"
            | "22F19A"
            | "22F19B"
            | "22F19D"
            | "22F80D"
            | "1A83"
            | "1A84"
            | "1A85"
            | "1A8B"
            | "1A8C"
            | "1A98"
            | "1A99"
            | "1A9A"
            | "1A9B"
            | "1A9D"
    )
}

/// Looks at the identification answers of OBD-II mode 09, UDS 22 and KWP 1A.
fn collect_identifiers(payloads: &[(String, Vec<u8>)], ids: &mut Identifiers) {
    let trim = |d: &[u8]| -> Vec<u8> {
        let mut v = d.to_vec();
        let ascii = v.iter().all(|b| (0x20..0x7F).contains(b));
        while matches!(v.last(), Some(0) | Some(0xFF)) || (ascii && v.last() == Some(&b' ')) {
            v.pop();
        }
        while matches!(v.first(), Some(0)) {
            v.remove(0);
        }
        v
    };
    for (_, bytes) in payloads {
        if let Some((private, name, offset)) = classify_id_reply(bytes) {
            let data = trim(&bytes[offset..]);
            if data.is_empty() {
                continue;
            }
            if private {
                push_unique(&mut ids.private, (name.to_string(), data));
            } else {
                push_unique(&mut ids.kept, (name.to_string(), describe(&data)));
            }
        }
    }
}

/// One mapping of the anonymizer.
struct Mapping {
    kind: String,
    original: Vec<u8>,
    replacement: Vec<u8>,
    /// Short or trivial values (such as a 4-byte workshop code "0000" or a
    /// 3-byte BCD date) are replaced only inside private identification
    /// answers, never across unrelated sensor readings.
    local_only: bool,
    count: usize,
}

fn is_short_or_trivial(data: &[u8]) -> bool {
    data.len() < 6 || data.iter().all(|&b| b == data[0])
}

fn is_bcd(bytes: &[u8]) -> bool {
    !bytes.is_empty() && bytes.iter().all(|&b| (b >> 4) <= 9 && (b & 0x0F) <= 9)
}

fn is_printable_ascii_alnum(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.iter().all(|&b| (0x20..0x7F).contains(&b))
        && bytes.iter().any(u8::is_ascii_alphanumeric)
}

/// True when needle occurs in hay, ignoring ASCII case.
fn contains_ci(hay: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || hay.len() < needle.len() {
        return false;
    }
    hay.windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

/// True when the replacement, as text or as hex bytes, occurs in the input,
/// in the pack so far, or overlaps another replacement.
fn collides(candidate: &[u8], corpus: &[u8], pack: &str, chosen: &[Mapping]) -> bool {
    let hex = hex_text(candidate).into_bytes();
    let hex_spaced = candidate
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut forms: Vec<Vec<u8>> = vec![hex, hex_spaced.into_bytes()];
    if is_printable_ascii_alnum(candidate) {
        forms.push(candidate.to_vec());
    }
    for form in &forms {
        if contains_ci(corpus, form) || contains_ci(pack.as_bytes(), form) {
            return true;
        }
        for m in chosen {
            if contains_ci(&m.replacement, form)
                || contains_ci(form, &m.replacement)
                || contains_ci(&m.original, form)
            {
                return true;
            }
        }
    }
    false
}

/// A replacement of the same shape and length as original:
/// - printable ASCII: digits stay digits, letters stay letters, hex-only stays hex;
/// - BCD bytes (such as programming or manufacturing dates): valid BCD bytes;
/// - other binary bytes: non-padding bytes of the same length.
fn shaped(original: &[u8], n: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(original.len());
    let mut x = n
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(0x1234_5678);
    let mut next_u8 = || -> u8 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % 251) as u8
    };
    if is_printable_ascii_alnum(original) {
        // A value written only with hex digits, such as a hardware address,
        // gets a replacement of hex digits only.
        let hex_only_value = original.iter().any(u8::is_ascii_hexdigit)
            && original
                .iter()
                .all(|b| b.is_ascii_hexdigit() || !b.is_ascii_alphanumeric());
        for &b in original {
            let r = next_u8();
            out.push(if hex_only_value && b.is_ascii_hexdigit() {
                let h = b"0123456789ABCDEF"[(r % 16) as usize];
                if b.is_ascii_lowercase() {
                    h.to_ascii_lowercase()
                } else {
                    h
                }
            } else if b.is_ascii_digit() {
                b'0' + r % 10
            } else if b.is_ascii_uppercase() {
                b'A' + r % 26
            } else if b.is_ascii_lowercase() {
                b'a' + r % 26
            } else {
                b
            });
        }
    } else if is_bcd(original) {
        for _ in original {
            let hi = next_u8() % 10;
            let lo = next_u8() % 10;
            out.push((hi << 4) | lo);
        }
    } else {
        for _ in original {
            let r = next_u8();
            out.push(1 + (r % 250));
        }
    }
    out
}

fn choose_shaped(original: &[u8], corpus: &[u8], pack: &str, chosen: &[Mapping]) -> Vec<u8> {
    for n in 1..100_000u64 {
        let c = shaped(original, n);
        if c != original && !collides(&c, corpus, pack, chosen) {
            return c;
        }
    }
    // Give up on collision-free shape and pick a same-length fallback that
    // differs from the original.
    for n in 1..100_000u64 {
        let c = shaped(original, n);
        if c != original {
            return c;
        }
    }
    let mut fallback = original.to_vec();
    if let Some(first) = fallback.first_mut() {
        *first = first.wrapping_add(1);
    }
    fallback
}

fn choose_vin(vin: &[u8], corpus: &[u8], pack: &str, chosen: &[Mapping]) -> Option<Vec<u8>> {
    let n = VIN_CHARS.len() as u64;
    // Start with 000000, as before, then other serials.
    for i in 0..n.pow(4) {
        let mut serial = [b'0'; 6];
        let mut x = i;
        for k in (0..6).rev() {
            serial[k] = VIN_CHARS[(x % n) as usize];
            x /= n;
        }
        let Some(c) = vin_with_serial(vin, &serial) else {
            continue;
        };
        if c != vin && !collides(&c, corpus, pack, chosen) {
            return Some(c);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Finding and replacing byte sequences in the pack JSON:
// - text values (vin, name, id) are searched only as text, never inside hex
//   payload strings;
// - hex payload strings (bytes, lines, sequence values) are searched only as
//   hex on byte borders, also when split over consecutive lines of one reply.

/// One whole byte parsed from a hex string, with the byte positions of its two
/// hex characters in the source buffer.
type HexBytePos = (usize, usize, u8);

/// Parses whole hex bytes from a slice of a hex string (e.g. "7E8 10 14 49" or
/// "62F19830303030"). Odd-length tokens such as 3-character CAN IDs ("7E8") or
/// ISO-TP line numbers ("1:") are skipped so matches only happen on byte borders.
fn parse_hex_bytes_in_span(text: &[u8], start: usize, end: usize) -> Vec<HexBytePos> {
    let mut out = Vec::new();
    let mut i = start;
    while i < end {
        while i < end && text[i].is_ascii_whitespace() {
            i += 1;
        }
        let tok_start = i;
        while i < end && !text[i].is_ascii_whitespace() {
            i += 1;
        }
        let len = i - tok_start;
        if len >= 2 && len.is_multiple_of(2) && text[tok_start..i].iter().all(u8::is_ascii_hexdigit)
        {
            for k in (0..len).step_by(2) {
                let p0 = tok_start + k;
                let p1 = p0 + 1;
                let hi = (text[p0] as char).to_digit(16).unwrap_or(0) as u8;
                let lo = (text[p1] as char).to_digit(16).unwrap_or(0) as u8;
                out.push((p0, p1, (hi << 4) | lo));
            }
        }
    }
    out
}

/// Header, length and index bytes a continuation line may start with before
/// the data goes on: "21", "48 6B 10 49 02 02".
const MAX_PREFIX_BYTES: usize = 8;

/// Matches target bytes starting at line li, byte index at. Only whole bytes
/// continue on a later line of the same reply, after a prefix of that line.
fn match_hex_bytes(
    lines: &[Vec<HexBytePos>],
    li: usize,
    at: usize,
    target: &[u8],
    out: &mut Vec<(usize, usize)>,
) -> bool {
    if li >= lines.len() {
        return false;
    }
    let line = &lines[li];
    let mut k = 0;
    while k < target.len() && at + k < line.len() && line[at + k].2 == target[k] {
        out.push((line[at + k].0, line[at + k].1));
        k += 1;
    }
    if k == target.len() {
        return true;
    }
    if k > 0 && at + k == line.len() && li + 1 < lines.len() {
        let next = &lines[li + 1];
        for skip in 0..=MAX_PREFIX_BYTES.min(next.len()) {
            let mark = out.len();
            if match_hex_bytes(lines, li + 1, skip, &target[k..], out) {
                return true;
            }
            out.truncate(mark);
        }
    }
    out.truncate(out.len() - k);
    false
}

/// Finds target bytes on byte borders inside one group of hex lines (a single
/// "bytes" string or one "lines" array).
fn find_hex_in_group(lines: &[Vec<HexBytePos>], target: &[u8]) -> Vec<Vec<(usize, usize)>> {
    let mut found = Vec::new();
    if target.is_empty() {
        return found;
    }
    let mut taken: BTreeSet<usize> = BTreeSet::new();
    for li in 0..lines.len() {
        for at in 0..lines[li].len() {
            if lines[li][at].2 != target[0] || taken.contains(&lines[li][at].0) {
                continue;
            }
            let mut out = Vec::new();
            if match_hex_bytes(lines, li, at, target, &mut out) {
                if out.iter().any(|(p0, _)| taken.contains(p0)) {
                    continue;
                }
                taken.extend(out.iter().map(|(p0, _)| *p0));
                found.push(out);
            }
        }
    }
    found
}

/// Spans of JSON string values in a distilled pack, separated into text fields
/// (vin, id, name/en) and hex payload groups (each "bytes" string, each
/// "values" element, and each "lines" array as one multi-line group).
struct PackSpans {
    text: Vec<(usize, usize)>,
    hex_groups: Vec<Vec<(usize, usize)>>,
}

fn scan_pack_spans(text: &[u8]) -> PackSpans {
    let mut out = PackSpans {
        text: Vec::new(),
        hex_groups: Vec::new(),
    };
    let mut i = 0;
    let mut last_key = String::new();
    // Stack of open containers: Some(key) for an array under key, None for an object.
    let mut stack: Vec<Option<String>> = Vec::new();
    let mut current_lines_group: Vec<(usize, usize)> = Vec::new();

    while i < text.len() {
        match text[i] {
            b'{' => {
                stack.push(None);
                i += 1;
            }
            b'}' => {
                stack.pop();
                i += 1;
            }
            b'[' => {
                if last_key == "lines" {
                    current_lines_group.clear();
                }
                stack.push(Some(last_key.clone()));
                i += 1;
            }
            b']' => {
                if matches!(stack.last(), Some(Some(k)) if k == "lines")
                    && !current_lines_group.is_empty()
                {
                    out.hex_groups
                        .push(std::mem::take(&mut current_lines_group));
                }
                stack.pop();
                i += 1;
            }
            b'"' => {
                let start = i + 1;
                i += 1;
                while i < text.len() && text[i] != b'"' {
                    if text[i] == b'\\' && i + 1 < text.len() {
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                let end = i;
                if i < text.len() {
                    i += 1;
                }
                let mut j = i;
                while j < text.len() && text[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < text.len() && text[j] == b':' {
                    last_key = String::from_utf8_lossy(&text[start..end]).into_owned();
                } else if let Some(Some(array_key)) = stack.last() {
                    if array_key == "lines" {
                        current_lines_group.push((start, end));
                    } else if array_key == "values" {
                        out.hex_groups.push(vec![(start, end)]);
                    }
                } else if last_key == "bytes" {
                    out.hex_groups.push(vec![(start, end)]);
                } else if matches!(last_key.as_str(), "vin" | "id" | "en" | "name") {
                    out.text.push((start, end));
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn write_hex_byte(buf: &mut [u8], p0: usize, p1: usize, b: u8) {
    let write_nib = |pos: usize, nib: u8, buf: &mut [u8]| {
        let c = char::from_digit(u32::from(nib), 16).unwrap_or('0');
        let upper = buf[pos].is_ascii_uppercase() || buf[pos].is_ascii_digit();
        buf[pos] = if upper {
            c.to_ascii_uppercase() as u8
        } else {
            c as u8
        };
    };
    write_nib(p0, b >> 4, buf);
    write_nib(p1, b & 0x0F, buf);
}

/// Replaces a local-only value inside the private identification replies of
/// all units (never touching Mode 01 readings or unrelated requests).
fn replace_in_private_replies(
    units: &mut BTreeMap<String, UnitOut>,
    original: &[u8],
    replacement: &[u8],
) -> usize {
    if original.is_empty() || original.len() != replacement.len() {
        return 0;
    }
    let mut count = 0;
    for unit in units.values_mut() {
        for (_, cmd, stored) in &mut unit.requests {
            match stored {
                Stored::Bytes(bytes) => {
                    let Some((true, _, offset)) = classify_id_reply(bytes) else {
                        continue;
                    };
                    let mut i = offset;
                    while i + original.len() <= bytes.len() {
                        if &bytes[i..i + original.len()] == original {
                            bytes[i..i + original.len()].copy_from_slice(replacement);
                            i += original.len();
                            count += 1;
                        } else {
                            i += 1;
                        }
                    }
                }
                Stored::Lines(lines) => {
                    if !is_private_id_request(cmd) {
                        continue;
                    }
                    let mut buffers: Vec<Vec<u8>> =
                        lines.iter().map(|l| l.as_bytes().to_vec()).collect();
                    let parsed: Vec<Vec<HexBytePos>> = buffers
                        .iter()
                        .map(|b| parse_hex_bytes_in_span(b, 0, b.len()))
                        .collect();
                    // Flatten with line index encoded in a separate table.
                    let mut line_starts = Vec::with_capacity(buffers.len());
                    let mut joined = Vec::new();
                    for b in &buffers {
                        line_starts.push(joined.len());
                        joined.extend_from_slice(b);
                        joined.push(b'\n');
                    }
                    let shifted: Vec<Vec<HexBytePos>> = parsed
                        .iter()
                        .enumerate()
                        .map(|(li, row)| {
                            let base = line_starts[li];
                            row.iter()
                                .map(|&(p0, p1, v)| (base + p0, base + p1, v))
                                .collect()
                        })
                        .collect();
                    let places = find_hex_in_group(&shifted, original);
                    for place in places {
                        for (n, &(p0, p1)) in place.iter().enumerate() {
                            write_hex_byte(&mut joined, p0, p1, replacement[n]);
                        }
                        count += 1;
                    }
                    // Copy modified slices back to lines.
                    for (li, b) in buffers.iter_mut().enumerate() {
                        let base = line_starts[li];
                        let len = b.len();
                        b.copy_from_slice(&joined[base..base + len]);
                        lines[li] = String::from_utf8_lossy(b).into_owned();
                    }
                }
            }
        }
    }
    count
}

fn occurs_in_private_replies(units: &BTreeMap<String, UnitOut>, original: &[u8]) -> bool {
    if original.is_empty() {
        return false;
    }
    for unit in units.values() {
        for (_, cmd, stored) in &unit.requests {
            match stored {
                Stored::Bytes(bytes) => {
                    if let Some((true, _, offset)) = classify_id_reply(bytes)
                        && bytes[offset..]
                            .windows(original.len())
                            .any(|w| w == original)
                    {
                        return true;
                    }
                }
                Stored::Lines(lines) => {
                    if !is_private_id_request(cmd) {
                        continue;
                    }
                    let parsed: Vec<Vec<HexBytePos>> = lines
                        .iter()
                        .map(|l| parse_hex_bytes_in_span(l.as_bytes(), 0, l.len()))
                        .collect();
                    if !find_hex_in_group(&parsed, original).is_empty() {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Replaces every occurrence of original in the pack JSON: as text only in
/// text fields, and as hex only on byte borders in hex payload fields.
fn replace_everywhere(json: &mut String, original: &[u8], replacement: &[u8]) -> usize {
    let mut count = 0;
    let mut text = json.as_bytes().to_vec();

    // 1. Text replacement, only inside text JSON string values.
    if is_printable_ascii_alnum(original) {
        let spans = scan_pack_spans(&text);
        // Process from right to left so splices do not shift earlier offsets.
        for &(start, end) in spans.text.iter().rev() {
            let mut slice = text[start..end].to_vec();
            let mut i = 0;
            let mut changed = false;
            while i + original.len() <= slice.len() {
                if slice[i..i + original.len()].eq_ignore_ascii_case(original) {
                    if replacement.len() == original.len() {
                        slice[i..i + original.len()].copy_from_slice(replacement);
                        i += original.len();
                    } else {
                        slice.splice(i..i + original.len(), replacement.iter().copied());
                        i += replacement.len();
                    }
                    count += 1;
                    changed = true;
                } else {
                    i += 1;
                }
            }
            if changed {
                text.splice(start..end, slice);
            }
        }
    }

    // 2. Hex replacement on byte borders, only inside hex payload fields.
    if replacement.len() == original.len() {
        let spans = scan_pack_spans(&text);
        for group in &spans.hex_groups {
            let parsed: Vec<Vec<HexBytePos>> = group
                .iter()
                .map(|&(s, e)| parse_hex_bytes_in_span(&text, s, e))
                .collect();
            let places = find_hex_in_group(&parsed, original);
            for place in places {
                for (n, &(p0, p1)) in place.iter().enumerate() {
                    write_hex_byte(&mut text, p0, p1, replacement[n]);
                }
                count += 1;
            }
        }
    }

    *json = String::from_utf8_lossy(&text).into_owned();
    count
}

fn occurs(json: &str, original: &[u8]) -> bool {
    let text = json.as_bytes();
    let spans = scan_pack_spans(text);
    if is_printable_ascii_alnum(original)
        && spans
            .text
            .iter()
            .any(|&(s, e)| contains_ci(&text[s..e], original))
    {
        return true;
    }
    for group in &spans.hex_groups {
        let parsed: Vec<Vec<HexBytePos>> = group
            .iter()
            .map(|&(s, e)| parse_hex_bytes_in_span(text, s, e))
            .collect();
        if !find_hex_in_group(&parsed, original).is_empty() {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn anonymize(
    protocol: &str,
    recorded_vin: &Option<Vec<u8>>,
    units: &mut BTreeMap<String, UnitOut>,
    corpus: &str,
    vins: &[Vec<u8>],
    ids: &Identifiers,
    options: &DistillOptions,
    notes: &[String],
) -> Result<(String, String), String> {
    let initial_pack = render_pack_json(protocol, recorded_vin, units);
    let corpus_bytes = corpus.as_bytes();
    let mut maps: Vec<Mapping> = Vec::new();

    // VINs.
    if !options.include_vin {
        for vin in vins {
            let replacement = choose_vin(vin, corpus_bytes, &initial_pack, &maps)
                .ok_or_else(|| "no anonymous VIN could be chosen".to_string())?;
            maps.push(Mapping {
                kind: "VIN".to_string(),
                original: vin.clone(),
                replacement,
                local_only: false,
                count: 0,
            });
        }
    }
    // Unique identifiers.
    for (kind, data) in &ids.private {
        if data.len() < 2 {
            continue;
        }
        if vins.iter().any(|v| contains_ci(v, data)) {
            continue;
        }
        let replacement = choose_shaped(data, corpus_bytes, &initial_pack, &maps);
        maps.push(Mapping {
            kind: kind.clone(),
            original: data.clone(),
            replacement,
            local_only: is_short_or_trivial(data),
            count: 0,
        });
    }
    // The connection name, if it is an address or a path.
    let transport = options.transport.trim();
    if transport.len() >= 4
        && (transport.contains(':')
            || transport.contains('/')
            || transport.contains('\\')
            || !scan_addresses(transport).is_empty())
    {
        let replacement = choose_shaped(transport.as_bytes(), corpus_bytes, &initial_pack, &maps);
        maps.push(Mapping {
            kind: "connection (port, Bluetooth or network address)".to_string(),
            original: transport.as_bytes().to_vec(),
            replacement,
            local_only: false,
            count: 0,
        });
    }
    // Addresses and paths written anywhere in the recording.
    for text in scan_addresses(corpus).into_iter().chain(scan_paths(corpus)) {
        if maps.iter().any(|m| m.original == text.1.as_bytes()) {
            continue;
        }
        let replacement = choose_shaped(text.1.as_bytes(), corpus_bytes, &initial_pack, &maps);
        maps.push(Mapping {
            kind: text.0,
            original: text.1.into_bytes(),
            replacement,
            local_only: false,
            count: 0,
        });
    }
    // Notes: free text the user wrote, if it shows up in the pack.
    for note in notes {
        if note.len() >= 4 && initial_pack.contains(note.as_str()) {
            let replacement = choose_shaped(note.as_bytes(), corpus_bytes, &initial_pack, &maps);
            maps.push(Mapping {
                kind: "note".to_string(),
                original: note.as_bytes().to_vec(),
                replacement,
                local_only: false,
                count: 0,
            });
        }
    }

    // Replace, longest originals first, so a value inside another is not
    // partly replaced first. Local-only values are replaced in their own
    // private identification answers before rendering JSON.
    let mut order: Vec<usize> = (0..maps.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(maps[i].original.len()));
    for &i in &order {
        if maps[i].local_only {
            let (o, r) = (maps[i].original.clone(), maps[i].replacement.clone());
            maps[i].count = replace_in_private_replies(units, &o, &r);
        }
    }

    let mut json = render_pack_json(protocol, recorded_vin, units);
    for &i in &order {
        if !maps[i].local_only {
            let (o, r) = (maps[i].original.clone(), maps[i].replacement.clone());
            maps[i].count = replace_everywhere(&mut json, &o, &r);
        }
    }

    // Check: no original may be left.
    let mut left = Vec::new();
    for m in &maps {
        let still_there = if m.local_only {
            occurs_in_private_replies(units, &m.original)
        } else {
            occurs(&json, &m.original)
        };
        if still_there {
            left.push(describe(&m.original));
        }
    }
    if !left.is_empty() {
        return Err(format!(
            "the pack still contains private values after anonymizing: {}",
            left.join(", ")
        ));
    }

    let mut report = String::new();
    if options.include_vin && !vins.is_empty() {
        report.push_str("\n--include-vin: the VIN stays in the pack");
    }
    if maps.is_empty() {
        report.push_str("\nanonymized: nothing");
    } else {
        report.push_str(
            "\nanonymized (original -> replacement, places); the summary maps every replacement back to its original:",
        );
        for m in &maps {
            report.push_str(&format!(
                "\n  {}: {} -> {}, {}",
                m.kind,
                describe(&m.original),
                describe(&m.replacement),
                m.count
            ));
        }
    }
    if !ids.kept.is_empty() {
        report.push_str("\nkept (identify the model or software, not the owner):");
        for (kind, text) in &ids.kept {
            report.push_str(&format!("\n  {kind}: {text}"));
        }
    }
    Ok((json, report))
}

/// Bluetooth or network hardware addresses: six hex pairs with : or -.
fn scan_addresses(text: &str) -> Vec<(String, String)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 17 <= b.len() {
        let sep = b[i + 2];
        let ok = (sep == b':' || sep == b'-')
            && (0..6)
                .all(|k| b[i + 3 * k].is_ascii_hexdigit() && b[i + 3 * k + 1].is_ascii_hexdigit())
            && (0..5).all(|k| b[i + 3 * k + 2] == sep)
            && (i == 0 || !b[i - 1].is_ascii_alphanumeric())
            && (i + 17 == b.len() || !b[i + 17].is_ascii_alphanumeric());
        if ok {
            let s = String::from_utf8_lossy(&b[i..i + 17]).into_owned();
            if !out.iter().any(|(_, x)| *x == s) {
                out.push(("hardware address".to_string(), s));
            }
            i += 17;
        } else {
            i += 1;
        }
    }
    out
}

/// File paths: /home/..., /Users/..., /media/..., C:\...
fn scan_paths(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for token in text.split(|c: char| c.is_whitespace() || c == '"' || c == ',' || c == '\'') {
        let t = token.trim_matches(|c: char| "()[]{}<>".contains(c));
        let unix = ["/home/", "/Users/", "/media/", "/mnt/", "/run/user/"]
            .iter()
            .any(|p| t.starts_with(p));
        let windows =
            t.len() > 3 && t.as_bytes()[0].is_ascii_alphabetic() && t[1..].starts_with(":\\");
        if (unix || windows) && t.len() >= 6 && !out.iter().any(|(_, x)| x == t) {
            out.push(("file path".to_string(), t.to_string()));
        }
    }
    out
}

fn unit_headers(protocol: &str, source: &str, count: usize) -> (String, String) {
    if is_legacy(protocol) {
        let functional = match protocol {
            "1" => "616AF1",
            "2" | "3" => "686AF1",
            _ => "C133F1",
        };
        let responder = if source.len() == 2 {
            source.to_string()
        } else {
            format!("{:02X}", 0x0F + count)
        };
        let prefix = if protocol == "1" {
            "416B"
        } else if matches!(protocol, "4" | "5") {
            "83F1"
        } else {
            "486B"
        };
        (functional.to_string(), format!("{prefix}{responder}"))
    } else if is_can29(protocol) {
        let rsp = if source.len() == 8 {
            source.to_string()
        } else {
            "18DAF110".to_string()
        };
        let req = if rsp.starts_with("18DAF1") {
            format!("18DA{}F1", &rsp[6..8])
        } else {
            "18DB33F1".to_string()
        };
        (req, rsp)
    } else {
        let rsp = if source.len() == 3 {
            source.to_string()
        } else {
            format!("7E{}", 7 + count)
        };
        let req = u16::from_str_radix(&rsp, 16)
            .map(|id| format!("{:03X}", id.wrapping_sub(8) & 0x7FF))
            .unwrap_or_else(|_| "7DF".to_string());
        (req, rsp)
    }
}
