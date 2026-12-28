//! Property tests of the line protocols: KWP1281, KWP2000 and BMW's K-line
//! over a line that loses, changes or invents bytes, units that answer with
//! any bytes at all, and SAE J1939 on a bus full of rubbish. Nothing may
//! panic or read for ever, and a protocol with a checksum must never turn a
//! disturbed byte into another list of faults. Normal `cargo test` with a
//! fixed seed; PROPTEST_CASES raises the number of cases.

mod common;

use caruspex_demo::bmw::{BmwCar, BmwSimLine};
use caruspex_link::timing::use_virtual_clock;
use caruspex_link::{BusFrame, ByteStream, FrameLink, LineParity};
use caruspex_protocols::j1939::J1939Session;
use caruspex_protocols::kwp1281::{Ecu, Kwp1281};
use caruspex_protocols::kwp2000::{Kwp2000, wake_up_kline};
use caruspex_protocols::vag_kline::VagKLine;
use caruspex_protocols::{BmwKLine, BmwProtocol};
use common::fake_ecu::FakeEcu;
use common::fake_ecu2000::FakeEcu2000;
use proptest::prelude::*;
use proptest::test_runner::RngSeed;

/// What happens to one byte on its way to the tester.
#[derive(Clone, Copy, Debug)]
enum Damage {
    Lost,
    /// These bits are turned over.
    Changed(u8),
    /// This byte comes in front of it.
    Extra(u8),
}

/// Far more bytes than any of these conversations has.
const MOST_READS: usize = 200_000;

/// A line that damages the bytes at some places of the conversation.
struct Disturbed<S> {
    inner: S,
    /// Number of the read, from the smallest, and what happens there.
    damage: Vec<(usize, Damage)>,
    heard: usize,
    reads: usize,
    held: Option<u8>,
}

impl<S: ByteStream> Disturbed<S> {
    fn new(inner: S, mut damage: Vec<(usize, Damage)>) -> Self {
        damage.sort_by_key(|d| std::cmp::Reverse(d.0));
        Self {
            inner,
            damage,
            heard: 0,
            reads: 0,
            held: None,
        }
    }
}

impl<S: ByteStream> ByteStream for Disturbed<S> {
    fn write_byte(&mut self, value: u8) -> bool {
        self.inner.write_byte(value)
    }
    fn read_byte(&mut self, timeout_ms: u64) -> Option<u8> {
        self.reads += 1;
        assert!(self.reads < MOST_READS, "reads for ever");
        if let Some(byte) = self.held.take() {
            return Some(byte);
        }
        let byte = self.inner.read_byte(timeout_ms)?;
        let at = self.heard;
        self.heard += 1;
        if self.damage.last().is_none_or(|d| d.0 > at) {
            return Some(byte);
        }
        match self.damage.pop().map(|d| d.1) {
            Some(Damage::Lost) => self.inner.read_byte(timeout_ms),
            Some(Damage::Changed(bits)) => Some(byte ^ bits),
            Some(Damage::Extra(first)) => {
                self.held = Some(byte);
                Some(first)
            }
            None => Some(byte),
        }
    }
    fn slow_init(&mut self, address: u8) -> bool {
        self.inner.slow_init(address)
    }
    fn echoes_own_bytes(&self) -> bool {
        self.inner.echoes_own_bytes()
    }
    fn fast_init(&mut self, start: &[u8]) -> Option<Vec<u8>> {
        self.inner.fast_init(start)
    }
    fn set_line(&mut self, baud: u32, parity: LineParity) -> bool {
        self.inner.set_line(baud, parity)
    }
}

/// A line that only says these bytes, whatever is asked.
struct Rubbish {
    bytes: Vec<u8>,
    next: usize,
    echo: bool,
}

impl ByteStream for Rubbish {
    fn write_byte(&mut self, _value: u8) -> bool {
        true
    }
    fn read_byte(&mut self, _timeout_ms: u64) -> Option<u8> {
        let byte = self.bytes.get(self.next).copied();
        self.next += 1;
        assert!(self.next < MOST_READS, "reads for ever");
        byte
    }
    fn slow_init(&mut self, _address: u8) -> bool {
        true
    }
    fn echoes_own_bytes(&self) -> bool {
        self.echo
    }
    fn fast_init(&mut self, _start: &[u8]) -> Option<Vec<u8>> {
        let end = (self.next + 7).min(self.bytes.len());
        let start = self.next.min(end);
        self.next = end;
        Some(self.bytes[start..end].to_vec())
    }
    fn set_line(&mut self, _baud: u32, _parity: LineParity) -> bool {
        true
    }
}

fn damage() -> impl Strategy<Value = Damage> {
    prop_oneof![
        Just(Damage::Lost),
        (1u8..=255).prop_map(Damage::Changed),
        any::<u8>().prop_map(Damage::Extra),
    ]
}

fn bytes(most: usize) -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..most)
}

/// Codes and status of a fault list, in the order of the unit.
fn plain(faults: &[caruspex_protocols::kwp1281::Kwp1281Fault]) -> Vec<(i32, u8)> {
    faults.iter().map(|f| (f.code, f.status)).collect()
}

/// A bus on which some of these frames are heard in every wait.
struct RubbishBus {
    frames: Vec<BusFrame>,
    next: usize,
    waits: usize,
}

impl FrameLink for RubbishBus {
    fn exchange(
        &mut self,
        _send: Option<&BusFrame>,
        _listen_ms: u64,
        seen: &mut dyn FnMut(&BusFrame) -> bool,
    ) -> Result<(), String> {
        self.waits += 1;
        assert!(self.waits < MOST_READS, "asks for ever");
        for _ in 0..self.frames.len().min(9) {
            let frame = &self.frames[self.next % self.frames.len()];
            self.next += 1;
            if seen(frame) {
                break;
            }
        }
        Ok(())
    }
    fn name(&self) -> String {
        "fuzz".into()
    }
}

/// Groups that carry faults, names, counters, acknowledgements and address
/// claims, and the two of the transport protocol.
const GROUPS: [u32; 14] = [
    0xFECA, 0xFECB, 0xFEEC, 0xFEEB, 0xFEDA, 0xFEE5, 0xE800, 0xEE00, 0xFECE, 0xC100, 0xD000, 0xFECC,
    0xFED3, 0xF004,
];

fn bus_frame() -> impl Strategy<Value = BusFrame> {
    let source = prop_oneof![Just(0x00u8), Just(0x03), Just(0xF9), any::<u8>()];
    let target = prop_oneof![Just(0xFFu8), Just(0xF9), any::<u8>()];
    let group = prop::sample::select(&GROUPS[..]);
    // An announcement of a longer message, right or wrong.
    let announced = (
        prop::sample::select(vec![16u8, 17, 19, 32, 255, 0]),
        prop_oneof![0u16..40, any::<u16>()],
        prop_oneof![0u8..7, any::<u8>()],
        any::<u8>(),
        group.clone(),
    )
        .prop_map(|(control, size, packets, most, group)| {
            let [lo, hi] = size.to_le_bytes();
            let g = group.to_le_bytes();
            (0xEC, vec![control, lo, hi, packets, most, g[0], g[1], g[2]])
        });
    let packet = (0u8..8, prop::collection::vec(any::<u8>(), 0..8)).prop_map(|(n, mut data)| {
        data.insert(0, n);
        (0xEB, data)
    });
    let single = (group, prop::collection::vec(any::<u8>(), 0..9));
    prop_oneof![
        3 => (announced, source.clone(), target.clone()).prop_map(|((pf, data), s, t)| BusFrame {
            id: (6 << 26) | (pf << 16) | (u32::from(t) << 8) | u32::from(s),
            data,
        }),
        6 => (packet, source.clone(), target.clone()).prop_map(|((pf, data), s, t)| BusFrame {
            id: (6 << 26) | (pf << 16) | (u32::from(t) << 8) | u32::from(s),
            data,
        }),
        4 => (single, source, target).prop_map(|((group, data), s, t)| BusFrame {
            id: (6 << 26)
                | (group << 8)
                | if group < 0xF000 { u32::from(t) << 8 } else { 0 }
                | u32::from(s),
            data,
        }),
        1 => (0u32..1 << 29, prop::collection::vec(any::<u8>(), 0..9))
            .prop_map(|(id, data)| BusFrame { id, data }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(256),
        rng_seed: RngSeed::Fixed(0x0CA2_05BE),
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn a_kwp1281_unit_may_say_anything(
        faults in bytes(60), group in bytes(40), header in bytes(24), body in bytes(12),
        adaptation in prop::option::of((any::<u8>(), bytes(20))),
        list in prop::option::of(bytes(30)),
        hits in prop::collection::vec((0usize..600, damage()), 0..4),
    ) {
        use_virtual_clock(true);
        let mut ecu = FakeEcu::default();
        ecu.fault_payload = faults;
        ecu.group_payload = group;
        ecu.group_header = header;
        ecu.group_body = body;
        ecu.adaptation_reply = adaptation;
        ecu.list_after_clear = list;
        let mut unit = Kwp1281::new(Disturbed::new(ecu, hits), None);
        for _ in 0..2 {
            if unit.connect(Ecu::Engine).is_err() {
                continue;
            }
            let _ = unit.read_faults();
            let _ = unit.read_group(1);
            let _ = unit.read_group(2);
            let _ = unit.basic_setting(60);
            let _ = unit.read_adaptation(1);
            let _ = unit.actuator_test();
            let _ = unit.clear_faults();
            let _ = unit.keep_alive();
            unit.disconnect();
        }
        use_virtual_clock(false);
    }

    #[test]
    fn a_kwp2000_unit_may_say_anything(
        faults in bytes(60), count in any::<Option<u8>>(), group in bytes(50),
        more in prop::collection::vec((prop::sample::select(vec![0x10u8, 0x14, 0x18, 0x1A, 0x21]), bytes(20)), 0..3),
        hits in prop::collection::vec((0usize..500, damage()), 0..4),
    ) {
        use_virtual_clock(true);
        let mut ecu = FakeEcu2000::default();
        ecu.faults = faults;
        ecu.fault_count = count;
        ecu.group_payload = group;
        ecu.more_messages = more;
        let mut unit = VagKLine::new(Disturbed::new(ecu, hits), None);
        if unit.connect(Ecu::Engine).is_ok() {
            let _ = unit.read_faults();
            let _ = unit.read_group(1);
            let _ = unit.basic_setting(60);
            let _ = unit.clear_faults();
            let _ = unit.keep_alive();
            unit.disconnect();
        }
        use_virtual_clock(false);
    }

    #[test]
    fn a_disturbed_byte_never_makes_another_kwp2000_fault_list(at in 0usize..80, what in damage()) {
        use_virtual_clock(true);
        let mut ecu = FakeEcu2000::default();
        let (key1, key2, _) = wake_up_kline(&mut ecu, Ecu::Engine, None).expect("awake");
        let mut unit = Kwp2000::new(Disturbed::new(ecu, Vec::new()), None);
        unit.start(Ecu::Engine, key1, key2).expect("started");
        let truth = plain(&unit.read_faults().expect("clean line"));
        prop_assert_eq!(truth.len(), 2);
        let line = unit.stream_mut();
        line.damage = vec![(line.heard + at, what)];
        for _ in 0..3 {
            if let Ok(faults) = unit.read_faults() {
                prop_assert_eq!(plain(&faults), truth.clone());
            }
        }
        use_virtual_clock(false);
    }

    #[test]
    fn a_disturbed_byte_never_makes_another_bmw_fault_list(at in 0usize..160, what in damage(), car in 0usize..3) {
        use_virtual_clock(true);
        let (car, protocol) = [
            (BmwCar::E46, BmwProtocol::Ds2),
            (BmwCar::E60, BmwProtocol::Kwp2000),
            (BmwCar::E60Fast, BmwProtocol::BmwFast),
        ][car];
        let sim = BmwSimLine::new(car);
        let mut clean = BmwKLine::new(sim.connect(), None);
        let truth = clean.probe(protocol, 0x12).expect("clean line").expect("fitted");
        prop_assert!(truth.faults_read && truth.faults.len() == 2);
        let mut link = BmwKLine::new(Disturbed::new(sim.connect(), vec![(at, what)]), None);
        for _ in 0..2 {
            if let Ok(Some(unit)) = link.probe(protocol, 0x12)
                && unit.faults_read
            {
                prop_assert_eq!(&unit.faults, &truth.faults);
            }
        }
        use_virtual_clock(false);
    }

    #[test]
    fn a_line_of_rubbish_ends_every_k_line_protocol(noise in bytes(400), echo in any::<bool>()) {
        use_virtual_clock(true);
        let line = || Rubbish { bytes: noise.clone(), next: 0, echo };
        let mut vag = VagKLine::new(line(), None);
        if vag.connect(Ecu::Engine).is_ok() {
            let _ = vag.read_faults();
            let _ = vag.read_group(3);
        }
        // Past the wake-up, which such a line hardly ever gets through.
        let mut unit = Kwp2000::new(line(), None);
        let _ = unit.start(Ecu::Engine, 0xEF, 0x8F);
        let _ = unit.read_faults();
        for protocol in [BmwProtocol::Ds2, BmwProtocol::Kwp2000, BmwProtocol::BmwFast] {
            let mut link = BmwKLine::new(line(), None);
            let _ = link.probe(protocol, 0x12);
            let _ = link.clear_and_check(protocol, 0x12);
        }
        use_virtual_clock(false);
    }

    #[test]
    fn a_truck_may_say_anything(frames in prop::collection::vec(bus_frame(), 0..120)) {
        use_virtual_clock(true);
        let mut bus = RubbishBus { frames, next: 0, waits: 0 };
        let mut session = J1939Session::new();
        let _ = session.listen(&mut bus, 100);
        let _ = session.active_faults(&mut bus);
        let _ = session.previous_faults(&mut bus);
        let _ = session.read_vins(&mut bus);
        let _ = session.read_usage(&mut bus);
        let _ = session.component_ids(&mut bus);
        let _ = session.software_ids(&mut bus);
        let _ = session.read_counters(&mut bus);
        let _ = session.clear_active(&mut bus);
        let _ = session.clear_previous(&mut bus);
        let _ = session.units();
        let _ = session.values();
        use_virtual_clock(false);
    }
}
