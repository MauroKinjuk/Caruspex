//! Vehicle packs behind the simulated ELM327.

use std::sync::Arc;

use caruspex_demo::pack::{VehiclePack, builtin, builtin_packs, j1850_crc};
use caruspex_demo::{DemoClock, DemoOptions, DemoSeed, DemoTransport};
use caruspex_link::Transport;
use caruspex_link::elm327::{HeaderFormat, split_messages};

struct Rig {
    clock: DemoClock,
    demo: DemoTransport,
}

impl Rig {
    fn pack(id: &str) -> Rig {
        Rig::with(builtin(id).unwrap_or_else(|| panic!("missing pack {id}")))
    }

    fn seeded(id: &str, seed: u64) -> Rig {
        let clock = DemoClock::new(0.0);
        let mut options = DemoOptions::with_clock(&clock);
        options.pack = Some(builtin(id).unwrap_or_else(|| panic!("missing pack {id}")));
        options.seed = Some(DemoSeed::Fixed(seed));
        let mut demo = DemoTransport::new(options);
        demo.flush_input();
        Rig { clock, demo }
    }

    fn json(text: &str) -> Rig {
        Rig::with(Arc::new(VehiclePack::from_json(text).expect("pack")))
    }

    fn with(pack: Arc<VehiclePack>) -> Rig {
        let clock = DemoClock::new(0.0);
        let mut options = DemoOptions::with_clock(&clock);
        options.pack = Some(pack);
        let mut demo = DemoTransport::new(options);
        demo.flush_input();
        Rig { clock, demo }
    }

    fn ask(&mut self, command: &str) -> String {
        self.demo.write(format!("{command}\r").as_bytes());
        let mut out = Vec::new();
        for _ in 0..40 {
            if out.contains(&b'>') {
                break;
            }
            out.extend(self.demo.read(50));
        }
        String::from_utf8(out).unwrap()
    }
}

fn fixture(name: &str) -> Arc<VehiclePack> {
    let path = [
        env!("CARGO_MANIFEST_DIR"),
        "tests",
        "fixtures",
        &format!("{name}.json"),
    ]
    .iter()
    .collect::<std::path::PathBuf>();
    Arc::new(VehiclePack::from_path(&path).unwrap_or_else(|e| panic!("{name}: {e}")))
}

fn lines_with(answer: &str, needle: &str) -> usize {
    answer.split('\r').filter(|l| l.contains(needle)).count()
}

#[test]
fn builtin_packs_are_the_shipped_profiles() {
    let ids: Vec<&str> = builtin_packs().iter().map(|p| p.id).collect();
    assert_eq!(
        ids,
        [
            "j1850-pwm-no-vin",
            "j1850-vpw",
            "iso9141-no-vin",
            "can29-two-units",
            "refuel-and-disconnect"
        ]
    );
    for pack in builtin_packs() {
        VehiclePack::from_json(pack.json).unwrap_or_else(|e| panic!("{}: {e}", pack.id));
    }
}

#[test]
fn loader_rejects_unknown_fields_and_bad_headers() {
    let err = VehiclePack::from_json(
        "{\"format\":1,\"id\":\"x\",\"protocol\":\"6\",\"units\":[],\"nope\":1}",
    )
    .unwrap_err();
    assert!(err.contains("unknown field \"nope\""), "{err}");
    let err = VehiclePack::from_json(
        "{\"format\":1,\"id\":\"x\",\"protocol\":\"1\",\"units\":[{\"name\":\"a\",\"request_header\":\"7E0\",\"response_header\":\"7E8\"}]}",
    )
    .unwrap_err();
    assert!(err.contains("wrong length"), "{err}");
    let err =
        VehiclePack::from_json("{\"format\":1,\"id\":\"x\",\"protocol\":\"42\",\"units\":[]}")
            .unwrap_err();
    assert!(err.contains("unknown protocol"), "{err}");
}

#[test]
fn default_demo_still_reports_protocol_6() {
    let clock = DemoClock::new(10.0);
    let mut demo = DemoTransport::new(DemoOptions::with_clock(&clock));
    demo.flush_input();
    demo.write(b"ATE0\r");
    let _ = demo.read(50);
    demo.write(b"ATSP6\r");
    let _ = demo.read(50);
    demo.write(b"0100\r");
    let mut out = Vec::new();
    for _ in 0..20 {
        if out.contains(&b'>') {
            break;
        }
        out.extend(demo.read(50));
    }
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("41 00"), "{text}");
    demo.write(b"ATDPN\r");
    let mut out = Vec::new();
    for _ in 0..20 {
        if out.contains(&b'>') {
            break;
        }
        out.extend(demo.read(50));
    }
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains('6'), "{text}");
}

#[test]
fn pwm_pack_connects_without_vin_and_answers_mode22_on_its_header() {
    let mut rig = Rig::pack("j1850-pwm-no-vin");
    rig.ask("ATE0");
    rig.ask("ATL0");
    rig.ask("ATH1");
    rig.ask("ATSP1");
    let answer = rig.ask("0100");
    assert!(
        answer.contains("41 00") || answer.contains("4100"),
        "{answer}"
    );
    let dpn = rig.ask("ATDPN");
    assert!(dpn.contains('1'), "{dpn}");
    let dp = rig.ask("ATDP");
    assert!(dp.contains("J1850 PWM"), "{dp}");
    let vin = rig.ask("0902");
    assert!(vin.contains("NO DATA"), "{vin}");
    let fuel = rig.ask("012F");
    assert!(fuel.contains("NO DATA"), "{fuel}");

    rig.ask("ATSH C410F1");
    let mode22 = rig.ask("2216C1");
    assert!(
        mode22.contains("62 16 C1") || mode22.contains("6216C1"),
        "{mode22}"
    );

    rig.ask("ATSH 616AF1");
    let missing = rig.ask("2216C1");
    assert!(missing.contains("NO DATA"), "{missing}");
}

#[test]
fn pwm_fuel_level_follows_the_curve_of_the_ramp() {
    let mut rig = Rig::pack("j1850-pwm-no-vin");
    rig.ask("ATE0");
    rig.ask("ATS0");
    rig.ask("ATSP1");
    rig.ask("ATSH C410F1");
    // At the start the ramp is 80, and the curve maps 50 to 75 and 100 to 100,
    // so 80 gives 90; the slosh moves it by at most 4.
    let start = rig.ask("2216C1");
    let level = |answer: &str| {
        u16::from_str_radix(
            answer
                .trim()
                .trim_end_matches('>')
                .trim()
                .get(6..10)
                .expect("level"),
            16,
        )
        .expect("hex")
    };
    assert!(start.starts_with("6216C1"), "{start}");
    assert!((86..=94).contains(&level(&start)), "{start}");
    // After 30 minutes the step sets the level to 98.
    rig.clock.set(3600.0);
    let later = rig.ask("2216C1");
    assert!((94..=102).contains(&level(&later)), "{later}");
}

#[test]
fn vpw_pack_connects_with_vin_and_fuel_level() {
    let mut rig = Rig::pack("j1850-vpw");
    rig.ask("ATE0");
    rig.ask("ATS0");
    rig.ask("ATH1");
    rig.ask("ATSP2");
    let answer = rig.ask("0100");
    assert!(answer.contains("4100"), "{answer}");
    let dp = rig.ask("ATDP");
    assert!(dp.contains("J1850 VPW"), "{dp}");
    let vin = rig.ask("0902");
    assert!(vin.contains("490201"), "{vin}");
    let fuel = rig.ask("012F");
    assert!(fuel.contains("412F80"), "{fuel}");
}

#[test]
fn iso9141_pack_has_no_vin_and_only_a_few_pids() {
    let mut rig = Rig::pack("iso9141-no-vin");
    rig.ask("ATE0");
    rig.ask("ATS0");
    rig.ask("ATH1");
    rig.ask("ATSP3");
    let answer = rig.ask("0100");
    assert!(answer.contains("BUS INIT: OK"), "{answer}");
    assert!(answer.contains("4100"), "{answer}");
    let dp = rig.ask("ATDP");
    assert!(dp.contains("ISO 9141-2"), "{dp}");
    let vin = rig.ask("0902");
    assert!(vin.contains("NO DATA"), "{vin}");
    let rpm = rig.ask("010C");
    assert!(rpm.contains("410C0FA0"), "{rpm}");
    let fuel = rig.ask("012F");
    assert!(fuel.contains("NO DATA"), "{fuel}");
}

#[test]
fn wrong_protocol_fails_like_the_adapter() {
    let mut rig = Rig::pack("j1850-pwm-no-vin");
    rig.ask("ATE0");
    rig.ask("ATSP6");
    let answer = rig.ask("0100");
    assert!(answer.contains("NO DATA"), "{answer}");

    let mut rig = Rig::with(fixture("mock-kwp-a2"));
    rig.ask("ATE0");
    rig.ask("ATSP3");
    let answer = rig.ask("0100");
    assert!(answer.contains("BUS INIT"), "{answer}");
}

/// A small pack for one protocol, with fixed values.
fn protocol_pack(protocol: &str, request: &str, response: &str) -> String {
    format!(
        r#"{{
          "format": 1,
          "id": "protocol-{protocol}",
          "protocol": "{protocol}",
          "vin": null,
          "units": [{{
            "name": "ECM",
            "request_header": "{request}",
            "response_header": "{response}",
            "functional": true,
            "mode01": {{
              "supported": ["00", "0C"],
              "values": {{ "0C": {{ "bytes": "0FA0" }} }}
            }}
          }}]
        }}"#
    )
}

#[test]
fn kwp_5_baud_and_can29_250_packs_connect_on_their_protocol() {
    let mut rig = Rig::json(&protocol_pack("4", "C133F1", "83F110"));
    rig.ask("ATE0");
    rig.ask("ATH1");
    rig.ask("ATSP4");
    let answer = rig.ask("010C");
    assert!(answer.contains("BUS INIT: OK"), "{answer}");
    let dpn = rig.ask("ATDPN");
    assert!(dpn.contains('4'), "{dpn}");

    let mut rig = Rig::json(&protocol_pack("9", "18DA10F1", "18DAF110"));
    rig.ask("ATE0");
    rig.ask("ATH1");
    rig.ask("ATSP9");
    let answer = rig.ask("010C");
    assert!(answer.contains("18DAF110"), "{answer}");
    let dpn = rig.ask("ATDPN");
    assert!(dpn.contains('9'), "{dpn}");
}

#[test]
fn legacy_lines_decode_with_split_messages() {
    let mut rig = Rig::pack("j1850-pwm-no-vin");
    rig.ask("ATE0");
    rig.ask("ATS0");
    rig.ask("ATH1");
    rig.ask("ATSP1");
    let answer = rig.ask("010C");
    let lines: Vec<String> = answer
        .split('\r')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != ">")
        .collect();
    let msgs = split_messages(&lines, HeaderFormat::J1850);
    assert!(!msgs.is_empty(), "{answer}");
    assert_eq!(msgs[0].source, "10");
    assert_eq!(msgs[0].bytes[0], 0x41);
    assert_eq!(msgs[0].bytes[1], 0x0C);

    let mut rig = Rig::with(fixture("mock-kwp-a2"));
    rig.ask("ATE0");
    rig.ask("ATS0");
    rig.ask("ATH1");
    rig.ask("ATSP5");
    let answer = rig.ask("010C");
    let lines: Vec<String> = answer
        .split('\r')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != ">" && !s.starts_with("BUS INIT"))
        .collect();
    let msgs = split_messages(&lines, HeaderFormat::KLine);
    assert!(!msgs.is_empty(), "{answer}");
    assert_eq!(msgs[0].bytes[0], 0x41);
}

#[test]
fn can29_two_units_answer_the_same_request() {
    let mut rig = Rig::pack("can29-two-units");
    rig.ask("ATE0");
    rig.ask("ATH1");
    rig.ask("ATSP7");
    let answer = rig.ask("010D");
    assert!(answer.contains("18DAF110"), "{answer}");
    assert!(answer.contains("18DAF118"), "{answer}");
    assert_eq!(lines_with(&answer, "18DAF1"), 2, "{answer}");
    let dpn = rig.ask("ATDPN");
    assert!(dpn.contains('7'), "{dpn}");
    let vin = rig.ask("0902");
    assert!(vin.contains("49 02 01") || vin.contains("490201"), "{vin}");
}

#[test]
fn j1850_crc_check_value() {
    assert_eq!(j1850_crc(b"123456789"), 0x4B);
}

#[test]
fn reset_restores_the_default_pack_header() {
    let mut rig = Rig::pack("j1850-pwm-no-vin");
    rig.ask("ATE0");
    rig.ask("ATSP1");
    rig.ask("ATSH C410F1");
    let on_header = rig.ask("2216C1");
    assert!(
        on_header.contains("62 16 C1") || on_header.contains("6216C1"),
        "{on_header}"
    );
    rig.ask("ATD");
    let after_reset = rig.ask("2216C1");
    assert!(after_reset.contains("NO DATA"), "{after_reset}");
}

#[test]
fn kline_header_length_follows_the_payload() {
    let mut rig = Rig::with(fixture("mock-kwp-a2"));
    rig.ask("ATE0");
    rig.ask("ATH1");
    rig.ask("ATS0");
    rig.ask("ATSP5");
    let answer = rig.ask("0100");
    assert!(answer.contains("86F1104100BE3FB813"), "{answer}");
    let vin_like = rig.ask("0904");
    assert!(vin_like.contains("92F1104904"), "{vin_like}");
}

#[test]
fn loader_rejects_unknown_builtins_and_signal_cycles() {
    let err = VehiclePack::from_json(
        r#"{"format":1,"id":"x","protocol":"6","units":[],"signals":{"a":{"builtin":"drive_cycle.nope"}}}"#,
    )
    .unwrap_err();
    assert!(err.contains("unknown builtin"), "{err}");
    let err = VehiclePack::from_json(
        r#"{"format":1,"id":"x","protocol":"6","units":[],"signals":{"a":{"curve":{"input":"b","points":[[0,0],[1,1]]}},"b":{"curve":{"input":"a","points":[[0,0],[1,1]]}}}}"#,
    )
    .unwrap_err();
    assert!(err.contains("cycle"), "{err}");
}
mod mock_parity {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use caruspex_demo::{DemoClock, DemoOptions, DemoTransport};
    use caruspex_link::Transport;

    struct Mock {
        child: Child,
        stream: TcpStream,
    }

    impl Mock {
        fn start(can: bool) -> Mock {
            let script: PathBuf = [
                env!("CARGO_MANIFEST_DIR"),
                "..",
                "..",
                "tools",
                "mock_elm327.py",
            ]
            .iter()
            .collect();
            // Port 0: mock_elm327.py binds a free port itself and prints it.
            // Picking a port here and closing it again before Python binds
            // would leave a gap in which another test can take that port.
            let mut command = Command::new("python3");
            command
                .arg(&script)
                .arg("--port")
                .arg("0")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if can {
                command.arg("--can");
            }
            let mut child = command
                .spawn()
                .expect("python3 starts tools/mock_elm327.py");
            let stdout = child.stdout.take().expect("mock stdout");
            let mut line = String::new();
            let read = std::io::BufRead::read_line(&mut std::io::BufReader::new(stdout), &mut line);
            let port = line
                .strip_prefix("Mock ELM327 running on ")
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|address| address.rsplit_once(':'))
                .and_then(|(_, port)| port.parse::<u16>().ok());
            let Some(port) = port.filter(|_| read.is_ok()) else {
                let mut errors = String::new();
                if let Some(mut stderr) = child.stderr.take()
                    && let Err(error) = stderr.read_to_string(&mut errors)
                {
                    errors = format!("stderr unreadable: {error}");
                }
                if let Err(error) = child.kill() {
                    eprintln!("stopping mock_elm327.py: {error}");
                }
                if let Err(error) = child.wait() {
                    eprintln!("waiting for mock_elm327.py: {error}");
                }
                panic!("mock_elm327.py did not report its port: {line:?} {errors}");
            };
            let deadline = Instant::now() + Duration::from_secs(20);
            let stream = loop {
                match TcpStream::connect(("127.0.0.1", port)) {
                    Ok(stream) => break stream,
                    Err(error) => {
                        assert!(
                            Instant::now() < deadline,
                            "mock_elm327.py did not start: {error}"
                        );
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(60)))
                .expect("timeout");
            let mut mock = Mock { child, stream };
            mock.read_reply();
            mock
        }

        fn read_reply(&mut self) -> String {
            let mut out = Vec::new();
            let mut byte = [0u8; 1];
            while !out.ends_with(b">") {
                let n = match self.stream.read(&mut byte) {
                    // A read timeout ends as WouldBlock on some systems.
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        panic!("mock_elm327.py gave no prompt within the read timeout")
                    }
                    other => other.expect("mock reply"),
                };
                assert!(n > 0, "mock closed the connection");
                out.push(byte[0]);
            }
            String::from_utf8(out).expect("ascii")
        }

        fn ask(&mut self, command: &str) -> String {
            self.stream
                .write_all(format!("{command}\r").as_bytes())
                .expect("send");
            self.read_reply()
        }
    }

    impl Drop for Mock {
        fn drop(&mut self) {
            if let Err(error) = self.child.kill() {
                eprintln!("stopping mock_elm327.py: {error}");
            }
            if let Err(error) = self.child.wait() {
                eprintln!("waiting for mock_elm327.py: {error}");
            }
        }
    }

    struct Pack {
        demo: DemoTransport,
        _clock: DemoClock,
    }

    impl Pack {
        fn start(id: &str) -> Pack {
            let clock = DemoClock::new(0.0);
            let mut options = DemoOptions::with_clock(&clock);
            options.pack = Some(super::fixture(id));
            let mut demo = DemoTransport::new(options);
            demo.flush_input();
            Pack {
                demo,
                _clock: clock,
            }
        }

        fn ask(&mut self, command: &str) -> String {
            self.demo.write(format!("{command}\r").as_bytes());
            let mut out = Vec::new();
            for _ in 0..40 {
                if out.contains(&b'>') {
                    break;
                }
                out.extend(self.demo.read(50));
            }
            String::from_utf8(out).expect("ascii")
        }
    }

    /// Answer lines without echo, prompt, SEARCHING and spaces.
    fn lines(reply: &str, command: &str) -> Vec<String> {
        reply
            .split('\r')
            .map(|line| line.replace(' ', "").trim().to_string())
            .filter(|line| {
                !line.is_empty() && line != ">" && line != command && line != "SEARCHING..."
            })
            .collect()
    }

    /// CAN frames with headers are padded to eight bytes; mock_elm327.py pads
    /// with CC, the demo adapter with AA. The padding is not part of the
    /// answer, so both are written as 00 before comparing. Continuation
    /// frames do not say how much padding they have, so only single frames
    /// and the last frame of a multi-frame answer (followed by no further
    /// frame of the same sender) are unpadded; full frames have no padding.
    fn unpad(lines: Vec<String>, can: bool, headers: bool) -> Vec<String> {
        if !can || !headers {
            return lines;
        }
        let parsed: Vec<Option<(String, Vec<String>)>> = lines
            .iter()
            .map(|line| {
                if line.len() != 3 + 16 {
                    return None;
                }
                let (head, frame) = line.split_at(3);
                let bytes = (0..8)
                    .map(|i| frame[2 * i..2 * i + 2].to_string())
                    .collect();
                Some((head.to_string(), bytes))
            })
            .collect();
        let mut out = Vec::new();
        for (i, item) in parsed.iter().enumerate() {
            let Some((head, bytes)) = item else {
                out.push(lines[i].clone());
                continue;
            };
            let pci = u8::from_str_radix(&bytes[0], 16).expect("PCI");
            let next_continues = parsed.get(i + 1).is_some_and(|next| {
                next.as_ref().is_some_and(|(next_head, next_bytes)| {
                    next_head == head
                        && u8::from_str_radix(&next_bytes[0], 16).is_ok_and(|p| p >> 4 == 2)
                })
            });
            let used = match pci >> 4 {
                0 => Some(1 + (pci & 0x0F) as usize),
                2 if !next_continues => None,
                _ => Some(8),
            };
            let mut bytes = bytes.clone();
            match used {
                Some(used) => {
                    for b in bytes.iter_mut().skip(used) {
                        if b == "CC" || b == "AA" {
                            *b = "00".to_string();
                        }
                    }
                }
                None => {
                    // Last continuation frame: trailing padding bytes.
                    for b in bytes.iter_mut().skip(1).rev() {
                        if b == "CC" || b == "AA" {
                            *b = "00".to_string();
                        } else {
                            break;
                        }
                    }
                }
            }
            out.push(format!("{head}{}", bytes.concat()));
        }
        out
    }

    const SETUP: [&str; 5] = ["ATE0", "ATL0", "ATS0", "ATH0", "ATSP0"];

    fn compare(can: bool, pack_id: &str, commands: &[&str]) -> Vec<String> {
        let mut mock = Mock::start(can);
        let mut pack = Pack::start(pack_id);
        for c in SETUP {
            mock.ask(c);
            pack.ask(c);
        }
        let mut differences = Vec::new();
        let mut headers = false;
        for c in commands {
            if *c == "ATH1" {
                headers = true;
            } else if *c == "ATH0" || *c == "ATD" || *c == "ATZ" {
                headers = false;
            }
            let a = unpad(lines(&mock.ask(c), c), can, headers);
            let b = unpad(lines(&pack.ask(c), c), can, headers);
            if *c == "ATDPN" {
                // The demo adapter marks automatic protocol search with a
                // leading A, as ELM327 v1.0 and later do; mock_elm327.py
                // prints the protocol number only.
                let a: Vec<String> = a
                    .iter()
                    .map(|l| l.trim_start_matches('A').to_string())
                    .collect();
                let b: Vec<String> = b
                    .iter()
                    .map(|l| l.trim_start_matches('A').to_string())
                    .collect();
                if a != b {
                    differences.push(format!("{c}: mock {a:?}, pack {b:?}"));
                }
                continue;
            }
            if *c == "ATDP" {
                // Same protocol, different wording: mock_elm327.py prints
                // "ISO 14230-4 KWP FAST" and no "AUTO, " prefix.
                let strip = |l: &String| l.trim_start_matches("AUTO,").replace(['(', ')'], "");
                let a: Vec<String> = a.iter().map(strip).collect();
                let b: Vec<String> = b.iter().map(strip).collect();
                if a != b {
                    differences.push(format!("{c}: mock {a:?}, pack {b:?}"));
                }
                continue;
            }
            if a != b {
                differences.push(format!("{c}: mock {a:?}, pack {b:?}"));
            }
        }
        differences
    }

    const COMMON: [&str; 24] = [
        "0100", "ATDPN", "ATDP", "0120", "0140", "0160", "0101", "0103", "0104", "010C", "010D",
        "012F", "01A6", "0108", "03", "07", "0A", "0900", "0902", "0904", "0906", "090A", "0202",
        "020C",
    ];

    #[test]
    fn mock_can11_pack_answers_like_mock_elm327() {
        let mut commands: Vec<&str> = COMMON.to_vec();
        commands.extend([
            "0600", "0601", "0621", "06A1", "0270", "027F", "0908", "ATH1", "0100", "010C", "03",
            "0902", "0904", "090A", "0101", "04", "03", "0101", "07",
        ]);
        let differences = compare(true, "mock-can11", &commands);
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    }

    #[test]
    fn wrong_protocol_gets_no_answer_on_mock_can11_and_its_pack() {
        // mock_elm327.py answers NO DATA on a protocol the car does not
        // speak; the demo adapter answers BUS INIT: ERROR for KWP fast, as
        // an ELM327 does when the bus init fails. Both refuse the request.
        let mut mock = Mock::start(true);
        let mut pack = Pack::start("mock-can11");
        for c in SETUP {
            mock.ask(c);
            pack.ask(c);
        }
        mock.ask("0100");
        pack.ask("0100");
        mock.ask("ATSP5");
        pack.ask("ATSP5");
        assert_eq!(lines(&mock.ask("0100"), "0100"), ["NODATA"]);
        assert_eq!(lines(&pack.ask("0100"), "0100"), ["BUSINIT:ERROR"]);
    }

    #[test]
    fn mock_kwp_a2_pack_answers_like_mock_elm327() {
        let mut commands: Vec<&str> = COMMON.to_vec();
        commands.extend([
            "0600", "0601", "0602", "0621", "0631", "050101", "050102", "050201", "0270", "ATH1",
            "0100", "010C", "03", "0902", "0904", "090A", "0101", "04", "03", "0101", "07",
        ]);
        let differences = compare(false, "mock-kwp-a2", &commands);
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    }
}

#[test]
fn disconnect_event_uses_the_demo_clock() {
    let mut rig = Rig::pack("refuel-and-disconnect");
    rig.ask("ATE0");
    rig.ask("ATSP6");
    rig.ask("0100");
    assert!(!rig.demo.lost());
    rig.clock.set(301.0);
    rig.ask("0100");
    assert!(rig.demo.lost());
    rig.clock.set(307.0);
    assert!(!rig.demo.lost());
}

#[test]
fn same_seed_repeats_the_slosh() {
    let mut a = Rig::seeded("j1850-pwm-no-vin", 99);
    let mut b = Rig::seeded("j1850-pwm-no-vin", 99);
    let mut c = Rig::seeded("j1850-pwm-no-vin", 12345);
    assert_eq!(a.demo.resolved_seed(), Some(99));
    for rig in [&mut a, &mut b, &mut c] {
        rig.ask("ATE0");
        rig.ask("ATS0");
        rig.ask("ATSP1");
        rig.ask("ATSH C410F1");
    }
    let mut differ = false;
    for t in [1.0, 1.7, 2.3, 3.1, 4.4] {
        for rig in [&mut a, &mut b, &mut c] {
            rig.clock.set(t);
        }
        let ra = a.ask("2216C1");
        let rb = b.ask("2216C1");
        let rc = c.ask("2216C1");
        assert_eq!(ra, rb, "same seed at {t}");
        if ra != rc {
            differ = true;
        }
    }
    assert!(differ, "different seeds give different slosh");
}

#[test]
fn invalid_environment_seed_is_reported() {
    use caruspex_demo::pack::resolve_seed_with_env;
    let pack = builtin("j1850-pwm-no-vin").expect("pack");
    let bad = || Ok("not-a-seed".to_string());
    let error = resolve_seed_with_env(&pack, None, None, bad()).expect_err("invalid seed");
    assert!(error.contains("invalid seed"), "{error}");
    let error = resolve_seed_with_env(&pack, None, None, Ok("random".to_string()))
        .expect_err("random is not a fixed seed here");
    assert!(error.contains("invalid seed"), "{error}");
    let error = resolve_seed_with_env(
        &pack,
        None,
        None,
        Err(std::env::VarError::NotUnicode("x".into())),
    )
    .expect_err("seed that is not text");
    assert!(error.contains("not valid text"), "{error}");
    // An explicit seed wins over the environment, so it is not consulted.
    assert_eq!(
        resolve_seed_with_env(&pack, Some(DemoSeed::Fixed(99)), None, bad()),
        Ok(99)
    );
    assert_eq!(
        resolve_seed_with_env(&pack, None, Some(DemoSeed::Fixed(7)), bad()),
        Ok(7)
    );
    assert_eq!(
        resolve_seed_with_env(&pack, None, None, Ok("42".to_string())),
        Ok(42)
    );
}

#[test]
fn inline_pack_step_changes_a_value() {
    let text = r#"{
      "format": 1,
      "id": "step",
      "protocol": "6",
      "vin": null,
      "units": [{
        "name": "ECM",
        "request_header": "7E0",
        "response_header": "7E8",
        "functional": true,
        "mode01": {
          "supported": ["00", "2F"],
          "values": { "2F": { "signal": "fuel", "encode": "u8" } }
        }
      }],
      "signals": {
        "fuel": { "const": 10, "then": [ { "steps": [ { "at_s": 5, "value": 90 } ] } ] }
      }
    }"#;
    let mut rig = Rig::json(text);
    rig.ask("ATE0");
    rig.ask("ATSP6");
    let before = rig.ask("012F");
    assert!(before.contains("0A"), "{before}");
    rig.clock.set(6.0);
    let after = rig.ask("012F");
    assert!(after.contains("5A"), "{after}");
}

#[test]
fn inline_pack_events_silence_a_unit_and_change_fault_memory() {
    let text = r#"{
      "format": 1,
      "id": "events",
      "protocol": "6",
      "vin": null,
      "units": [{
        "name": "ECM",
        "request_header": "7E0",
        "response_header": "7E8",
        "functional": true,
        "mode01": { "supported": ["00", "0C"], "values": { "0C": { "bytes": "0FA0" } } },
        "dtcs": { "stored": [], "pending": [], "permanent": [] }
      }],
      "events": [
        { "at_request": 4, "silence": { "unit": "ECM", "seconds": 10 } },
        { "at_s": 20, "dtc": { "unit": "ECM", "add_stored": "P0304" } }
      ]
    }"#;
    let mut rig = Rig::json(text);
    rig.ask("ATE0");
    rig.ask("ATSP6");
    let codes = rig.ask("03");
    assert!(!codes.contains("43 03 04"), "{codes}");
    // Requests so far: 03 is the first. Three more reach request 4.
    rig.ask("0100");
    rig.ask("0100");
    rig.ask("0100");
    let silent = rig.ask("010C");
    assert!(silent.contains("NO DATA"), "{silent}");
    rig.clock.set(15.0);
    let back = rig.ask("010C");
    assert!(back.contains("41 0C"), "{back}");
    rig.clock.set(21.0);
    let codes = rig.ask("03");
    assert!(
        codes.contains("43 01 03 04") || codes.contains("43 03 04"),
        "{codes}"
    );
}

#[test]
fn random_seed_and_probabilistic_fields_are_rejected() {
    for field in [
        "\"seed\": \"random\"",
        "\"events\": [{ \"rate_per_minute\": 1, \"cable_off\": true }]",
        "\"events\": [{ \"chance_per_request\": 0.5, \"cable_off\": true }]",
    ] {
        let text = format!("{{\"format\":1,\"id\":\"x\",\"protocol\":\"6\",\"units\":[],{field}}}");
        let err = VehiclePack::from_json(&text).expect_err(field);
        assert!(
            err.contains("invalid")
                || err.contains("unknown")
                || err.contains("trigger")
                || err.contains("must be an unsigned"),
            "{field}: {err}"
        );
    }
    let err = VehiclePack::from_json(
        "{\"format\":1,\"id\":\"x\",\"protocol\":\"6\",\"units\":[{\"name\":\"a\",\"request_header\":\"7E0\",\"response_header\":\"7E8\",\"collision\":\"garbled\"}]}",
    )
    .expect_err("collision");
    assert!(err.contains("unknown field \"collision\""), "{err}");
}
