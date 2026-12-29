//! The port behind a K-line cable. On the desktop that is a serial port of
//! the system ([`Serial`]); on Android the app brings its own, because the
//! system has no port for a USB cable there.

use crate::kline_stream::wake_up_bits;
use crate::serial::Serial;
use crate::transport::LineParity;

/// 5 baud: 200 ms per bit.
pub(crate) const BIT_US: u64 = 200_000;

/// One switch of the break line in a pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BreakStep {
    /// When to switch, from the start of the pattern.
    pub at_us: u64,
    /// Pull the line low (`true`) or release it.
    pub low: bool,
}

/// How a pattern went, times from its start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BreakReport {
    /// Per switch: when the call began and when it returned.
    pub calls: Vec<(u64, u64)>,
    /// The end of the pattern.
    pub end_us: u64,
    /// How long ago the end was when the report was made.
    pub since_end_us: u64,
    /// Bytes heard during the pattern, already taken out of the input.
    pub echo: usize,
    /// Every switch worked.
    pub ok: bool,
}

/// What the K-line protocols need of a port: bytes, the break line and the
/// baud rate.
pub trait KLinePort: Send {
    fn is_open(&self) -> bool;
    fn write(&mut self, data: &[u8]) -> bool;
    /// What arrives within `timeout_ms`, returns as soon as something came.
    fn read(&mut self, timeout_ms: u64) -> Vec<u8>;
    fn flush_input(&mut self);
    /// Pulls the transmit line low (`true`) or releases it.
    fn set_break(&mut self, active: bool) -> bool;
    fn change_baud(&mut self, baud: u32) -> bool;
    fn baud(&self) -> u32;
    fn set_parity(&mut self, parity: LineParity) -> bool;
    /// The cable is known to be gone.
    fn lost(&self) -> bool {
        false
    }
    /// The port switches a whole pattern by its own clock, because single
    /// calls would take too long to be on time.
    fn clocks_breaks(&self) -> bool {
        false
    }
    /// Runs a pattern of `total_us` and drops what was heard meanwhile, so
    /// the first byte read afterwards comes from the control unit. Only for
    /// a port that [`Self::clocks_breaks`].
    fn clock_breaks(&mut self, _steps: &[BreakStep], _total_us: u64) -> BreakReport {
        BreakReport::default()
    }
}

impl KLinePort for Serial {
    fn is_open(&self) -> bool {
        Serial::is_open(self)
    }
    fn write(&mut self, data: &[u8]) -> bool {
        Serial::write(self, data)
    }
    fn read(&mut self, timeout_ms: u64) -> Vec<u8> {
        Serial::read(self, timeout_ms)
    }
    fn flush_input(&mut self) {
        Serial::flush_input(self)
    }
    fn set_break(&mut self, active: bool) -> bool {
        Serial::set_break(self, active)
    }
    fn change_baud(&mut self, baud: u32) -> bool {
        Serial::change_baud(self, baud)
    }
    fn baud(&self) -> u32 {
        Serial::baud(self)
    }
    fn set_parity(&mut self, parity: LineParity) -> bool {
        Serial::set_parity(self, parity)
    }
    fn lost(&self) -> bool {
        Serial::lost(self)
    }
}

/// The switches of a 5-baud address. Bits with the level of the one before
/// need none. `lead_us` says how much earlier a switch to a one or a zero
/// starts; the address itself begins `start_us` into the pattern.
pub(crate) fn address_steps(
    address: u8,
    start_us: u64,
    lead_us: impl Fn(bool) -> u64,
) -> Vec<BreakStep> {
    let mut level = true;
    let mut steps = Vec::with_capacity(10);
    for (index, one) in wake_up_bits(address).into_iter().enumerate() {
        if one == level {
            continue;
        }
        level = one;
        steps.push(BreakStep {
            at_us: (start_us + index as u64 * BIT_US).saturating_sub(lead_us(one)),
            low: !one,
        });
    }
    steps
}

/// A port that clocks patterns itself, for the tests of both streams.
#[cfg(test)]
pub(crate) mod fake {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Default)]
    pub(crate) struct Seen {
        pub calls: Vec<String>,
        pub steps: Vec<BreakStep>,
        pub total_us: u64,
    }

    pub(crate) struct ClockedPort {
        pub seen: Arc<Mutex<Seen>>,
        pub baud: u32,
        pub answer: Vec<u8>,
        pub works: bool,
    }

    impl ClockedPort {
        pub(crate) fn new(answer: &[u8], works: bool) -> (Self, Arc<Mutex<Seen>>) {
            let seen = Arc::new(Mutex::new(Seen::default()));
            let port = Self {
                seen: seen.clone(),
                baud: 9600,
                answer: answer.to_vec(),
                works,
            };
            (port, seen)
        }
        fn note(&self, call: &str) {
            self.seen.lock().unwrap().calls.push(call.into());
        }
    }

    impl KLinePort for ClockedPort {
        fn is_open(&self) -> bool {
            true
        }
        fn write(&mut self, _data: &[u8]) -> bool {
            true
        }
        fn read(&mut self, _timeout_ms: u64) -> Vec<u8> {
            std::mem::take(&mut self.answer)
        }
        fn flush_input(&mut self) {
            self.note("flush");
        }
        fn set_break(&mut self, active: bool) -> bool {
            self.note(if active { "low" } else { "high" });
            true
        }
        fn change_baud(&mut self, baud: u32) -> bool {
            self.note("baud");
            self.baud = baud;
            true
        }
        fn baud(&self) -> u32 {
            self.baud
        }
        fn set_parity(&mut self, parity: LineParity) -> bool {
            parity == LineParity::None
        }
        fn clocks_breaks(&self) -> bool {
            true
        }
        fn clock_breaks(&mut self, steps: &[BreakStep], total_us: u64) -> BreakReport {
            self.note("clock");
            let mut seen = self.seen.lock().unwrap();
            seen.steps = steps.to_vec();
            seen.total_us = total_us;
            BreakReport {
                // Every call takes 2 ms.
                calls: steps.iter().map(|s| (s.at_us, s.at_us + 2_000)).collect(),
                end_us: total_us,
                since_end_us: 0,
                echo: 3,
                ok: self.works,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_address_needs_four_switches() {
        // 0x01: start 0, 1, six zeros, parity 0, stop 1.
        let steps = address_steps(0x01, 0, |_| 0);
        let expected = [
            (0, true),
            (200_000, false),
            (400_000, true),
            (1_800_000, false),
        ];
        assert_eq!(
            steps.iter().map(|s| (s.at_us, s.low)).collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn a_lead_starts_the_switch_earlier() {
        let steps = address_steps(0x01, 5_000, |one| if one { 1_000 } else { 5_000 });
        assert_eq!(steps[0].at_us, 0);
        assert_eq!(steps[1].at_us, 204_000);
    }
}
