// SPDX-License-Identifier: Apache-2.0
//! Which documents a decode below full depth stops before design intent.

use crate::decode::cuts_design_intent;
use crate::report::ReportScope;

/// A standalone design stops before design intent: the Canvas and Decal
/// images phase 2 projects into model assets are read from the phase-1
/// scopes instead.
#[test]
fn a_standalone_design_cuts_design_intent() {
    assert!(cuts_design_intent(&ReportScope::Standalone, false));
}

/// A bodyless document without a body source classifies itself by the sketch
/// entities and canvas images design intent projects.
#[test]
fn a_bodyless_document_without_a_body_source_keeps_design_intent() {
    assert!(!cuts_design_intent(&ReportScope::Standalone, true));
}
