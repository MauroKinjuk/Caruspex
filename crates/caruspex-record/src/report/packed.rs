//! A whole report in one short word, for the address of a new issue or a
//! mail: those take a few thousand characters, and a report has more. It is
//! deflated and written in the letters of base64url, which no address has to
//! escape.

use miniz_oxide::deflate::compress_to_vec;
use miniz_oxide::inflate::decompress_to_vec_with_limit;

use super::REPORT_BYTES;

/// What the word begins with. The number is of this format, not of the report.
const START: &str = "caruspex-report:1:";
const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub fn pack_report(body: &str) -> String {
    let bytes = compress_to_vec(body.as_bytes(), 9);
    let mut out = String::with_capacity(START.len() + bytes.len() * 4 / 3 + 4);
    out.push_str(START);
    for part in bytes.chunks(3) {
        let all = part.iter().fold(0u32, |n, &b| n << 8 | u32::from(b)) << (8 * (3 - part.len()));
        for n in 0..=part.len() {
            out.push(char::from(LETTERS[(all >> (18 - 6 * n) & 63) as usize]));
        }
    }
    out
}

/// The report in a text it was pasted or sent in, if there is a whole one.
/// The text is foreign: nothing larger than a report can be comes out.
pub fn unpack_report(text: &str) -> Option<String> {
    let (_, rest) = text.split_once(START)?;
    let mut bytes = Vec::new();
    let (mut all, mut bits) = (0u32, 0);
    // A mail program may have broken the word into lines.
    for c in rest.bytes().filter(|c| !matches!(c, b'\r' | b'\n')) {
        let Some(value) = LETTERS.iter().position(|&l| l == c) else {
            break;
        };
        all = all << 6 | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((all >> bits) as u8);
            all &= (1 << bits) - 1;
        }
    }
    let body = decompress_to_vec_with_limit(&bytes, 2 * REPORT_BYTES).ok()?;
    String::from_utf8(body).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packed_report_comes_back_whole() {
        for n in 0..70 {
            let body: String = ('a'..='z').cycle().take(n).chain("ü点🚗".chars()).collect();
            let packed = pack_report(&body);
            assert!(packed[START.len()..].bytes().all(|b| LETTERS.contains(&b)));
            let mail = format!("Hello,\r\n\r\n{packed}\r\n\r\nBye");
            assert_eq!(unpack_report(&mail).as_deref(), Some(body.as_str()), "{n}");
        }
    }

    #[test]
    fn lines_broken_by_a_mail_program_do_no_harm() {
        let body = "a report with > 01 0C -> 410C1AF8 ".repeat(40);
        let packed = pack_report(&body);
        let (a, b) = packed.split_at(60);
        assert_eq!(unpack_report(&format!("{a}\r\n{b}\n```")), Some(body));
    }

    #[test]
    fn a_torn_or_foreign_text_is_no_report() {
        let packed = pack_report(&"0123456789".repeat(50));
        assert_eq!(unpack_report(&packed[..packed.len() - 8]), None);
        assert_eq!(unpack_report("caruspex-report:1:"), None);
        assert_eq!(unpack_report("{}"), None);
        let bomb = pack_report(&"0".repeat(10 * REPORT_BYTES));
        assert_eq!(unpack_report(&bomb), None);
    }
}
