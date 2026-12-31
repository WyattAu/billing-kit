# CHRONO-JIFF-DUALRUN: XX2 tier-1 batch 1 on billing-kit

Date: 2026-12-22. Lane XX2. Source inventory:
`engineering-standards/docs/CHRONO-INVENTORY.md` (billing-kit is tier 1,
effort S). Precedents: clock-kit `CHRONO-JIFF-PILOT.md` (83b1d7d), time-kit
`CHRONO-JIFF-DUALRUN.md` (30ceda1).

## Verdict

billing-kit has no production chrono path. chrono is a dev-dependency used by
six test sites that read the wall clock for signed-webhook replay-window
tests. Timestamp-only surface: no timezone-aware code, no parsing, no
formatting. The jiff read agrees with the chrono read inside jiff's
representable range: **0 value mismatches**. The `jiff` feature now selects
the jiff clock in tests; chrono stays the default for one release.

## Inventory (before this change)

| file:line | item | kind |
|---|---|---|
| Cargo.toml:29 | `chrono = "0.4"` (dev-dependency) | dependency edge |
| src/webhooks.rs:143 | `Utc::now().timestamp().to_string()` | timestamp |
| src/webhooks.rs:158 | `Utc::now().timestamp()` (replay check arg) | timestamp |
| src/webhooks.rs:166 | `(Utc::now().timestamp() - 400).to_string()` | timestamp |
| src/webhooks.rs:181 | `Utc::now().timestamp()` (replay check arg) | timestamp |
| src/webhooks.rs:189 | `Utc::now().timestamp().to_string()` | timestamp |
| src/webhooks.rs:202 | `Utc::now().timestamp()` (replay check arg) | timestamp |

Classification: 0 date-only; 6 timestamp; 0 timezone-aware; 0 parse/format;
0 imports; 1 dependency edge. All six sites are inside `mod tests`.

## What was built (strangler phase 0 to 2)

- `jiff = "1.1"` added as a dev-dependency (resolved 1.1.1) and a plain
  `jiff` feature (no optional dependency to toggle: the crate is test-only).
- `mod tests::now_ts` has two arms. Default: `chrono::Utc::now().timestamp()`.
  jiff: `Timestamp::now().as_nanosecond().div_euclid(1_000_000_000)` converted
  to i64. The floor division is deliberate: chrono `timestamp()` floors while
  jiff `as_second()` truncates toward zero.
- All six test sites read `now_ts()`.

## Differential corpus

`chrono_jiff_clock_differential` in `src/webhooks.rs`, gated on the `jiff`
feature so both libraries are compiled in one binary. 14 named edges (epoch,
sub-second around the epoch, negative instants, leap days 2000 and 2024,
month end, year end, jiff year extremes, `i64::MIN`, `i64::MAX`) plus a
256-instant seeded xorshift sweep. Each instant is compared as whole Unix
seconds after floor division.

## Differential result

- 0 value mismatches where both libraries return a value.
- Classified deltas: instants outside jiff's year +-9999 window (jiff
  rejects, chrono still returns a value up to about year +-262143). Counted
  by the test, never silently dropped.
- `i64::MIN`/`i64::MAX`: both libraries reject.
- `now_ts()` against `chrono::Utc::now().timestamp()`: within one second.

## Switch and deletion step

- Test reads switched behind the feature in this commit. chrono remains the
  default for one release.
- Deletion step (next release, after the chrono to jiff ADR): remove the
  chrono dev-dependency and the chrono arm of `now_ts`, delete the `jiff`
  feature toggle and read jiff unconditionally. If the ADR is no-go, delete
  the jiff dev-dependency and feature instead. The chrono path is not
  deleted in this lane.

## Deletion executed (2026-12-31, lane J4)

The chrono dev-dependency, the chrono arm of `now_ts`, the `jiff` feature
toggle, and the `chrono_jiff_clock_differential` harness are removed. Tests
read jiff unconditionally. The classified deltas above stand: 0 value
mismatches inside jiff's range; instants outside jiff's year +-9999 window
remain reject-by-jiff (counted, never silently dropped). chrono's range
advantage (~year +-262143) is unused by this crate; no caller regressed.
RUSTSEC-2026-0543 (chrono unmaintained) clears with the dependency edge.
