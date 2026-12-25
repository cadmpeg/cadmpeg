// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::feature::path_features::DesignPipeConstruction;
use crate::test_support::pipe::{Config, Fixture, SectionFrame};

#[test]
fn pipe_of_unread_section_shape_keeps_its_size() {
    let mut scope = scope(DesignFeatureKind::Pipe);
    let DesignScopePayloadMut::Pipe(slot) = scope.payload_mut() else {
        panic!("pipe scope")
    };
    *slot = Some(DesignPipeConstruction {
        operation: crate::records::feature::extrude::DesignExtrudeOperation::NewBody,
        operation_offset: 0,
        is_hollow: false,
        is_hollow_offset: 0,
        opaque_post_operation: cadmpeg_ir::native::bytes::NativeBytes::from([0, 0]),
        opaque_post_operation_offset: 0,
        record_indexes: [30, 31, 32, 33],
        point_selection: None,
        section: None,
    });
    let stated = Document::new([scope])
        .groups([group(0, 100, &[101], DesignOperandRole::ROLE_0X5)])
        .stated();
    assert!(stated.marked && stated.lost("the section size"));
    let FeatureOperation::Sweep(sweep) = stated.operation else {
        panic!("expected a sweep")
    };
    assert!(matches!(
        &sweep.section,
        SweepSection::Generated { shape: SectionShape::Native(kind), .. }
            if kind.as_str() == "f3d:pipe-section"
    ));
    assert_eq!(names(&sweep.path), [101]);
}

#[test]
fn a_pipe_without_a_point_selection_sweeps_its_whole_path_from_a_unit_fraction() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (fractions, point_version, assumed) in [
        ([1.0, 1.0], None, false),
        ([1.0, 0.0], None, false),
        ([0.0, 1.0], None, false),
        ([0.0, 0.0], None, true),
        ([1.0, 0.5], None, true),
        ([0.25, 0.75], None, true),
        ([1.0, 1.0], Some(2), true),
        ([1.0, 0.0], Some(3), true),
    ] {
        let native = Fixture::new(Config {
            values: [fractions[0], fractions[1], 0.6, 0.15],
            point_version,
            ..Config::default()
        })
        .decode(&ctx)
        .unwrap();
        let mut document = Document::new([]);
        document.records = native.into();
        assert_eq!(
            document
                .stated()
                .noted(F3dLossCode::FeaturePipePathParameterizationAssumed),
            assumed,
            "{fractions:?}, point {point_version:?}"
        );
    }
}

#[test]
fn a_pipe_that_cuts_states_its_target_bodies() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    // The body group of the fixture is record 300, and its member record 400.
    for body_role in [4, 8] {
        let native = Fixture::new(Config {
            operation: 2,
            body_role,
            ..Config::default()
        })
        .decode(&ctx)
        .unwrap();
        let mut document = Document::new([]);
        document.records = native.into();
        let stated = document.stated();
        assert!(!stated.lost("the target bodies"));
        let FeatureOperation::Sweep(sweep) = stated.operation else {
            panic!("expected a sweep")
        };
        let Some(Boolean::Apply {
            op: BooleanOp::Cut,
            targets: Some(Targets::Selected(targets)),
        }) = &sweep.output.boolean
        else {
            panic!("expected a cut with targets")
        };
        assert_eq!(names(targets), [400]);
    }
}

/// A Pipe scope holds no sweep orientation, so a Pipe whose records are all
/// read holds no operand that its sweep does not state.
#[test]
fn pipe_whose_records_are_all_read_is_complete() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for hollow in [false, true] {
        let native = Fixture::new(Config {
            hollow,
            values: [0.25, 0.75, 0.6, 0.15],
            section: Some(SectionFrame::of(0)),
            ..Config::default()
        })
        .decode(&ctx)
        .unwrap();
        let mut document = Document::new([]);
        document.records = native.into();
        let stated = document.stated();
        assert!(stated.complete());
        let FeatureOperation::Sweep(sweep) = stated.operation else {
            panic!("expected a sweep")
        };
        assert_eq!(names(&sweep.path), [410]);
        assert_eq!(sweep.controls.orientation, None);
        let fraction = |value| Some(Dimension::Literal(Fraction::new(value).unwrap()));
        assert_eq!(
            sweep.extent,
            Some(PathExtent {
                along: fraction(0.25),
                against: fraction(0.75),
            })
        );
        let length = |value| Some(Dimension::Literal(PositiveLength::new(value).unwrap()));
        assert_eq!(
            sweep.section,
            SweepSection::Generated {
                shape: SectionShape::Circle {
                    diameter: length(6.0),
                    inner_diameter: None,
                },
                turn: None,
            }
        );
        let wall = match &sweep.output.body {
            Some(BodyForm::Thin(wall)) => Some(&wall.thickness),
            _ => None,
        };
        assert_eq!(
            wall,
            hollow
                .then(|| Thickness::OneSide {
                    value: length(1.5),
                    side: Some(WallSide::Inside),
                })
                .as_ref()
        );
    }
}
