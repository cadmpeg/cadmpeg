// SPDX-License-Identifier: Apache-2.0
mod anchors;
mod complex_order;
mod controls;
mod envelope;
mod expansion_bounds;
mod header_recovery;
mod omitted;
mod parallel_ranges;
mod resource_limits;
mod short_names;

use crate::parse::{Exchange, ParseDiagnostic};
use crate::test_support::{p21_data, p21_exchange, with_service_context};

#[track_caller]
pub(super) fn parse_p21(source: &[u8]) -> (Exchange, Vec<ParseDiagnostic>) {
    with_service_context(source, crate::parse::parse_inner).expect("valid Part 21 exchange")
}

#[track_caller]
pub(super) fn parse_exchange(level: &str, body: &str) -> (Exchange, Vec<ParseDiagnostic>) {
    parse_p21(p21_exchange(level, body).as_bytes())
}

#[track_caller]
pub(super) fn parse_data(data: &str) -> (Exchange, Vec<ParseDiagnostic>) {
    parse_p21(p21_data(data).as_bytes())
}

/// Fail unless the parse refuses `source` with a syntax error that states `message`.
#[track_caller]
pub(super) fn assert_refused(source: &str, expected: &str) {
    let error =
        with_service_context(source.as_bytes(), crate::parse::parse_inner).expect_err(source);
    assert!(
        matches!(
            error,
            crate::parse::ParseError::Syntax { ref message, .. }
                if message.contains(expected)
        ),
        "expected ParseError::Syntax containing {expected:?}, got {error:?}"
    );
}

#[track_caller]
pub(super) fn assert_exchange_refused(level: &str, body: &str, message: &str) {
    assert_refused(&p21_exchange(level, body), message);
}

#[track_caller]
pub(super) fn assert_recovered_diagnostic(source: &str, message: &str) {
    let (_, diagnostics) = parse_p21(source.as_bytes());
    assert!(
        diagnostics.iter().any(|item| {
            item.kind == crate::parse::ParseDiagnosticKind::ImplementationLevelUnverified
                && item.message.contains(message)
        }),
        "expected ImplementationLevelUnverified diagnostic containing {message:?}, got {diagnostics:?}"
    );
}
