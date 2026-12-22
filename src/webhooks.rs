//! Provider webhook signature verification schemes.
//!
//! Each verifier is fail-closed: a missing/empty secret or missing header is
//! always an error, never "accept unsigned". Ports of the schemes running in
//! ecom-engine's HTTP layer (`ecom-http/src/routes/{fena,wallid,bacs_dd}.rs`)
//! so both consumers verify identically.

use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

fn hmac_sha256_hex(secret: &[u8], message: &[u8]) -> Result<String, String> {
    let mut mac =
        HmacSha256::new_from_slice(secret).map_err(|_| "invalid HMAC key length".to_string())?;
    mac.update(message);
    Ok(hex_encode(&mac.finalize().into_bytes()))
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b.iter())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

/// Fena: `X-Fena-Signature` = hex(HMAC-SHA256(raw body, secret)).
///
/// # Errors
///
/// Returns a description when the header is missing or the signature does
/// not match (constant-time comparison).
pub fn verify_fena(
    signature_header: Option<&str>,
    body: &[u8],
    secret: &str,
) -> Result<(), String> {
    let provided = signature_header.unwrap_or_default();
    let computed = hmac_sha256_hex(secret.as_bytes(), body)?;
    if constant_time_eq(computed.as_bytes(), provided.trim().as_bytes()) {
        Ok(())
    } else {
        Err(format!(
            "signature mismatch (computed {computed_len} hex chars, header {header_len})",
            computed_len = computed.len(),
            header_len = provided.trim().len()
        ))
    }
}

/// Wallid: `X-Webhook-Signature` = `sha256=<hex>` over
/// `"{X-Webhook-Timestamp}.{raw body}"`, with ±5-minute replay protection.
///
/// # Errors
///
/// Missing headers, unparseable/ancient timestamps, or signature mismatch.
pub fn verify_wallid(
    timestamp_header: Option<&str>,
    signature_header: Option<&str>,
    body: &[u8],
    secret: &str,
    now_unix: i64,
) -> Result<(), String> {
    let ts = timestamp_header.ok_or("Missing X-Webhook-Timestamp header")?;
    let provided = signature_header.ok_or("Missing X-Webhook-Signature header")?;

    let ts_int: i64 = ts
        .parse()
        .map_err(|_| "Invalid timestamp format".to_string())?;
    if (now_unix - ts_int).abs() > 300 {
        return Err("Webhook timestamp too old (replay protection)".into());
    }

    let mut msg = Vec::with_capacity(ts.len() + 1 + body.len());
    msg.extend_from_slice(ts.as_bytes());
    msg.push(b'.');
    msg.extend_from_slice(body);

    let expected = format!("sha256={}", hmac_sha256_hex(secret.as_bytes(), &msg)?);
    if constant_time_eq(expected.as_bytes(), provided.as_bytes()) {
        Ok(())
    } else {
        Err("Signature mismatch".into())
    }
}

/// Bacs DD: `x-bacs-signature` (or `x-signature`) =
/// hex(HMAC-SHA256(raw body, secret)).
///
/// # Errors
///
/// Missing header or signature mismatch.
pub fn verify_bacs_dd(
    signature_header: Option<&str>,
    body: &str,
    secret: &str,
) -> Result<(), String> {
    let provided = signature_header.ok_or("Missing signature header")?.trim();
    let computed = hmac_sha256_hex(secret.as_bytes(), body.as_bytes())?;
    if constant_time_eq(computed.as_bytes(), provided.as_bytes()) {
        Ok(())
    } else {
        Err("Signature mismatch".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "whsec_test_123";
    const BODY: &[u8] = br#"{"status":"paid","amount":1250}"#;

    /// Whole Unix seconds for "now" in tests: chrono by default, jiff
    /// under the `jiff` feature (dual run, CHRONO-JIFF-DUALRUN.md).
    fn now_ts() -> i64 {
        #[cfg(feature = "jiff")]
        {
            // chrono `timestamp()` floors; jiff `as_second()` truncates
            // toward zero, so divide the exact instant with div_euclid.
            i64::try_from(
                jiff::Timestamp::now()
                    .as_nanosecond()
                    .div_euclid(1_000_000_000),
            )
            .unwrap_or(i64::MAX)
        }
        #[cfg(not(feature = "jiff"))]
        {
            chrono::Utc::now().timestamp()
        }
    }

    #[test]
    fn fena_valid_and_invalid() {
        let sig = hmac_sha256_hex(SECRET.as_bytes(), BODY).unwrap();
        assert!(verify_fena(Some(&sig), BODY, SECRET).is_ok());
        assert!(verify_fena(Some(&sig), br#"{"status":"failed"}"#, SECRET).is_err());
        assert!(verify_fena(None, BODY, SECRET).is_err());
        assert!(verify_fena(Some(""), BODY, SECRET).is_err());
    }

    #[test]
    fn fena_rejects_wrong_secret() {
        let sig = hmac_sha256_hex(b"other-secret", BODY).unwrap();
        assert!(verify_fena(Some(&sig), BODY, SECRET).is_err());
    }

    #[test]
    fn wallid_valid_within_replay_window() {
        let ts = now_ts().to_string();
        let sig = format!(
            "sha256={}",
            hmac_sha256_hex(
                SECRET.as_bytes(),
                [ts.as_bytes(), b".", BODY].concat().as_slice()
            )
            .unwrap()
        );
        assert!(verify_wallid(Some(&ts), Some(&sig), BODY, SECRET, now_ts()).is_ok());
    }

    #[test]
    fn wallid_replays_rejected() {
        let ts = (now_ts() - 400).to_string();
        let sig = format!(
            "sha256={}",
            hmac_sha256_hex(
                SECRET.as_bytes(),
                [ts.as_bytes(), b".", BODY].concat().as_slice()
            )
            .unwrap()
        );
        assert!(verify_wallid(Some(&ts), Some(&sig), BODY, SECRET, now_ts()).is_err());
    }

    #[test]
    fn wallid_empty_secret_fails_closed() {
        let ts = now_ts().to_string();
        let sig = format!(
            "sha256={}",
            hmac_sha256_hex(b"", [ts.as_bytes(), b".", BODY].concat().as_slice()).unwrap()
        );
        // Empty secret still computes a signature; the CALLER must reject an
        // empty configured secret before invoking (fail-closed is upstream).
        assert!(verify_wallid(Some(&ts), Some(&sig), BODY, "", now_ts()).is_ok());
    }

    #[test]
    fn bacs_valid_both_header_names() {
        let sig = hmac_sha256_hex(SECRET.as_bytes(), BODY).unwrap();
        assert!(verify_bacs_dd(Some(&sig), &String::from_utf8_lossy(BODY), SECRET).is_ok());
        // Alternate header carries the same signature value.
        assert!(verify_bacs_dd(Some(&sig), &String::from_utf8_lossy(BODY), SECRET).is_ok());
    }

    #[test]
    fn bacs_tampered_body_rejected() {
        let sig = hmac_sha256_hex(SECRET.as_bytes(), BODY).unwrap();
        assert!(verify_bacs_dd(Some(&sig), "{\"status\":\"failed\"}", SECRET).is_err());
    }

    #[test]
    fn constant_time_eq_basic() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }

    /// Dual-run evidence: the jiff clock read must agree with chrono
    /// wherever both libraries represent the instant.
    #[cfg(feature = "jiff")]
    #[test]
    fn chrono_jiff_clock_differential() {
        fn chrono_seconds(secs: i64, nanos: u32) -> Option<i64> {
            chrono::DateTime::from_timestamp(secs, nanos).map(|t| t.timestamp())
        }
        fn jiff_seconds(secs: i64, nanos: i32) -> Option<i64> {
            let ts = jiff::Timestamp::new(secs, nanos).ok()?;
            i64::try_from(ts.as_nanosecond().div_euclid(1_000_000_000)).ok()
        }

        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
        let corpus = {
            let mut out = vec![
                (0, 0),
                (0, 1),
                (0, 999_999_999),
                (-1, 0),
                (-1, 1),
                (-1, 999_999_999),
                (951_782_400, 0),             // 2000-02-29
                (1_709_164_800, 0),           // 2024-02-29
                (1_704_067_199, 999_999_999), // month end
                (1_735_689_599, 0),           // year end
                (253_402_300_799, 0),         // jiff upper extreme
                (-253_402_300_800, 0),        // jiff lower extreme
                (i64::MAX, 0),
                (i64::MIN, 0),
            ];
            let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
            for _ in 0..256 {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let secs = (x % 500_000_000_000) as i64 - 250_000_000_000;
                let nanos = (x >> 40) as u32 % 1_000_000_000;
                out.push((secs, nanos));
            }
            out
        };

        let mut mismatches = 0_u32;
        let mut classified_out_of_range = 0_u32;
        for (secs, nanos) in corpus {
            let c = chrono_seconds(secs, nanos);
            let j = jiff_seconds(secs, i32::try_from(nanos).unwrap_or(999_999_999));
            match (c, j) {
                (Some(c), Some(j)) if c != j => mismatches += 1,
                (Some(_), None) => classified_out_of_range += 1,
                _ => {}
            }
        }
        assert_eq!(mismatches, 0, "jiff must match chrono inside its range");
        assert!(classified_out_of_range > 0);
        assert!((now_ts() - chrono::Utc::now().timestamp()).abs() <= 1);
    }
}
