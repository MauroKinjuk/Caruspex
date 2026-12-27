//! Reading and validating vehicle pack JSON.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::model::*;

type R<T> = Result<T, String>;

const MAX_PACK_BYTES: usize = 1024 * 1024;

fn obj<'a>(v: &'a Value, what: &str) -> R<&'a Map<String, Value>> {
    v.as_object()
        .ok_or_else(|| format!("{what}: expected an object"))
}

fn deny_unknown(map: &Map<String, Value>, allowed: &[&str], what: &str) -> R<()> {
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("{what}: unknown field \"{key}\""));
        }
    }
    Ok(())
}

fn string_field(map: &Map<String, Value>, key: &str, what: &str) -> R<String> {
    match map.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(_) => Err(format!("{what}: \"{key}\" must be a string")),
        None => Err(format!("{what}: missing \"{key}\"")),
    }
}

fn number(v: &Value, what: &str) -> R<f64> {
    let n = v
        .as_f64()
        .ok_or_else(|| format!("{what}: expected a number"))?;
    if !n.is_finite() {
        return Err(format!("{what}: number must be finite"));
    }
    Ok(n)
}

fn opt_number(map: &Map<String, Value>, key: &str, what: &str) -> R<Option<f64>> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => Ok(Some(number(v, &format!("{what}.{key}"))?)),
    }
}

fn hex_bytes(text: &str, what: &str) -> R<Vec<u8>> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.is_empty()
        || !compact.len().is_multiple_of(2)
        || !compact.chars().all(|c| c.is_ascii_hexdigit())
    {
        return Err(format!("{what}: \"{text}\" is not a hex byte string"));
    }
    let mut out = Vec::new();
    let chars: Vec<char> = compact.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let byte = u8::from_str_radix(&format!("{}{}", chars[i], chars[i + 1]), 16)
            .map_err(|_| format!("{what}: bad hex"))?;
        out.push(byte);
        i += 2;
    }
    Ok(out)
}

fn header_len_ok(protocol: Protocol, digits: usize) -> bool {
    if protocol.is_can11() {
        digits == 3
    } else if protocol.is_can29() {
        digits == 8
    } else {
        digits == 6
    }
}

fn parse_header(text: &str, protocols: &[Protocol], what: &str) -> R<Vec<u8>> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if !compact.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("{what}: header \"{text}\" is not hex"));
    }
    if !protocols.iter().any(|p| header_len_ok(*p, compact.len())) {
        return Err(format!(
            "{what}: header \"{text}\" has the wrong length for the protocol"
        ));
    }
    let padded = if compact.len() % 2 == 1 {
        format!("0{compact}")
    } else {
        compact
    };
    hex_bytes(&padded, what)
}

fn parse_protocol_value(v: &Value, what: &str) -> R<Protocol> {
    let text = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return Err(format!("{what}: protocol must be a string")),
    };
    let n: i32 = text
        .parse()
        .map_err(|_| format!("{what}: unknown protocol \"{text}\""))?;
    Protocol::from_number(n).ok_or_else(|| format!("{what}: unknown protocol \"{text}\""))
}

fn parse_encode(text: &str, what: &str) -> R<Encode> {
    Ok(match text {
        "u8" => Encode::U8,
        "u16" => Encode::U16,
        "u16*4" => Encode::U16Times4,
        "percent" => Encode::Percent,
        "i16" => Encode::I16,
        "u32" => Encode::U32,
        "ascii" => Encode::Ascii,
        _ => return Err(format!("{what}: unknown encoding \"{text}\"")),
    })
}

fn parse_reply(v: &Value, what: &str) -> R<Reply> {
    if let Some(s) = v.as_str() {
        return match s {
            "no_data" => Ok(Reply::NoData),
            "none" => Ok(Reply::None),
            _ => Err(format!("{what}: unknown reply \"{s}\"")),
        };
    }
    let map = obj(v, what)?;
    deny_unknown(
        map,
        &["bytes", "prefix", "signal", "encode", "negative"],
        what,
    )?;
    if let Some(b) = map.get("bytes") {
        let s = b
            .as_str()
            .ok_or_else(|| format!("{what}: bytes must be a string"))?;
        return Ok(Reply::Bytes(hex_bytes(s, what)?));
    }
    if let Some(n) = map.get("negative") {
        let s = n
            .as_str()
            .ok_or_else(|| format!("{what}: negative must be a string"))?;
        return Ok(Reply::Negative(hex_bytes(s, what)?));
    }
    if map.contains_key("signal") || map.contains_key("prefix") {
        let signal = string_field(map, "signal", what)?;
        let prefix = match map.get("prefix") {
            Some(Value::String(s)) => hex_bytes(s, what)?,
            None => Vec::new(),
            _ => return Err(format!("{what}: prefix must be a string")),
        };
        let encode = match map.get("encode") {
            Some(Value::String(s)) => parse_encode(s, what)?,
            None => Encode::U16,
            _ => return Err(format!("{what}: encode must be a string")),
        };
        return Ok(Reply::Signal {
            prefix,
            signal,
            encode,
        });
    }
    Err(format!("{what}: reply has no known form"))
}

fn parse_points(v: &Value, what: &str) -> R<Vec<(f64, f64)>> {
    let arr = v
        .as_array()
        .ok_or_else(|| format!("{what}: points must be an array"))?;
    if arr.len() < 2 {
        return Err(format!("{what}: a curve needs at least two points"));
    }
    let mut points = Vec::new();
    for (i, p) in arr.iter().enumerate() {
        let pair = p
            .as_array()
            .ok_or_else(|| format!("{what}: point {i} must be [x, y]"))?;
        if pair.len() != 2 {
            return Err(format!("{what}: point {i} must be [x, y]"));
        }
        points.push((
            number(&pair[0], &format!("{what}[{i}]"))?,
            number(&pair[1], &format!("{what}[{i}]"))?,
        ));
    }
    Ok(points)
}

fn parse_modifier(v: &Value, what: &str) -> R<Modifier> {
    let map = obj(v, what)?;
    if let Some(c) = map.get("curve") {
        let cm = obj(c, what)?;
        let points = parse_points(
            cm.get("points")
                .ok_or_else(|| format!("{what}: curve needs points"))?,
            what,
        )?;
        let step = cm.get("interp").and_then(|v| v.as_str()) == Some("step");
        return Ok(Modifier::Curve { points, step });
    }
    if let Some(c) = map.get("clamp") {
        let arr = c
            .as_array()
            .ok_or_else(|| format!("{what}: clamp must be [min, max]"))?;
        if arr.len() != 2 {
            return Err(format!("{what}: clamp must be [min, max]"));
        }
        return Ok(Modifier::Clamp(
            number(&arr[0], what)?,
            number(&arr[1], what)?,
        ));
    }
    if let Some(q) = map.get("quantize") {
        return Ok(Modifier::Quantize(number(q, what)?));
    }
    Err(format!("{what}: unknown modifier"))
}

fn parse_signal(v: &Value, what: &str) -> R<Signal> {
    if let Some(n) = v.as_f64() {
        return Ok(Signal::Const(n));
    }
    let map = obj(v, what)?;
    deny_unknown(
        map,
        &[
            "const", "builtin", "ramp", "curve", "repeat", "then", "clamp", "quantize",
        ],
        what,
    )?;
    let mut base = if let Some(c) = map.get("const") {
        Signal::Const(number(c, what)?)
    } else if let Some(b) = map.get("builtin") {
        let name = b
            .as_str()
            .ok_or_else(|| format!("{what}: builtin must be a string"))?;
        Signal::Builtin(name.to_string())
    } else if let Some(r) = map.get("ramp") {
        let rm = obj(r, what)?;
        deny_unknown(rm, &["from", "to", "seconds", "repeat"], what)?;
        Signal::Ramp {
            from: number(
                rm.get("from")
                    .ok_or_else(|| format!("{what}: ramp needs from"))?,
                what,
            )?,
            to: number(
                rm.get("to")
                    .ok_or_else(|| format!("{what}: ramp needs to"))?,
                what,
            )?,
            seconds: number(
                rm.get("seconds")
                    .ok_or_else(|| format!("{what}: ramp needs seconds"))?,
                what,
            )?,
            repeat: rm.get("repeat").and_then(|v| v.as_bool()).unwrap_or(false),
        }
    } else if let Some(c) = map.get("curve") {
        let cm = obj(c, what)?;
        deny_unknown(cm, &["input", "points", "interp"], what)?;
        Signal::Curve {
            input: string_field(cm, "input", what)?,
            points: parse_points(
                cm.get("points")
                    .ok_or_else(|| format!("{what}: curve needs points"))?,
                what,
            )?,
            step: cm.get("interp").and_then(|v| v.as_str()) == Some("step"),
        }
    } else if map.contains_key("then") || map.contains_key("clamp") || map.contains_key("quantize")
    {
        Signal::Const(0.0)
    } else {
        return Err(format!("{what}: unknown signal form"));
    };

    let mut then = Vec::new();
    if let Some(t) = map.get("then") {
        let arr = t
            .as_array()
            .ok_or_else(|| format!("{what}: then must be an array"))?;
        for (i, item) in arr.iter().enumerate() {
            then.push(parse_modifier(item, &format!("{what}.then[{i}]"))?);
        }
    }
    let clamp = match map.get("clamp") {
        Some(c) => {
            let arr = c
                .as_array()
                .ok_or_else(|| format!("{what}: clamp must be [min, max]"))?;
            if arr.len() != 2 {
                return Err(format!("{what}: clamp must be [min, max]"));
            }
            Some((number(&arr[0], what)?, number(&arr[1], what)?))
        }
        None => None,
    };
    let quantize = opt_number(map, "quantize", what)?;
    if !then.is_empty() || clamp.is_some() || quantize.is_some() {
        base = Signal::Chain {
            base: Box::new(base),
            then,
            clamp,
            quantize,
        };
    }
    Ok(base)
}

fn parse_dtc_code(v: &Value, what: &str) -> R<String> {
    let s = v
        .as_str()
        .ok_or_else(|| format!("{what}: DTC must be a string"))?;
    let ok = s.len() == 5
        && matches!(s.as_bytes()[0], b'P' | b'C' | b'B' | b'U')
        && s[1..].chars().all(|c| c.is_ascii_hexdigit());
    if !ok {
        return Err(format!("{what}: \"{s}\" is not a DTC"));
    }
    Ok(s.to_ascii_uppercase())
}

fn parse_dtcs(v: &Value, what: &str) -> R<Dtcs> {
    let map = obj(v, what)?;
    deny_unknown(map, &["stored", "pending", "permanent"], what)?;
    let mut dtcs = Dtcs::default();
    for (key, slot) in [
        ("stored", &mut dtcs.stored),
        ("pending", &mut dtcs.pending),
        ("permanent", &mut dtcs.permanent),
    ] {
        if let Some(list) = map.get(key) {
            let arr = list
                .as_array()
                .ok_or_else(|| format!("{what}.{key}: expected an array"))?;
            for item in arr {
                slot.push(parse_dtc_code(item, &format!("{what}.{key}"))?);
            }
        }
    }
    Ok(dtcs)
}

fn pid_byte(v: &Value, what: &str) -> R<u8> {
    let s = v
        .as_str()
        .ok_or_else(|| format!("{what}: PID must be a hex string"))?;
    u8::from_str_radix(s, 16).map_err(|_| format!("{what}: \"{s}\" is not a PID"))
}

fn parse_unit(v: &Value, protocols: &[Protocol], index: usize) -> R<Unit> {
    let what = format!("units[{index}]");
    let map = obj(v, &what)?;
    deny_unknown(
        map,
        &[
            "name",
            "request_header",
            "response_header",
            "functional",
            "mode01",
            "requests",
            "dtcs",
        ],
        &what,
    )?;
    let name = string_field(map, "name", &what)?;
    let request_header = parse_header(
        &string_field(map, "request_header", &what)?,
        protocols,
        &format!("{what}.request_header"),
    )?;
    let response_header = parse_header(
        &string_field(map, "response_header", &what)?,
        protocols,
        &format!("{what}.response_header"),
    )?;
    let functional = map
        .get("functional")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut mode01 = Mode01::default();
    if let Some(m) = map.get("mode01") {
        let mm = obj(m, &format!("{what}.mode01"))?;
        deny_unknown(
            mm,
            &["supported", "no_data", "values"],
            &format!("{what}.mode01"),
        )?;
        if let Some(list) = mm.get("supported") {
            let arr = list
                .as_array()
                .ok_or_else(|| format!("{what}.mode01.supported: expected an array"))?;
            for item in arr {
                mode01
                    .supported
                    .push(pid_byte(item, &format!("{what}.mode01.supported"))?);
            }
        }
        if let Some(list) = mm.get("no_data") {
            let arr = list
                .as_array()
                .ok_or_else(|| format!("{what}.mode01.no_data: expected an array"))?;
            for item in arr {
                mode01
                    .no_data
                    .push(pid_byte(item, &format!("{what}.mode01.no_data"))?);
            }
        }
        if let Some(values) = mm.get("values") {
            let vm = obj(values, &format!("{what}.mode01.values"))?;
            for (key, reply) in vm {
                let pid = u8::from_str_radix(key, 16)
                    .map_err(|_| format!("{what}.mode01.values: \"{key}\" is not a PID"))?;
                mode01.values.insert(
                    pid,
                    parse_reply(reply, &format!("{what}.mode01.values.{key}"))?,
                );
            }
        }
    }
    let mut requests = Vec::new();
    if let Some(list) = map.get("requests") {
        let arr = list
            .as_array()
            .ok_or_else(|| format!("{what}.requests: expected an array"))?;
        for (i, item) in arr.iter().enumerate() {
            let rw = format!("{what}.requests[{i}]");
            let rm = obj(item, &rw)?;
            deny_unknown(rm, &["request", "header", "reply"], &rw)?;
            let request = hex_bytes(&string_field(rm, "request", &rw)?, &rw)?;
            let header = match rm.get("header") {
                Some(Value::String(s)) => Some(parse_header(s, protocols, &rw)?),
                None => None,
                _ => return Err(format!("{rw}: header must be a string")),
            };
            let reply = parse_reply(
                rm.get("reply")
                    .ok_or_else(|| format!("{rw}: missing reply"))?,
                &rw,
            )?;
            requests.push(RequestRule {
                request,
                header,
                reply,
            });
        }
    }
    let dtcs = match map.get("dtcs") {
        Some(d) => parse_dtcs(d, &format!("{what}.dtcs"))?,
        None => Dtcs::default(),
    };
    Ok(Unit {
        name,
        request_header,
        response_header,
        functional,
        mode01,
        requests,
        dtcs,
    })
}

fn collect_signal_refs(signal: &Signal, out: &mut Vec<String>) {
    match signal {
        Signal::Curve { input, .. } => out.push(input.clone()),
        Signal::Chain { base, .. } => collect_signal_refs(base, out),
        _ => {}
    }
}

fn collect_reply_refs(reply: &Reply, out: &mut Vec<String>) {
    if let Reply::Signal { signal, .. } = reply {
        out.push(signal.clone());
    }
}

const BUILTINS: &[&str] = &[
    "rpm",
    "speed",
    "coolant",
    "fuel_level",
    "load",
    "throttle",
    "iat",
    "maf",
    "map",
    "oil",
    "battery",
    "fuel_rate",
    "odometer",
    "distance_km",
];

fn builtin_name(signal: &Signal) -> Option<&str> {
    match signal {
        Signal::Builtin(name) => Some(name.strip_prefix("drive_cycle.").unwrap_or(name)),
        Signal::Chain { base, .. } => builtin_name(base),
        _ => None,
    }
}

fn check_signal_cycle(
    name: &str,
    signals: &BTreeMap<String, Signal>,
    path: &mut Vec<String>,
) -> R<()> {
    if path.iter().any(|seen| seen == name) {
        path.push(name.to_string());
        return Err(format!("signals form a cycle: {}", path.join(" -> ")));
    }
    let Some(signal) = signals.get(name) else {
        return Ok(());
    };
    path.push(name.to_string());
    let mut refs = Vec::new();
    collect_signal_refs(signal, &mut refs);
    for next in refs {
        check_signal_cycle(&next, signals, path)?;
    }
    path.pop();
    Ok(())
}

/// Loads a pack from JSON text.
pub(super) fn parse_pack(text: &str) -> R<VehiclePack> {
    if text.len() > MAX_PACK_BYTES {
        return Err("pack file is larger than 1 MB".to_string());
    }
    let value: Value = serde_json::from_str(text).map_err(|e| format!("pack JSON: {e}"))?;
    let map = obj(&value, "pack")?;
    deny_unknown(
        map,
        &[
            "format",
            "id",
            "name",
            "protocol",
            "protocols",
            "battery_volts",
            "vin",
            "bus_init",
            "units",
            "signals",
        ],
        "pack",
    )?;
    match map.get("format") {
        Some(Value::Number(n)) if n.as_i64() == Some(1) => {}
        Some(_) => return Err("pack: \"format\" must be 1".to_string()),
        None => return Err("pack: missing \"format\"".to_string()),
    }
    let id = string_field(map, "id", "pack")?;
    let mut name = BTreeMap::new();
    if let Some(n) = map.get("name") {
        let nm = obj(n, "pack.name")?;
        for (k, v) in nm {
            let s = v
                .as_str()
                .ok_or_else(|| format!("pack.name.{k}: expected a string"))?;
            name.insert(k.clone(), s.to_string());
        }
    }
    let mut protocols = Vec::new();
    if let Some(p) = map.get("protocol") {
        protocols.push(parse_protocol_value(p, "pack.protocol")?);
    }
    if let Some(p) = map.get("protocols") {
        let arr = p
            .as_array()
            .ok_or_else(|| "pack.protocols: expected an array".to_string())?;
        for item in arr {
            protocols.push(parse_protocol_value(item, "pack.protocols")?);
        }
    }
    if protocols.is_empty() {
        return Err("pack: missing \"protocol\"".to_string());
    }
    let battery_volts = opt_number(map, "battery_volts", "pack")?.unwrap_or(12.6);
    let vin = match map.get("vin") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            if s.len() != 17 {
                return Err("pack.vin: a VIN has 17 characters".to_string());
            }
            Some(s.clone())
        }
        Some(_) => return Err("pack.vin: expected a string or null".to_string()),
    };
    let bus_init = map
        .get("bus_init")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let mut units = Vec::new();
    let list = map
        .get("units")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "pack: missing \"units\"".to_string())?;
    for (i, item) in list.iter().enumerate() {
        units.push(parse_unit(item, &protocols, i)?);
    }
    let mut signals = BTreeMap::new();
    if let Some(s) = map.get("signals") {
        let sm = obj(s, "pack.signals")?;
        for (key, value) in sm {
            signals.insert(key.clone(), parse_signal(value, &format!("signals.{key}"))?);
        }
    }
    let mut refs = Vec::new();
    for signal in signals.values() {
        collect_signal_refs(signal, &mut refs);
    }
    for unit in &units {
        for reply in unit.mode01.values.values() {
            collect_reply_refs(reply, &mut refs);
        }
        for rule in &unit.requests {
            collect_reply_refs(&rule.reply, &mut refs);
        }
    }
    for name in refs {
        if !signals.contains_key(&name) {
            return Err(format!("unknown signal \"{name}\""));
        }
    }
    for (name, signal) in &signals {
        if let Some(builtin) = builtin_name(signal)
            && !BUILTINS.contains(&builtin)
        {
            return Err(format!("signals.{name}: unknown builtin \"{builtin}\""));
        }
    }
    for name in signals.keys() {
        let mut path = Vec::new();
        check_signal_cycle(name, &signals, &mut path)?;
    }
    Ok(VehiclePack {
        id,
        name,
        protocols,
        battery_volts,
        vin,
        bus_init,
        units,
        signals,
    })
}
