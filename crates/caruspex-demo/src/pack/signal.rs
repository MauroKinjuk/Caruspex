//! Evaluating pack signals as functions of the demo clock.

use std::collections::BTreeMap;

use super::model::*;
use crate::sim::simulate;

pub(super) struct SignalCtx<'a> {
    pub t: f64,
    pub engine_start: f64,
    pub signals: &'a BTreeMap<String, Signal>,
}

fn builtin(name: &str, t: f64, engine_start: f64) -> f64 {
    let s = simulate(t, engine_start);
    let key = name.strip_prefix("drive_cycle.").unwrap_or(name);
    match key {
        "rpm" => s.rpm,
        "speed" => s.speed,
        "coolant" => s.coolant,
        "fuel_level" => s.fuel_level,
        "load" => s.load,
        "throttle" => s.throttle_abs,
        "iat" => s.iat,
        "maf" => s.maf,
        "map" => s.map,
        "oil" => s.oil,
        "battery" => s.battery,
        "fuel_rate" => s.fuel_rate,
        "odometer" => s.odometer,
        "distance_km" => s.distance_km,
        _ => 0.0,
    }
}

/// Clamps only when the bounds are usable: lo <= hi and neither is NaN.
/// Otherwise the value stays as it is, so a bad pack cannot panic here.
fn safe_clamp(value: f64, lo: f64, hi: f64) -> f64 {
    if lo <= hi { value.clamp(lo, hi) } else { value }
}

fn interp(points: &[(f64, f64)], x: f64, step: bool) -> f64 {
    if x <= points[0].0 {
        return points[0].1;
    }
    if x >= points[points.len() - 1].0 {
        return points[points.len() - 1].1;
    }
    for pair in points.windows(2) {
        let (x0, y0) = pair[0];
        let (x1, y1) = pair[1];
        if x >= x0 && x <= x1 {
            if step || (x1 - x0).abs() < f64::EPSILON {
                return y0;
            }
            let f = (x - x0) / (x1 - x0);
            return finite(y0 + (y1 - y0) * f);
        }
    }
    points[points.len() - 1].1
}

/// Longest chain of named signals the loader accepts, counted in named
/// signals. Only a named signal adds to the depth, so a chain of this many
/// named signals is evaluated completely.
pub(super) const MAX_SIGNAL_DEPTH: usize = 16;

pub(super) fn eval_named(name: &str, ctx: &SignalCtx, depth: usize) -> f64 {
    // The loader refuses cycles and chains deeper than MAX_SIGNAL_DEPTH, so
    // this guard only stops a pack that was never loaded through it.
    if depth >= MAX_SIGNAL_DEPTH {
        return 0.0;
    }
    match ctx.signals.get(name) {
        Some(signal) => eval_signal(signal, ctx, depth + 1),
        None => 0.0,
    }
}

/// `depth` is the number of named signals entered so far. Inline parts of a
/// signal (the base of a chain) do not add to it.
pub(super) fn eval_signal(signal: &Signal, ctx: &SignalCtx, depth: usize) -> f64 {
    match signal {
        Signal::Const(v) => *v,
        Signal::Builtin(b) => builtin(b, ctx.t, ctx.engine_start),
        Signal::Ramp {
            from,
            to,
            seconds,
            repeat,
        } => {
            if *seconds <= 0.0 {
                return *to;
            }
            let mut x = ctx.t / seconds;
            if *repeat {
                x = x.rem_euclid(1.0);
            } else {
                x = x.clamp(0.0, 1.0);
            }
            finite(from + (to - from) * x)
        }
        Signal::Curve {
            input,
            points,
            step,
        } => {
            let x = eval_named(input, ctx, depth);
            interp(points, x, *step)
        }
        Signal::Chain {
            base,
            then,
            clamp,
            quantize,
        } => {
            let mut value = eval_signal(base, ctx, depth);
            for modifier in then.iter() {
                value = apply_modifier(modifier, value, ctx);
            }
            if let Some((lo, hi)) = clamp {
                value = safe_clamp(value, *lo, *hi);
            }
            if let Some(step) = quantize
                && *step > 0.0
            {
                value = finite((value / step).round() * step);
            }
            value
        }
    }
}

fn apply_modifier(modifier: &Modifier, value: f64, _ctx: &SignalCtx) -> f64 {
    match modifier {
        Modifier::Curve { points, step } => interp(points, value, *step),
        Modifier::Clamp(lo, hi) => safe_clamp(value, *lo, *hi),
        Modifier::Quantize(step) => {
            if *step > 0.0 {
                finite((value / step).round() * step)
            } else {
                value
            }
        }
    }
}

/// A value that overflowed to infinity or NaN is sent as 0.
fn finite(value: f64) -> f64 {
    if value.is_finite() { value } else { 0.0 }
}

pub(super) fn encode_value(value: f64, encode: Encode) -> Vec<u8> {
    let value = finite(value);
    let round = |v: f64| finite(v.round());
    match encode {
        Encode::U8 => vec![round(value).clamp(0.0, 255.0) as u8],
        Encode::U16 => {
            let v = round(value).clamp(0.0, 65535.0) as u32;
            vec![(v >> 8) as u8, v as u8]
        }
        Encode::U16Times4 => {
            let v = round(value * 4.0).clamp(0.0, 65535.0) as u32;
            vec![(v >> 8) as u8, v as u8]
        }
        Encode::Percent => vec![round(value * 255.0 / 100.0).clamp(0.0, 255.0) as u8],
        Encode::I16 => {
            let v = round(value).clamp(-32768.0, 32767.0) as i32 as u16;
            vec![(v >> 8) as u8, v as u8]
        }
        Encode::U32 => {
            let v = round(value).clamp(0.0, 4_294_967_295.0) as u64;
            vec![(v >> 24) as u8, (v >> 16) as u8, (v >> 8) as u8, v as u8]
        }
        Encode::Ascii => round(value).to_string().into_bytes(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::VehiclePack;

    #[test]
    fn chains_of_up_to_16_named_signals_keep_their_value() {
        for n in [8usize, 12, 16] {
            let mut signals = Vec::new();
            for i in 0..n {
                if i + 1 < n {
                    // Every other step goes through a chain, whose inline base
                    // must not count as a named signal.
                    let then = if i % 2 == 0 {
                        r#","then":[{"clamp":[0,1000]}]"#
                    } else {
                        ""
                    };
                    signals.push(format!(
                        r#""s{i}":{{"curve":{{"input":"s{}","points":[[0,0],[1000,1000]]}}{then}}}"#,
                        i + 1
                    ));
                } else {
                    signals.push(format!(r#""s{i}":{{"const":42}}"#));
                }
            }
            let text = format!(
                r#"{{"format":1,"id":"x","protocol":"6","units":[],"signals":{{{}}}}}"#,
                signals.join(",")
            );
            let pack = VehiclePack::from_json(&text).unwrap_or_else(|e| panic!("{n}: {e}"));
            let ctx = SignalCtx {
                t: 0.0,
                engine_start: 0.0,
                signals: &pack.signals,
            };
            assert_eq!(eval_named("s0", &ctx, 0), 42.0, "chain of {n}");
        }
    }
}
