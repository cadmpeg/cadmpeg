// SPDX-License-Identifier: Apache-2.0
//! Shared length spacing fixture helper.

use crate::design::ops::shared::tests::fixtures::{bound, length, lit, selection, text, unread};
use crate::design::ops::shared::{Locus, Spacing, UpToFill};
use crate::scalar::Length;

pub(super) fn length_spacings() -> Vec<Spacing<Length>> {
    vec![
        Spacing::Pitch {
            count: Some(lit(4)),
            pitch: Some(lit(length(2.5))),
        },
        Spacing::Span {
            count: Some(bound(1)),
            span: Some(bound(2)),
        },
        Spacing::PitchSpan {
            pitch: Some(lit(length(2.0))),
            span: Some(lit(length(10.0))),
        },
        Spacing::Fit {
            count: Some(lit(6)),
        },
        Spacing::UpTo {
            reference: Box::new(selection(5)),
            fill: Some(UpToFill::Pitch(lit(length(3.0)))),
            offset: Some(lit(length(1.0))),
            from: Some(Locus::Centroid),
        },
        Spacing::UpTo {
            reference: Box::new(unread()),
            fill: Some(UpToFill::Count(lit(3))),
            offset: None,
            from: None,
        },
        Spacing::List(vec![Some(lit(length(1.0))), Some(lit(length(2.0)))]),
        Spacing::Native(text("nx:pattern_spacing")),
    ]
}
