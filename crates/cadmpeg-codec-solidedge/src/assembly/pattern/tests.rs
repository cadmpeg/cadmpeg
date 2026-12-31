// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::TAU;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::assembly::ComponentPattern;
use cadmpeg_ir::design::ops::shared::{LinearLayout, PatternLayout, Spacing};
use cadmpeg_ir::design::selection::{PickContext, PickTarget, Picks, StepRef};
use cadmpeg_ir::ids::OccurrenceId;

use super::super::occurrence_id;
use crate::feature_list::feature_id;
use crate::test_support::arcs::ArcRecord;
use crate::test_support::decode;
use crate::test_support::{
    assembly_pattern_document, assembly_pattern_document_named, AssemblyPatternSpec, CopySpec,
    Member2d, OccurrenceSpec, PatternSpec, ProfileFrame, PATTERN_OBJECT, PATTERN_SITE,
};

const EPS_VALUE: f64 = 1e-9;

const XY: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

fn three_arc_circle() -> PatternSpec<'static> {
    PatternSpec {
        frame: &XY,
        seed: 0,
        kind: 2,
        counts: [3, 0],
        steps: [TAU / 3.0, 0.0],
        geometry: &[Member2d::Arc([0.0, 0.0, 0.01, 0.0, TAU])],
        guid: true,
    }
}

fn decode_copies(
    pattern: &PatternSpec<'_>,
    references: &[OccurrenceSpec],
    copies: &[CopySpec],
    layout: Option<u32>,
) -> DecodeResult {
    decode(assembly_pattern_document(&AssemblyPatternSpec {
        pattern,
        references,
        copies,
        layout,
    }))
}

fn count(result: &DecodeResult, code: &str) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .count()
}

fn references(xs: &[f64]) -> Vec<OccurrenceSpec> {
    xs.iter()
        .enumerate()
        .map(|(index, x)| {
            let mut spec =
                OccurrenceSpec::at_identity(20 + u32::try_from(index).unwrap(), PATTERN_SITE);
            spec.translation = [*x, 0.0, 0.0];
            spec
        })
        .collect()
}

fn linear_spec(counts: [u32; 2]) -> PatternSpec<'static> {
    PatternSpec {
        frame: &XY,
        seed: 0,
        kind: 1,
        counts,
        steps: [0.04, 0.01],
        geometry: &[
            Member2d::Line([0.0, 0.0, 0.04, 0.0]),
            Member2d::Line([0.0, 0.0, 0.0, 0.01]),
        ],
        guid: true,
    }
}

fn pattern_feature(result: &DecodeResult) -> &Feature {
    let id = feature_id(PATTERN_OBJECT);
    result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id == id)
        .unwrap()
}

fn component_pattern(result: &DecodeResult) -> &ComponentPattern {
    match &pattern_feature(result).definition.operation {
        FeatureOperation::ComponentPattern(pattern) => pattern,
        other => panic!("expected a component pattern, found {other:?}"),
    }
}

#[test]
fn rectangular_pattern_states_seed_layout_and_instances() {
    let pattern = linear_spec([3, 1]);
    let references = references(&[0.0, 0.04, 0.08]);
    let result = decode_copies(&pattern, &references, &[(1, 0, 21), (2, 0, 22)], None);
    assert_eq!(count(&result, "assembly.pattern-unread"), 0);
    assert_eq!(result.ir().model.occurrences.len(), 3);
    let component = component_pattern(&result);
    let Picks::Named(members) = &component.seeds.picks else {
        panic!("named picks")
    };
    let [seed] = members.as_slice() else {
        panic!("one seed")
    };
    assert_eq!(seed.target, PickTarget::Component);
    let Some(PickContext::Occurrence(path)) = &seed.context else {
        panic!("an occurrence context")
    };
    assert_eq!(path.0[0].occurrence, StepRef::Occurrence(occurrence_id(20)));
    let PatternLayout::Linear(LinearLayout {
        first,
        second: Some(second),
        ..
    }) = &component.layout
    else {
        panic!("a linear layout")
    };
    for (run, want) in [(first, [3, 40]), (second, [1, 10])] {
        let Spacing::Pitch {
            count: Some(Dimension::Literal(count)),
            pitch: Some(Dimension::Literal(pitch)),
        } = &run.run.spacing
        else {
            panic!("a literal pitch")
        };
        assert_eq!(*count, want[0]);
        assert!((pitch.get() - f64::from(want[1])).abs() <= EPS_VALUE);
    }
    let indices: Vec<_> = component
        .instances
        .iter()
        .map(|instance| (instance.index.0.clone(), instance.occurrences.clone()))
        .collect();
    assert_eq!(
        indices,
        vec![
            (vec![1, 0], vec![occurrence_id(21)]),
            (vec![2, 0], vec![occurrence_id(22)]),
        ]
    );
    assert_eq!(result.ir().design.scopes.len(), 1);
}

fn occurrence_ids(result: &DecodeResult) -> Vec<OccurrenceId> {
    let occurrences = &result.ir().model.occurrences;
    occurrences.iter().map(|found| found.id.clone()).collect()
}

fn copy_role(mut references: Vec<OccurrenceSpec>) -> Vec<OccurrenceSpec> {
    for spec in references.iter_mut().skip(1) {
        spec.role = 0x40;
    }
    references
}

#[test]
fn every_listed_copy_reference_is_an_occurrence() {
    let pattern = linear_spec([3, 1]);
    let copies = [(1, 0, 21), (2, 0, 22), (2, 0, 23)];
    let places = [0.0, 0.04, 0.08, 0.08, 0.04];
    for references in [references(&places), copy_role(references(&places))] {
        let result = decode_copies(&pattern, &references, &copies, None);
        assert_eq!(
            occurrence_ids(&result),
            [20, 21, 22, 23, 24].map(occurrence_id)
        );
        assert_eq!(component_pattern(&result).instances.len(), 2);
        assert_eq!(count(&result, "assembly.pattern-unread"), 1);
    }
}

#[test]
fn circular_pattern_keeps_its_layout_native_with_count_and_step() {
    let pattern = three_arc_circle();
    let references = references(&[0.0, 0.04, 0.08]);
    let result = decode_copies(&pattern, &references, &[(1, 0, 21), (2, 0, 22)], None);
    let component = component_pattern(&result);
    assert!(matches!(component.layout, PatternLayout::Native(_)));
    assert_eq!(component.native_options.len(), 2);
    let indices: Vec<_> = component
        .instances
        .iter()
        .map(|instance| instance.index.0.clone())
        .collect();
    assert_eq!(indices, vec![vec![1], vec![2]]);
}

#[test]
fn a_circular_pattern_needs_no_known_arc_record_length() {
    for len in [51, 63, 64] {
        let arc = [Member2d::ArcRecord(ArcRecord {
            len,
            ..ArcRecord::long([0.0, 0.0, 0.01, 0.0, TAU], 1)
        })];
        let pattern = PatternSpec {
            geometry: &arc,
            ..three_arc_circle()
        };
        let references = references(&[0.0, 0.04, 0.08]);
        let result = decode_copies(&pattern, &references, &[(1, 0, 21), (2, 0, 22)], None);
        assert_eq!(count(&result, "assembly.pattern-unread"), 0, "{len}");
        let component = component_pattern(&result);
        assert_eq!(component.native_options.len(), 2, "{len}");
        assert_eq!(component.instances.len(), 2, "{len}");
    }
}

#[test]
fn a_pattern_that_does_not_read_keeps_every_copy_reference() {
    let pattern = linear_spec([3, 1]);
    let references = copy_role(references(&[0.0, 0.04, 0.08, 0.12]));
    let copies = [(1, 0, 21), (1, 0, 22)];
    let result = decode_copies(&pattern, &references, &copies, Some(20));
    assert_eq!(occurrence_ids(&result), [20, 21, 22, 23].map(occurrence_id));
}

#[test]
fn circular_copy_repeating_the_first_index_is_no_instance_of_the_pattern() {
    let pattern = three_arc_circle();
    let references = copy_role(references(&[0.0, 0.04, 0.08]));
    let copies = [(1, 0, 21), (1, 1, 22)];
    let result = decode_copies(&pattern, &references, &copies, None);
    assert_eq!(occurrence_ids(&result), [20, 21, 22].map(occurrence_id));
    assert_eq!(component_pattern(&result).instances.len(), 1);
}

#[test]
fn unreadable_copy_list_keeps_the_copy_references() {
    let pattern = linear_spec([3, 1]);
    let mut references = references(&[0.0, 0.04]);
    references[1].role = 0x40;
    let mut bytes = assembly_pattern_document(&AssemblyPatternSpec {
        pattern: &pattern,
        references: &references,
        copies: &[(1, 0, 21)],
        layout: None,
    });
    let item = [40, 0, 0, 0, 0x10, b'4', b'0', 0];
    let at = bytes.windows(item.len()).position(|w| w == item).unwrap();
    bytes[at + 5] = b'x';
    let result = decode(bytes);
    assert_eq!(result.ir().model.occurrences.len(), 2);
    assert_eq!(count(&result, "assembly.pattern-unread"), 1);
}

#[test]
fn a_pattern_layout_of_an_older_class_reports_its_assumed_layout() {
    let pattern = linear_spec([3, 1]);
    let references = references(&[0.0, 0.04, 0.08]);
    let spec = AssemblyPatternSpec {
        pattern: &pattern,
        references: &references,
        copies: &[(1, 0, 21), (2, 0, 22)],
        layout: None,
    };
    let older = decode(assembly_pattern_document_named(&spec, |name| match name {
        "CLSID_JPattern2d" => "Rectangular Pattern Object",
        "CLSID_JProfile" => "Profile Object",
        other => other,
    }));
    assert_eq!(count(&older, "assembly.pattern-unread"), 0);
    assert!(matches!(
        component_pattern(&older).layout,
        PatternLayout::Linear(_)
    ));
    assert_eq!(count(&older, "feature.legacy-operands-assumed"), 1);
    let current = decode(assembly_pattern_document(&spec));
    assert_eq!(count(&current, "feature.legacy-operands-assumed"), 0);
}
