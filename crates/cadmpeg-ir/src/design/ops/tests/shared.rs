// SPDX-License-Identifier: Apache-2.0
//! The shared operation types: the spacing and sides of a run, and loci.

use cadmpeg_core::json;

use crate::design::construction::kinds;
use crate::design::ops::shared::tests::fixtures::{
    angle_fills, angle_sides, angle_spacings, bound, construction, length, length_fills,
    length_sides, lit, point as point3, selection, text, unread,
};
use crate::design::ops::shared::{Locus, RunSides, Spacing, UpToFill};
use crate::scalar::Length;
use crate::test_support::round_trip::{refuses, to_value, Report};

fn locus() -> Vec<Locus> {
    vec![
        Locus::Centroid,
        Locus::Point(Box::new(construction::<kinds::Point>(Some(point3(
            1.0, 2.0, 3.0,
        ))))),
    ]
}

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

#[test]
fn every_shared_type_round_trips() {
    let mut report = Report::default();
    report.check("RunSides<Length>", length_sides());
    report.check("RunSides<Angle>", angle_sides());
    report.check("Spacing<Length>", length_spacings());
    report.check("Spacing<Angle>", angle_spacings());
    report.check("UpToFill<Length>", length_fills());
    report.check("UpToFill<Angle>", angle_fills());
    report.check("Locus", locus());
    assert!(report.failures.is_empty(), "{:#?}", report.failures);
}

/// §2.5: an adjacently tagged spacing writes its fields under `value`, and a
/// unit-only enum writes a string.
#[test]
fn the_examples_of_section_2_5() {
    let pitch = Spacing::<Length>::Pitch {
        count: Some(lit(4)),
        pitch: Some(lit(length(2.5))),
    };
    assert_eq!(
        to_value(&pitch),
        json!({"kind": "pitch", "value": {"count": {"kind": "literal", "value": 4}, "pitch": {"kind": "literal", "value": 2.5}}})
    );
    assert_eq!(
        to_value(&Spacing::<Length>::Native(text("nx:x")))["kind"],
        json!("native")
    );
    assert_eq!(
        to_value(&RunSides::<Length>::Against),
        json!({"kind": "against"})
    );
}

/// A unit arm of an internally tagged enum writes only its tag and refuses
/// another key.
#[test]
fn a_centroid_locus_is_its_tag_alone() {
    assert_eq!(to_value(&Locus::Centroid), json!({"kind": "centroid"}));
    refuses::<Locus>(r#"{"kind": "centroid", "extra": 1}"#);
}

/// §2.5: an `Option` field refuses `null`.
#[test]
fn an_unstated_sides_count_refuses_null() {
    let message = refuses::<RunSides<Length>>(r#"{"kind": "symmetric", "value": {"count": null}}"#);
    assert!(message.contains("count"), "{message}");
}
