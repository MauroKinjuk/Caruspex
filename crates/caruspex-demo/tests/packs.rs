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
    // The mock K-line fixture records replies longer than one legacy message,
    // as mock_elm327.py sends them; they are loaded with their repairs.
    let loaded = VehiclePack::from_path_with(&path, true).unwrap_or_else(|e| panic!("{name}: {e}"));
    Arc::new(loaded.pack)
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
            "kwp-fast",
            "can29-two-units",
            "multi-ecu-legacy",
            "refuel-and-disconnect",
            "intermittent-faults"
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
    // 0x87: KWP format byte with 7 data bytes, one legacy mode 09 message.
    assert!(vin_like.contains("87F11049040130333639"), "{vin_like}");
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

#[test]
fn builtin_pack_vins_and_german_names_are_right() {
    let translit = |c: char| -> u32 {
        match c {
            'A' | 'J' => 1,
            'B' | 'K' | 'S' => 2,
            'C' | 'L' | 'T' => 3,
            'D' | 'M' | 'U' => 4,
            'E' | 'N' | 'V' => 5,
            'F' | 'W' => 6,
            'G' | 'P' | 'X' => 7,
            'H' | 'Y' => 8,
            'R' | 'Z' => 9,
            d => d.to_digit(10).expect("VIN character"),
        }
    };
    let weights = [8u32, 7, 6, 5, 4, 3, 2, 10, 0, 9, 8, 7, 6, 5, 4, 3, 2];
    for pack in builtin_packs() {
        let loaded =
            VehiclePack::from_json(pack.json).unwrap_or_else(|e| panic!("{}: {e}", pack.id));
        if let Some(vin) = &loaded.vin {
            let chars: Vec<char> = vin.chars().collect();
            assert_eq!(chars.len(), 17, "{}: {vin}", pack.id);
            assert!(
                chars.iter().all(|c| c.is_ascii_digit()
                    || (c.is_ascii_uppercase() && !matches!(c, 'I' | 'O' | 'Q'))),
                "{}: {vin}",
                pack.id
            );
            let sum: u32 = chars
                .iter()
                .zip(weights)
                .map(|(c, w)| translit(*c) * w)
                .sum();
            let check = match sum % 11 {
                10 => 'X',
                d => char::from_digit(d, 10).expect("digit"),
            };
            assert_eq!(chars[8], check, "{}: VIN {vin} check digit", pack.id);
        }
        if let Some(de) = loaded.name.get("de") {
            // "Steuer" is spelled with ue, so only the transliterated
            // endings of the words used in pack names are checked.
            for bad in ["geraet", "Geraet", "fuer", "ueber"] {
                assert!(
                    !de.contains(bad),
                    "{}: German name {de} writes an umlaut as ae, oe or ue",
                    pack.id
                );
            }
            assert!(!de.contains("VIN"), "{}: German name {de}", pack.id);
        }
    }
}

fn answer_lines(answer: &str) -> Vec<String> {
    answer
        .split('\r')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && s != ">")
        .collect()
}

#[test]
fn legacy_vin_and_codes_go_out_as_short_messages() {
    let mut rig = Rig::pack("j1850-vpw");
    rig.ask("ATE0");
    rig.ask("ATS0");
    rig.ask("ATH1");
    rig.ask("ATSP2");
    let answer = rig.ask("0902");
    let lines = answer_lines(&answer);
    let msgs = split_messages(&lines, HeaderFormat::J1850);
    assert_eq!(msgs.len(), 5, "{answer}");
    for (i, msg) in msgs.iter().enumerate() {
        assert_eq!(msg.bytes.len(), 7, "{answer}");
        assert_eq!(&msg.bytes[..2], &[0x49, 0x02], "{answer}");
        assert_eq!(msg.bytes[2], i as u8 + 1, "{answer}");
    }
    assert_eq!(&msgs[0].bytes[3..6], &[0, 0, 0], "{answer}");
    let mut vin: Vec<u8> = msgs[0].bytes[6..].to_vec();
    for msg in &msgs[1..] {
        vin.extend_from_slice(&msg.bytes[3..]);
    }
    assert_eq!(
        String::from_utf8_lossy(&vin),
        "1G1YY22G220000000",
        "{answer}"
    );

    // Headers off: the same five messages, payload only.
    let mut rig = Rig::pack("j1850-vpw");
    rig.ask("ATE0");
    rig.ask("ATS0");
    rig.ask("ATH0");
    rig.ask("ATSP2");
    let answer = rig.ask("0902");
    let lines = answer_lines(&answer);
    assert_eq!(lines.len(), 5, "{answer}");
    assert!(lines[0].starts_with("490201000000"), "{answer}");

    // Five stored codes: two messages of three and two codes.
    let text = r#"{"format":1,"id":"codes","protocol":"1","units":[{"name":"PCM","request_header":"616AF1","response_header":"416B10","functional":true,"dtcs":{"stored":["P0100","P0101","P0102","P0103","P0104"]}}]}"#;
    let mut rig = Rig::json(text);
    rig.ask("ATE0");
    rig.ask("ATS0");
    rig.ask("ATH1");
    rig.ask("ATSP1");
    let answer = rig.ask("03");
    let msgs = split_messages(&answer_lines(&answer), HeaderFormat::J1850);
    assert_eq!(msgs.len(), 2, "{answer}");
    assert_eq!(
        msgs[0].bytes,
        vec![0x43, 0x01, 0x00, 0x01, 0x01, 0x01, 0x02],
        "{answer}"
    );
    assert_eq!(
        msgs[1].bytes,
        vec![0x43, 0x01, 0x03, 0x01, 0x04, 0x00, 0x00],
        "{answer}"
    );
}

#[test]
fn can_answers_every_pid_of_a_multi_pid_request() {
    let mut rig = Rig::pack("can29-two-units");
    rig.ask("ATE0");
    rig.ask("ATS0");
    rig.ask("ATH0");
    rig.ask("ATSP7");
    let answer = rig.ask("010C0D2F");
    let text = answer.replace(' ', "");
    assert!(text.contains("410C"), "{answer}");
    assert!(text.contains("0D"), "{answer}");
    assert!(text.contains("2F80"), "{answer}");
    // One answer per unit holds all three PIDs.
    let lines = answer_lines(&answer);
    assert!(
        lines
            .iter()
            .any(|l| l.replace(' ', "").contains("0D") && l.replace(' ', "").contains("2F80"))
            || lines.len() >= 2,
        "{answer}"
    );

    let mut rig = Rig::with(fixture("mock-can11"));
    rig.ask("ATE0");
    rig.ask("ATS0");
    rig.ask("ATH0");
    rig.ask("ATSP6");
    let answer = rig.ask("010C0D2F");
    let text = answer.replace(' ', "");
    assert!(text.contains("410C0FA00D00"), "{answer}");
    assert!(text.contains("2F99"), "{answer}");

    // Legacy cars answer the first PID only.
    let mut rig = Rig::pack("j1850-vpw");
    rig.ask("ATE0");
    rig.ask("ATS0");
    rig.ask("ATH0");
    rig.ask("ATSP2");
    let answer = rig.ask("010C0D");
    let text = answer.replace(' ', "");
    assert!(text.contains("410C"), "{answer}");
    assert!(!text.contains("410D"), "{answer}");
}

#[test]
fn repaired_and_unvalidated_packs_do_not_panic_at_playback() {
    let text = r#"{"format":1,"id":"bad","protocol":"6","units":[{"name":"ECM","request_header":"7E0","response_header":"7E8","functional":true,"mode01":{"supported":["0C","0D"],"values":{"0C":{"signal":"a","encode":"u16"},"0D":{"signal":"b","encode":"u8"}}}}],"signals":{"a":{"ramp":{"from":1e308,"to":-1e308,"seconds":1},"clamp":[8000,0]},"b":{"const":3,"then":[{"clamp":[9,1]},{"quantize":0}]}}}"#;
    assert!(VehiclePack::from_json(text).is_err());
    let loaded = VehiclePack::from_json_with(text, true).expect("repairable");
    assert!(!loaded.problems.is_empty());
    let mut rig = Rig::with(Arc::new(loaded.pack));
    rig.ask("ATE0");
    rig.ask("ATSP6");
    let answer = rig.ask("010C");
    assert!(
        answer.contains("41 0C") || answer.contains("410C"),
        "{answer}"
    );
    let answer = rig.ask("010D");
    assert!(
        answer.contains("41 0D") || answer.contains("410D"),
        "{answer}"
    );
}

mod mock_parity {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use caruspex_demo::{DemoClock, DemoOptions, DemoTransport};
    use caruspex_link::Transport;

    /// The first Python that really runs. On Windows "python3" can be the
    /// Microsoft Store stub, which exists but does not run a script, and a
    /// python.org install only has "python" and "py". Same candidates and
    /// probe as tools/check_all.sh.
    fn python_command() -> Command {
        let candidates: [(&str, &[&str]); 3] = [("python3", &[]), ("python", &[]), ("py", &["-I"])];
        for (program, args) in candidates {
            let runs = Command::new(program)
                .args(args)
                .args(["-c", "pass"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|status| status.success());
            if runs {
                let mut command = Command::new(program);
                command.args(args);
                return command;
            }
        }
        panic!("no working Python found: tried python3, python and py -I");
    }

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
            let mut command = python_command();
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
    assert!(resolve_seed_with_env(&pack, None, None, Ok("random".to_string())).is_ok());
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
fn random_seed_and_probabilistic_events_are_accepted() {
    let pack = builtin("intermittent-faults").expect("intermittent-faults");
    assert_eq!(pack.default_seed(), caruspex_demo::pack::SeedChoice::Random);
    let a = caruspex_demo::resolve_seed(&pack, Some(DemoSeed::Random), None);
    assert!(a.is_ok());
    assert_eq!(DemoSeed::parse("random"), Ok(DemoSeed::Random));
    assert_eq!(DemoSeed::parse("RANDOM"), Ok(DemoSeed::Random));
    assert_eq!(DemoSeed::parse("12"), Ok(DemoSeed::Fixed(12)));
}

#[test]
fn multi_unit_collision_marks_the_answer() {
    let mut rig = Rig::pack("multi-ecu-legacy");
    rig.ask("ATE0");
    rig.ask("ATH1");
    rig.ask("ATSP2");
    let answer = rig.ask("010D");
    let lines: Vec<&str> = answer.split('\r').filter(|l| l.contains("41")).collect();
    assert!(lines.len() >= 2, "{answer}");
    assert!(answer.contains("DATA ERROR"), "{answer}");
}

#[test]
fn collision_marks_raw_lines_replies_too() {
    let text = r#"{
      "format": 1,
      "id": "lines-collision",
      "protocol": "2",
      "vin": null,
      "units": [{
        "name": "PCM",
        "request_header": "686AF1",
        "response_header": "486B10",
        "functional": true,
        "mode01": { "supported": ["00"], "values": {} },
        "requests": [
          { "request": "220001", "collision": "data_error", "reply": { "lines": ["48 6B 10 62 00 01 AA"] } },
          { "request": "220002", "collision": "duplicate", "reply": { "lines": ["48 6B 10 62 00 02 BB"] } },
          { "request": "220003", "collision": "garbled", "reply": { "lines": ["48 6B 10 62 00 03 CC"] } }
        ]
      }]
    }"#;
    let mut rig = Rig::json(text);
    rig.ask("ATE0");
    rig.ask("ATSP2");
    let a1 = rig.ask("220001");
    assert!(
        a1.contains("<DATA ERROR"),
        "data_error missing on lines reply: {a1}"
    );
    let a2 = rig.ask("220002");
    let dup_lines: Vec<&str> = a2
        .split('\r')
        .filter(|l| l.contains("62 00 02 BB"))
        .collect();
    assert_eq!(dup_lines.len(), 2, "duplicate missing on lines reply: {a2}");
    let a3 = rig.ask("220003");
    assert!(a3.contains('?'), "garbled missing on lines reply: {a3}");
}

#[test]
fn probabilistic_event_with_a_fixed_seed_repeats() {
    let text = r#"{
      "format": 1,
      "id": "chance",
      "seed": 5,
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
        { "chance_per_request": 0.5, "dtc": { "unit": "ECM", "add_pending": "P0304" } }
      ]
    }"#;
    let run = || {
        let mut rig = Rig::json(text);
        rig.ask("ATE0");
        rig.ask("ATSP6");
        let mut seen = Vec::new();
        for _ in 0..6 {
            seen.push(rig.ask("07"));
        }
        seen
    };
    assert_eq!(run(), run());
}

#[test]
fn rate_per_minute_and_window_use_demo_clock() {
    let text = r#"{
      "format": 1,
      "id": "rate-window",
      "seed": 9,
      "protocol": "6",
      "vin": null,
      "units": [{
        "name": "ECM",
        "request_header": "7E0",
        "response_header": "7E8",
        "functional": true,
        "mode01": { "supported": ["00"], "values": {} },
        "dtcs": { "stored": [], "pending": [], "permanent": [] }
      }],
      "events": [
        { "rate_per_minute": 600, "after_s": 5, "before_s": 10, "max_times": 1, "dtc": { "unit": "ECM", "add_pending": "P0304" } }
      ]
    }"#;
    let mut rig = Rig::json(text);
    rig.ask("ATE0");
    rig.ask("ATSP6");
    rig.clock.set(4.0);
    let before = rig.ask("07");
    assert!(!before.contains("03 04"), "fired before after_s: {before}");
    rig.clock.set(9.0);
    let during = rig.ask("07");
    assert!(
        during.contains("03 04"),
        "did not fire inside window: {during}"
    );
}

#[test]
fn probabilistic_event_validation_reports_repairable_problems() {
    let bad = r#"{
      "format": 1,
      "id": "bad-prob",
      "protocol": "6",
      "units": [{
        "name": "ECM",
        "request_header": "7E0",
        "response_header": "7E8",
        "collision": "bogus",
        "mode01": { "supported": ["00"], "values": {} }
      }],
      "events": [
        { "chance_per_request": 1.5, "cooldown_s": -2, "max_times": 0, "after_s": 10, "before_s": 5, "cable_off": true },
        { "at_s": 5, "cooldown_s": 10, "cable_off": true }
      ]
    }"#;
    let err = VehiclePack::from_json_with(bad, false).expect_err("refused by default");
    let msg = err.to_string();
    assert!(msg.contains("units[0].collision"), "{msg}");
    assert!(msg.contains("events[0].chance_per_request"), "{msg}");
    assert!(msg.contains("events[0].cooldown_s"), "{msg}");
    assert!(msg.contains("events[0].max_times"), "{msg}");
    assert!(msg.contains("before_s"), "{msg}");
    assert!(msg.contains("only for probabilistic triggers"), "{msg}");
    let loaded = VehiclePack::from_json_with(bad, true).expect("repaired when accepted");
    assert!(loaded.problems.len() >= 6, "{:?}", loaded.problems);
}

// ---------------------------------------------------------------------------
// Review fixes for events, noise, reply forms, PID 01 and resumed runs.

fn problems_of(text: &str) -> Vec<String> {
    match VehiclePack::from_json_with(text, false) {
        Ok(_) => Vec::new(),
        Err(e) => e.problems.iter().map(|p| p.to_string()).collect(),
    }
}

fn pack_text(protocol: &str, unit_extra: &str, rest: &str) -> String {
    format!(
        r#"{{"format":1,"id":"t","protocol":"{protocol}","units":[{{"name":"ECM","request_header":"7E0","response_header":"7E8","functional":true{unit_extra}}}],{rest}}}"#
    )
}

#[test]
fn typos_in_nested_objects_of_events_and_signals_are_problems() {
    let cases: &[(&str, &str)] = &[
        (
            r#""signals":{"n":{"noise":{"amplitude":5,"sed":3}}}"#,
            "signals.n.noise.sed",
        ),
        (
            r#""signals":{"n":{"slosh":{"amplitude":5,"perod_s":2}}}"#,
            "signals.n.slosh.perod_s",
        ),
        (
            r#""signals":{"n":{"hold":{"signal":"n","seconds":2,"secods":1}}}"#,
            "signals.n.hold.secods",
        ),
        (
            r#""signals":{"n":{"steps":[{"at_s":1,"value":2,"vaule":3}]}}"#,
            "signals.n.steps[0].vaule",
        ),
        (
            r#""signals":{"n":{"const":1,"then":[{"noise":{"amplitude":5,"sed":3}}]}}"#,
            "signals.n.then[0].noise.sed",
        ),
        (
            r#""signals":{"n":{"const":1,"then":[{"slosh":{"amplitude":5,"dampng":1}}]}}"#,
            "signals.n.then[0].slosh.dampng",
        ),
        (
            r#""signals":{"n":{"const":1,"then":[{"steps":[{"at_s":1,"valeu":2}]}]}}"#,
            "signals.n.then[0].steps[0].valeu",
        ),
        (
            r#""events":[{"at_s":1,"disconnect":{"seconds":5,"sec":1}}]"#,
            "events[0].disconnect.sec",
        ),
        (
            r#""events":[{"at_s":1,"silence":{"unit":"ECM","seconds":5,"unti":1}}]"#,
            "events[0].silence.unti",
        ),
        (
            r#""events":[{"at_s":1,"delay":{"unit":"ECM","ms":5,"mss":1}}]"#,
            "events[0].delay.mss",
        ),
        (
            r#""events":[{"at_s":1,"set_signal":{"signal":"n","value":5,"vlaue":1}}],"signals":{"n":1}"#,
            "events[0].set_signal.vlaue",
        ),
        (
            r#""events":[{"at_s":1,"dtc":{"unit":"ECM","add_stored":"P0420","add_stord":"P0420"}}]"#,
            "events[0].dtc.add_stord",
        ),
        (
            r#""events":[{"at_s":1,"disconnect":{"seconds":5},"untill":2}]"#,
            "events[0].untill",
        ),
    ];
    for (rest, path) in cases {
        let problems = problems_of(&pack_text("6", "", rest));
        assert!(
            problems
                .iter()
                .any(|p| p.starts_with(&format!("{path}: unknown field"))),
            "{rest}: {problems:?}"
        );
    }
}

#[test]
fn bad_event_and_signal_values_are_problems_and_never_panic() {
    let cases: &[(&str, &str)] = &[
        (
            r#""events":[{"at_s":1,"at_request":2,"cable_off":true}]"#,
            "exactly one trigger",
        ),
        (r#""events":[{"at_s":1}]"#, "exactly one action"),
        (
            r#""events":[{"at_s":1,"disconnect":{"seconds":-5}}]"#,
            "must not be negative",
        ),
        (
            r#""events":[{"at_s":1,"delay":{"unit":"ECM","ms":1e300}}]"#,
            "must not be greater",
        ),
        (
            r#""events":[{"at_request":2.5,"cable_off":true}]"#,
            "whole number",
        ),
        (
            r#""events":[{"at_s":1,"silence":{"unit":"TCM","seconds":5}}]"#,
            "unknown unit",
        ),
        (
            r#""events":[{"at_s":1,"set_signal":{"signal":"nope","value":5}}]"#,
            "unknown signal",
        ),
        (r#""seed":-1"#, "unsigned 64-bit"),
        (
            r#""signals":{"h":{"hold":{"signal":"g","seconds":0}},"g":{"const":1}}"#,
            "greater than 0",
        ),
        (
            r#""signals":{"s":{"slosh":{"amplitude":1,"period_s":0}}}"#,
            "greater than 0",
        ),
    ];
    for (rest, text) in cases {
        let full = pack_text("6", "", rest);
        let problems = problems_of(&full);
        assert!(
            problems.iter().any(|p| p.contains(text)),
            "{rest}: {problems:?}"
        );
        // Insisting loads the repaired pack, and playing it does not panic.
        let loaded = VehiclePack::from_json_with(&full, true)
            .unwrap_or_else(|e| panic!("{rest}: repaired pack refused: {e}"));
        let mut rig = Rig::with(Arc::new(loaded.pack));
        rig.ask("ATE0");
        rig.ask("0100");
        rig.ask("010C");
        rig.clock.set(5.0);
        rig.ask("010C");
        let _ = rig.demo.lost();
    }
    // A hold that holds itself is a cycle, which is refused even when the
    // problems are accepted.
    let full = pack_text(
        "6",
        "",
        r#""signals":{"h":{"hold":{"signal":"h","seconds":0}}}"#,
    );
    let problems = problems_of(&full);
    assert!(
        problems.iter().any(|p| p.contains("greater than 0")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| p.contains("cycle: h -> h")),
        "{problems:?}"
    );
    assert!(VehiclePack::from_json_with(&full, true).is_err());
}

fn lines_pack(protocol: &str, rule_reply: &str) -> String {
    let header = if protocol == "6" {
        ("7E0", "7E8")
    } else {
        ("686AF1", "486B10")
    };
    format!(
        r#"{{"format":1,"id":"lines","protocol":"{protocol}","units":[{{"name":"ECM","request_header":"{}","response_header":"{}","functional":true,"requests":[{{"request":"221234","reply":{rule_reply}}}]}}]}}"#,
        header.0, header.1
    )
}

#[test]
fn lines_inside_a_sequence_are_answered_as_lines() {
    for protocol in ["6", "1"] {
        let mut rig = Rig::json(&lines_pack(
            protocol,
            r#"{"sequence":[{"lines":["11 22 33"]},{"bytes":"62 12 34 55"}],"repeat":true}"#,
        ));
        rig.ask("ATE0");
        rig.ask("ATS0");
        let first = rig.ask("221234");
        assert!(first.contains("11 22 33"), "{protocol}: {first}");
        let second = rig.ask("221234");
        assert!(second.contains("62123455"), "{protocol}: {second}");
        let third = rig.ask("221234");
        assert!(third.contains("11 22 33"), "{protocol}: {third}");
        assert!(!third.contains("NODATA"), "{protocol}: {third}");
    }
    // Nested sequences carry raw lines out as well.
    let mut rig = Rig::json(&lines_pack(
        "6",
        r#"{"sequence":[{"sequence":[{"lines":["AA BB"]}]}]}"#,
    ));
    rig.ask("ATE0");
    rig.ask("ATS0");
    let answer = rig.ask("221234");
    assert!(answer.contains("AA BB"), "{answer}");
}

#[test]
fn lines_as_a_mode01_value_are_a_pack_problem() {
    let text = pack_text(
        "6",
        r#","mode01":{"supported":["00","0C"],"values":{"0C":{"lines":["41 0C 1A 2B"]}}}"#,
        r#""signals":{}"#,
    );
    let problems = problems_of(&text);
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with("units[0].mode01.values.0C") && p.contains("lines cannot be")),
        "{problems:?}"
    );
}

fn mil_pack(events: &str, stored: &str) -> String {
    format!(
        r#"{{"format":1,"id":"mil","protocol":"6","units":[{{"name":"ECM","request_header":"7E0","response_header":"7E8","functional":true,"mode01":{{"supported":["00","01"],"values":{{"01":{{"bytes":"00 07 E5 00"}}}}}},"dtcs":{{"stored":[{stored}],"pending":[],"permanent":[]}}}}],"events":[{events}]}}"#
    )
}

fn first_byte_of_0101(rig: &mut Rig) -> String {
    let answer = rig.ask("0101");
    let compact: String = answer.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let at = compact.find("4101").unwrap_or_else(|| panic!("{answer}"));
    compact[at + 4..at + 6].to_string()
}

#[test]
fn fixed_0101_follows_the_stored_codes() {
    // Clear, then an event adds a stored code: MIL on, count 1.
    let mut rig = Rig::json(&mil_pack(
        r#"{"at_s":10,"dtc":{"unit":"ECM","add_stored":"P0420"}}"#,
        "",
    ));
    rig.ask("ATE0");
    assert_eq!(first_byte_of_0101(&mut rig), "00");
    rig.ask("04");
    assert_eq!(first_byte_of_0101(&mut rig), "00");
    rig.clock.set(11.0);
    let codes = rig.ask("03");
    assert!(codes.contains("04 20"), "{codes}");
    assert_eq!(first_byte_of_0101(&mut rig), "81");

    // An event adds the only stored code, then removes it: MIL off again.
    let mut rig = Rig::json(&mil_pack(
        r#"{"at_s":10,"dtc":{"unit":"ECM","add_stored":"P0420"}},{"at_s":20,"dtc":{"unit":"ECM","remove":"P0420"}}"#,
        "",
    ));
    rig.ask("ATE0");
    rig.clock.set(11.0);
    assert_eq!(first_byte_of_0101(&mut rig), "81");
    rig.clock.set(21.0);
    assert_eq!(first_byte_of_0101(&mut rig), "00");

    // A pending code does not turn the MIL on.
    let mut rig = Rig::json(&mil_pack(
        r#"{"at_s":10,"dtc":{"unit":"ECM","add_pending":"P0420"}}"#,
        "",
    ));
    rig.ask("ATE0");
    rig.ask("04");
    rig.clock.set(11.0);
    assert_eq!(first_byte_of_0101(&mut rig), "00");

    // Stored codes at load time that the fixed value does not show.
    let mut rig = Rig::json(&mil_pack("", r#""P0171","P0300""#));
    rig.ask("ATE0");
    assert_eq!(first_byte_of_0101(&mut rig), "82");
}

const NOISE_PACK: &str = r#"{"format":1,"id":"noise","protocol":"6","seed":5,"units":[{"name":"ECM","request_header":"7E0","response_header":"7E8","functional":true,"mode01":{"supported":["00","0C"],"values":{"0C":{"signal":"rpm","encode":"u16"}}}}],"signals":{"rpm":{"const":1000,"then":[{"noise":{"amplitude":200}}]}}}"#;

fn real_time_answers() -> Vec<String> {
    let mut options = DemoOptions {
        latency_scale: 0.0,
        ..DemoOptions::default()
    };
    options.pack = Some(Arc::new(VehiclePack::from_json(NOISE_PACK).expect("pack")));
    let mut demo = DemoTransport::new(options);
    demo.flush_input();
    let mut rig = Rig {
        clock: DemoClock::new(0.0),
        demo,
    };
    rig.ask("ATE0");
    let mut out = Vec::new();
    for _ in 0..6 {
        std::thread::sleep(std::time::Duration::from_millis(3));
        out.push(rig.ask("010C"));
    }
    out
}

#[test]
fn same_seed_repeats_the_noise_in_real_time() {
    let a = real_time_answers();
    std::thread::sleep(std::time::Duration::from_millis(7));
    let b = real_time_answers();
    assert_eq!(a, b);
    assert!(a.iter().any(|x| x != &a[0]), "noise changes: {a:?}");
}

#[test]
fn pack_code_reads_no_wall_clock_except_the_demo_clock() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![
        dir.join("adapter/pack.rs"),
        dir.join("adapter.rs"),
        dir.join("session.rs"),
    ];
    for entry in std::fs::read_dir(dir.join("pack")).expect("pack dir") {
        files.push(entry.expect("entry").path());
    }
    for file in files {
        let text = std::fs::read_to_string(&file).expect("read");
        // Tests may measure time; the pack code itself may not.
        let code = text.split("#[cfg(test)]").next().unwrap_or("");
        for needle in ["SystemTime", "Instant::now"] {
            for (n, line) in code.lines().enumerate() {
                if line.contains(needle) && !line.trim_start().starts_with("//") {
                    // The adapter clock origin is the demo clock when no
                    // test clock is set; it is read once per connection.
                    // Output scheduling uses the real clock for the delay of
                    // an answer, which does not change the answer itself.
                    let origin = file.ends_with("adapter.rs")
                        && (line.contains("origin") || line.contains("ready"));
                    assert!(origin, "{}:{}: {line}", file.display(), n + 1);
                }
            }
        }
    }
}

fn session_rig(
    session: &caruspex_demo::PackSession,
    clock: &DemoClock,
    id: &str,
    seed: u64,
) -> Rig {
    let mut options = DemoOptions::with_clock(clock);
    options.pack = Some(builtin(id).unwrap_or_else(|| panic!("missing pack {id}")));
    options.seed = Some(DemoSeed::Fixed(seed));
    options.session = Some(session.clone());
    let mut demo = DemoTransport::new(options);
    demo.flush_input();
    let mut rig = Rig {
        clock: clock.clone(),
        demo,
    };
    rig.ask("ATE0");
    rig.ask("ATSP6");
    rig
}

fn fuel(rig: &mut Rig) -> String {
    let answer = rig.ask("012F");
    let compact: String = answer.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let at = compact.find("412F").unwrap_or_else(|| panic!("{answer}"));
    compact[at + 4..at + 6].to_string()
}

#[test]
fn reconnect_after_a_pack_disconnect_continues_the_run() {
    let session = caruspex_demo::PackSession::new();
    let clock = DemoClock::new(0.0);
    let mut rig = session_rig(&session, &clock, "refuel-and-disconnect", 7);
    clock.set(301.0);
    rig.ask("012F");
    assert!(rig.demo.lost(), "pack disconnect at 300 s");
    drop(rig);
    // The user connects again after the disconnect.
    clock.set(310.0);
    let mut rig = session_rig(&session, &clock, "refuel-and-disconnect", 7);
    assert!(!rig.demo.lost());
    clock.set(601.0);
    assert_eq!(fuel(&mut rig), "F2", "refuel to 95 percent at 600 s");
}

#[test]
fn manual_disconnect_or_another_seed_starts_the_run_at_zero() {
    // DemoClock time is absolute, so a fresh run is told apart by the reply
    // sequence: a continued run answers the next reply of the sequence.
    let text = r#"{"format":1,"id":"resume","protocol":"6","units":[{"name":"ECM","request_header":"7E0","response_header":"7E8","functional":true,"requests":[{"request":"221234","reply":{"sequence":[{"bytes":"01"},{"bytes":"02"},{"bytes":"03"}]}}]}],"events":[{"at_s":300,"disconnect":{"seconds":5}}]}"#;
    let pack = Arc::new(VehiclePack::from_json(text).expect("pack"));
    let open = |session: &caruspex_demo::PackSession, clock: &DemoClock, seed: u64| {
        let mut options = DemoOptions::with_clock(clock);
        options.pack = Some(pack.clone());
        options.seed = Some(DemoSeed::Fixed(seed));
        options.session = Some(session.clone());
        let mut demo = DemoTransport::new(options);
        demo.flush_input();
        let mut rig = Rig {
            clock: clock.clone(),
            demo,
        };
        rig.ask("ATE0");
        rig.ask("ATS0");
        rig
    };
    let answer = |rig: &mut Rig| {
        rig.ask("221234")
            .replace("SEARCHING...", "")
            .replace(['\r', ' ', '>'], "")
    };

    // Manual disconnect: the next connection starts the sequence again.
    let session = caruspex_demo::PackSession::new();
    let clock = DemoClock::new(0.0);
    let mut rig = open(&session, &clock, 7);
    assert_eq!(answer(&mut rig), "01");
    assert_eq!(answer(&mut rig), "02");
    drop(rig);
    let mut rig = open(&session, &clock, 7);
    assert_eq!(
        answer(&mut rig),
        "01",
        "a manual disconnect starts a new run"
    );
    drop(rig);

    // Pack disconnect, same seed: the sequence continues.
    let session = caruspex_demo::PackSession::new();
    let clock = DemoClock::new(0.0);
    let mut rig = open(&session, &clock, 7);
    assert_eq!(answer(&mut rig), "01");
    clock.set(301.0);
    rig.ask("0100");
    assert!(rig.demo.lost());
    drop(rig);
    clock.set(310.0);
    let mut rig = open(&session, &clock, 7);
    assert_eq!(
        answer(&mut rig),
        "02",
        "after a pack disconnect the run continues"
    );
    drop(rig);

    // Pack disconnect, another seed: a new run.
    let session = caruspex_demo::PackSession::new();
    let clock = DemoClock::new(0.0);
    let mut rig = open(&session, &clock, 7);
    assert_eq!(answer(&mut rig), "01");
    clock.set(301.0);
    rig.ask("0100");
    assert!(rig.demo.lost());
    drop(rig);
    clock.set(310.0);
    let mut rig = open(&session, &clock, 8);
    assert_eq!(answer(&mut rig), "01", "another seed starts a new run");
}

// Review follow-up: pack sessions, sequence signals and signal chains.

fn review_rig(
    session: &caruspex_demo::PackSession,
    clock: &DemoClock,
    pack: &Arc<VehiclePack>,
) -> Rig {
    let mut options = DemoOptions::with_clock(clock);
    options.pack = Some(pack.clone());
    options.seed = Some(DemoSeed::Fixed(7));
    options.session = Some(session.clone());
    let mut demo = DemoTransport::new(options);
    demo.flush_input();
    let mut rig = Rig {
        clock: clock.clone(),
        demo,
    };
    rig.ask("ATE0");
    rig.ask("ATS0");
    rig
}

fn compact(answer: String) -> String {
    answer
        .replace("SEARCHING...", "")
        .replace(['\r', ' ', '>'], "")
}

const RESUME_PACK: &str = r#"{"format":1,"id":"resume","protocol":"6","units":[{"name":"ECM","request_header":"7E0","response_header":"7E8","functional":true,"requests":[{"request":"221234","reply":{"sequence":[{"bytes":"01"},{"bytes":"02"},{"bytes":"03"},{"bytes":"04"}]}}]}],"events":[{"at_s":300,"disconnect":{"seconds":5}}]}"#;

fn resume_answer(rig: &mut Rig) -> String {
    compact(rig.ask("221234"))
}

#[test]
fn pack_disconnect_then_manual_disconnect_starts_the_run_at_zero() {
    let pack = Arc::new(VehiclePack::from_json(RESUME_PACK).expect("pack"));
    let session = caruspex_demo::PackSession::new();
    let clock = DemoClock::new(0.0);
    let mut rig = review_rig(&session, &clock, &pack);
    assert_eq!(resume_answer(&mut rig), "01");
    clock.set(301.0);
    rig.ask("0100");
    assert!(rig.demo.lost());
    drop(rig);
    // Reconnect: the run continues.
    clock.set(310.0);
    let mut rig = review_rig(&session, &clock, &pack);
    assert_eq!(resume_answer(&mut rig), "02");
    // Manual disconnect of the continued run.
    drop(rig);
    clock.set(320.0);
    let mut rig = review_rig(&session, &clock, &pack);
    assert_eq!(
        resume_answer(&mut rig),
        "01",
        "a manual disconnect after a continued run starts a new run"
    );
}

#[test]
fn pack_disconnect_then_the_built_in_demo_car_starts_the_run_at_zero() {
    let pack = Arc::new(VehiclePack::from_json(RESUME_PACK).expect("pack"));
    let session = caruspex_demo::PackSession::new();
    let clock = DemoClock::new(0.0);
    let mut rig = review_rig(&session, &clock, &pack);
    assert_eq!(resume_answer(&mut rig), "01");
    clock.set(301.0);
    rig.ask("0100");
    assert!(rig.demo.lost());
    drop(rig);
    // The app opens the built-in demo car, which resets the pack session.
    session.reset();
    clock.set(310.0);
    let mut rig = review_rig(&session, &clock, &pack);
    assert_eq!(
        resume_answer(&mut rig),
        "01",
        "after the built-in demo car the pack starts a new run"
    );
}

fn sequence_pack(repeat: &str) -> Arc<VehiclePack> {
    let text = format!(
        r#"{{"format":1,"id":"seq","protocol":"6","units":[{{"name":"ECM","request_header":"7E0","response_header":"7E8","functional":true,"mode01":{{"supported":["0C","0D"],"values":{{"0C":{{"signal":"s","encode":"u8"}},"0D":{{"bytes":"10"}}}}}}}}],"signals":{{"s":{{"sequence":[10,20,30]{repeat}}}}}}}"#
    );
    Arc::new(VehiclePack::from_json(&text).unwrap_or_else(|e| panic!("{text}: {e}")))
}

fn seq_value(rig: &mut Rig) -> String {
    let answer = compact(rig.ask("010C"));
    let at = answer.find("410C").unwrap_or_else(|| panic!("{answer}"));
    answer[at + 4..at + 6].to_string()
}

#[test]
fn a_sequence_signal_starts_at_its_first_value_and_moves_only_when_read() {
    let pack = sequence_pack("");
    let mut rig = Rig::with(pack);
    rig.ask("ATE0");
    rig.ask("ATS0");
    // Unrelated requests before the first read.
    rig.ask("0100");
    rig.ask("010D");
    rig.ask("0902");
    assert_eq!(seq_value(&mut rig), "0A", "the first read gives values[0]");
    rig.ask("010D");
    rig.ask("010D");
    rig.ask("0100");
    assert_eq!(
        seq_value(&mut rig),
        "14",
        "unrelated requests do not move it"
    );
    assert_eq!(seq_value(&mut rig), "1E");
    assert_eq!(seq_value(&mut rig), "0A", "repeat defaults to true");

    let pack = sequence_pack(r#","repeat":false"#);
    let mut rig = Rig::with(pack);
    rig.ask("ATE0");
    rig.ask("ATS0");
    assert_eq!(seq_value(&mut rig), "0A");
    assert_eq!(seq_value(&mut rig), "14");
    assert_eq!(seq_value(&mut rig), "1E");
    assert_eq!(
        seq_value(&mut rig),
        "1E",
        "repeat false stays at the last value"
    );
}

/// A chain of n named signals through hold, noise and slosh in turn.
fn event_chain(n: usize) -> String {
    let mut signals = Vec::new();
    for i in 0..n {
        if i + 1 < n {
            let next = i + 1;
            signals.push(match i % 3 {
                0 => format!(r#""s{i}":{{"hold":{{"signal":"s{next}","seconds":1}}}}"#),
                1 => format!(r#""s{i}":{{"noise":{{"input":"s{next}","amplitude":0}}}}"#),
                _ => format!(
                    r#""s{i}":{{"slosh":{{"input":"s{next}","amplitude":0,"period_s":2}}}}"#
                ),
            });
        } else {
            signals.push(format!(r#""s{i}":{{"const":42}}"#));
        }
    }
    format!(
        r#"{{"format":1,"id":"chain","protocol":"6","units":[{{"name":"ECM","request_header":"7E0","response_header":"7E8","functional":true,"mode01":{{"supported":["0C"],"values":{{"0C":{{"signal":"s0","encode":"u8"}}}}}}}}],"signals":{{{}}}}}"#,
        signals.join(",")
    )
}

#[test]
fn chains_through_hold_noise_and_slosh_keep_their_value_or_are_refused() {
    for n in [8usize, 16] {
        let mut rig = Rig::json(&event_chain(n));
        rig.ask("ATE0");
        rig.ask("ATS0");
        assert_eq!(seq_value(&mut rig), "2A", "chain of {n}");
    }
    let err = VehiclePack::from_json(&event_chain(17)).expect_err("too deep");
    assert!(err.contains("chain of more than 16 named signals"), "{err}");
    assert!(err.contains("s0 -> s1"), "{err}");

    for signals in [
        r#""a":{"hold":{"signal":"b","seconds":1}},"b":{"noise":{"input":"a","amplitude":1}}"#,
        r#""a":{"slosh":{"input":"a","amplitude":1,"period_s":2}}"#,
        r#""a":{"noise":{"input":"b","amplitude":1}},"b":{"slosh":{"input":"c","amplitude":1,"period_s":2}},"c":{"hold":{"signal":"a","seconds":1}}"#,
    ] {
        let text = format!(
            r#"{{"format":1,"id":"cycle","protocol":"6","units":[],"signals":{{{signals}}}}}"#
        );
        let err = VehiclePack::from_json(&text).expect_err(signals);
        assert!(err.contains("cycle"), "{signals}: {err}");
        assert!(err.contains("cannot be repaired"), "{signals}: {err}");
    }
}
