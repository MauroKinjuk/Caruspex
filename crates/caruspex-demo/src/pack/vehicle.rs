//! The runtime of a vehicle pack: requests and signals.

use std::sync::Arc;

use super::model::*;
use super::signal::{SignalCtx, encode_value, eval_named};
use crate::codec::{put_dtc, support_mask};

#[derive(Clone, Debug)]
pub enum Source {
    Can11(u16),
    Can29(u32),
    Legacy([u8; 3]),
}

#[derive(Clone, Debug)]
pub struct BusReply {
    pub source: Source,
    pub payload: Vec<u8>,
}

#[derive(Clone, Debug)]
struct UnitState {
    stored: Vec<String>,
    pending: Vec<String>,
    permanent: Vec<String>,
    /// Mode 04 was received: a fixed PID 01 value then shows MIL off and
    /// no stored codes, as the fault memory is empty.
    cleared: bool,
}

#[derive(Clone, Debug)]
pub struct PackRuntime {
    pub pack: Arc<VehiclePack>,
    units: Vec<UnitState>,
    pub opened_protocol: Option<Protocol>,
    pub bus_init_sent: bool,
    engine_start: f64,
}

impl PackRuntime {
    pub fn new(pack: Arc<VehiclePack>, engine_start: f64) -> Self {
        let units = pack
            .units
            .iter()
            .map(|u| UnitState {
                stored: u.dtcs.stored.clone(),
                pending: u.dtcs.pending.clone(),
                permanent: u.dtcs.permanent.clone(),
                cleared: false,
            })
            .collect();
        PackRuntime {
            pack,
            units,
            opened_protocol: None,
            bus_init_sent: false,
            engine_start,
        }
    }

    /// The protocol the adapter opened, or the pack's first protocol.
    fn active_protocol(&self) -> Protocol {
        self.opened_protocol.unwrap_or_else(|| self.pack.protocol())
    }

    fn ctx(&self, t: f64) -> SignalCtx<'_> {
        SignalCtx {
            t,
            engine_start: self.engine_start,
            signals: &self.pack.signals,
        }
    }

    fn signal(&self, name: &str, t: f64) -> f64 {
        eval_named(name, &self.ctx(t), 0)
    }

    fn render_reply(&self, reply: &Reply, t: f64) -> Option<Vec<u8>> {
        match reply {
            Reply::Bytes(b) | Reply::Negative(b) => Some(b.clone()),
            Reply::NoData | Reply::None => None,
            Reply::Signal {
                prefix,
                signal,
                encode,
            } => {
                let value = self.signal(signal, t);
                let mut out = prefix.clone();
                out.extend(encode_value(value, *encode));
                Some(out)
            }
        }
    }

    fn source_of(&self, protocol: Protocol, unit: &Unit) -> Source {
        if protocol.is_legacy() {
            let mut h = [0u8; 3];
            for (i, b) in unit.response_header.iter().take(3).enumerate() {
                h[i] = *b;
            }
            Source::Legacy(h)
        } else if protocol.is_can29() {
            let mut id = 0u32;
            for b in &unit.response_header {
                id = (id << 8) | *b as u32;
            }
            Source::Can29(id)
        } else {
            let mut id = 0u16;
            for b in &unit.response_header {
                id = (id << 8) | *b as u16;
            }
            Source::Can11(id & 0x7FF)
        }
    }

    fn header_matches(stored: &[u8], wanted: &[u8]) -> bool {
        if stored == wanted {
            return true;
        }
        // CAN 11 bit headers are compared on the low 11 bits.
        if stored.len() == 2 && wanted.len() == 2 {
            let a = (((stored[0] as u16) << 8) | stored[1] as u16) & 0x7FF;
            let b = (((wanted[0] as u16) << 8) | wanted[1] as u16) & 0x7FF;
            return a == b;
        }
        false
    }

    fn is_functional(&self, protocol: Protocol, header: &[u8]) -> bool {
        let functional = protocol.functional_header();
        if Self::header_matches(header, &functional) {
            return true;
        }
        // The adapter starts with 7DF. On a legacy bus that still means the
        // functional request until ATSH selects something else.
        protocol.is_legacy() && header == [0x07, 0xDF]
    }

    /// Answer one diagnostic request.
    pub fn request(
        &mut self,
        protocol: Protocol,
        header: &[u8],
        data: &[u8],
        t: f64,
    ) -> Vec<BusReply> {
        if data.is_empty() {
            return Vec::new();
        }
        let functional = self.is_functional(protocol, header);
        let mut replies = Vec::new();
        for i in 0..self.pack.units.len() {
            let unit = self.pack.units[i].clone();
            let addressed = Self::header_matches(header, &unit.request_header);
            let rule_header = unit.requests.iter().any(|rule| {
                rule.header
                    .as_ref()
                    .is_some_and(|wanted| Self::header_matches(header, wanted))
            });
            let hears = addressed || rule_header || (functional && unit.functional);
            if !hears {
                continue;
            }
            if let Some(reply) = self.answer_unit(i, &unit, protocol, header, data, t) {
                replies.push(reply);
            }
        }
        replies
    }

    fn answer_unit(
        &mut self,
        index: usize,
        unit: &Unit,
        protocol: Protocol,
        header: &[u8],
        data: &[u8],
        t: f64,
    ) -> Option<BusReply> {
        let physical = Self::header_matches(header, &unit.request_header);
        let source = self.source_of(protocol, unit);

        // A request that is defined only for another header is not answered
        // here, not even with a negative response.
        let defined_elsewhere = unit.requests.iter().any(|rule| {
            rule.request == data
                && rule
                    .header
                    .as_ref()
                    .is_some_and(|wanted| !Self::header_matches(header, wanted))
        });
        let defined_here = unit.requests.iter().any(|rule| {
            rule.request == data
                && rule
                    .header
                    .as_ref()
                    .is_none_or(|wanted| Self::header_matches(header, wanted))
        });
        if defined_elsewhere && !defined_here {
            return None;
        }

        // Explicit request rules first.
        for rule in &unit.requests {
            if rule.request != data {
                continue;
            }
            if let Some(wanted) = &rule.header
                && !Self::header_matches(header, wanted)
            {
                continue;
            }
            if matches!(rule.reply, Reply::None) {
                return None;
            }
            let payload = self.render_reply(&rule.reply, t)?;
            return Some(BusReply { source, payload });
        }

        let payload = self.standard(index, unit, data, t, physical)?;
        Some(BusReply { source, payload })
    }

    fn standard(
        &mut self,
        index: usize,
        unit: &Unit,
        data: &[u8],
        t: f64,
        physical: bool,
    ) -> Option<Vec<u8>> {
        match data[0] {
            0x01 => self.mode01(index, unit, data, t),
            0x03 => Some(code_list(
                0x43,
                &self.units[index].stored,
                !self.pack.protocol().is_legacy(),
            )),
            0x07 => Some(code_list(
                0x47,
                &self.units[index].pending,
                !self.pack.protocol().is_legacy(),
            )),
            0x0A => Some(code_list(
                0x4A,
                &self.units[index].permanent,
                !self.pack.protocol().is_legacy(),
            )),
            0x04 => {
                self.units[index].stored.clear();
                self.units[index].pending.clear();
                self.units[index].cleared = true;
                Some(vec![0x44])
            }
            0x09 => self.mode09(data),
            _ => {
                if physical {
                    Some(vec![0x7F, data[0], 0x11])
                } else {
                    None
                }
            }
        }
    }

    fn mode09(&self, data: &[u8]) -> Option<Vec<u8>> {
        if data.len() < 2 {
            return None;
        }
        match data[1] {
            0x00 => {
                let ids: Vec<i32> = if self.pack.vin.is_some() {
                    vec![0x02]
                } else {
                    Vec::new()
                };
                let mut out = vec![0x49, 0x00];
                out.extend(support_mask(&ids, 0));
                Some(out)
            }
            0x02 => {
                let vin = self.pack.vin.as_ref()?;
                let mut out = vec![0x49, 0x02, 0x01];
                out.extend(vin.as_bytes());
                Some(out)
            }
            _ => None,
        }
    }

    fn mode01(&mut self, index: usize, unit: &Unit, data: &[u8], t: f64) -> Option<Vec<u8>> {
        if data.len() < 2 {
            return None;
        }
        // CAN cars answer every PID of a request that names several, in
        // request order. Legacy cars answer only the first PID.
        if data.len() > 2 && !self.active_protocol().is_legacy() {
            let supported: Vec<i32> = unit.mode01.supported.iter().map(|p| *p as i32).collect();
            let mut out = vec![0x41];
            for &pid in &data[1..] {
                if let Some(one) = self.mode01_pid(index, unit, pid, &supported, t) {
                    out.extend(one);
                }
            }
            if out.len() == 1 {
                return None;
            }
            return Some(out);
        }
        let pid = data[1];
        let supported: Vec<i32> = unit.mode01.supported.iter().map(|p| *p as i32).collect();
        self.mode01_pid(index, unit, pid, &supported, t)
            .map(|body| {
                let mut out = vec![0x41];
                out.extend(body);
                out
            })
    }

    /// The answer to one mode 01 PID without the leading 41, or None.
    fn mode01_pid(
        &mut self,
        index: usize,
        unit: &Unit,
        pid: u8,
        supported: &[i32],
        t: f64,
    ) -> Option<Vec<u8>> {
        if pid.is_multiple_of(0x20) {
            if pid != 0 && !supported.iter().any(|p| *p > pid as i32) {
                return None;
            }
            let mut out = vec![pid];
            out.extend(support_mask(supported, pid as i32));
            return Some(out);
        }
        if !unit.mode01.supported.contains(&pid) || unit.mode01.no_data.contains(&pid) {
            return None;
        }
        if pid == 0x01 && !unit.mode01.values.contains_key(&pid) {
            let stored = &self.units[index].stored;
            let mil = if stored.is_empty() { 0 } else { 0x80 };
            return Some(vec![0x01, mil | stored.len() as u8, 0x07, 0xE5, 0x00]);
        }
        let reply = unit.mode01.values.get(&pid)?.clone();
        let mut body = self.render_reply(&reply, t)?;
        if pid == 0x01
            && self.units[index].cleared
            && matches!(reply, Reply::Bytes(_))
            && let Some(first) = body.first_mut()
        {
            // MIL off, stored DTC count 0.
            *first = 0;
        }
        let mut out = vec![pid];
        out.extend(body);
        Some(out)
    }
}

fn code_list(sid: u8, codes: &[String], with_count: bool) -> Vec<u8> {
    let mut out = vec![sid];
    if with_count {
        out.push(codes.len() as u8);
    }
    for code in codes {
        put_dtc(&mut out, code);
    }
    if !with_count {
        while out.len() < 7 {
            out.push(0);
        }
    }
    out
}
