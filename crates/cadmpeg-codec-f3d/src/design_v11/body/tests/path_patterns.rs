// SPDX-License-Identifier: Apache-2.0
//! The start point, the Compute option and the assumed frame of path patterns.

use std::f64::consts::FRAC_PI_2;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::body::{PatternMethod, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{PatternLayout, RunSides, Spacing};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity};
use cadmpeg_ir::design::options::{NativeOptions, SymmetricMeasure};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_ir::units::FinitePoint2;

use super::{entity, group, path_document, path_pattern, path_settings, Document, STREAM};
use crate::loss::F3dLossCode;
use crate::records::identity::Located;
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::topology::extrude_selection::DesignOperandRole;

/// The curves that a path picks.
#[derive(Clone, Copy)]
enum Follow {
    /// The path member resolves to no curve.
    Unread,
    Line,
    Arc,
    LineAndArc,
    /// A half circle and its chord.
    Closed,
}

impl Follow {
    fn curves(self) -> Vec<PlanarCurve> {
        let line = |[u, v]: [f64; 2], [end_u, end_v]: [f64; 2]| PlanarCurve::Line {
            start: FinitePoint2::new(Point2::new(u, v)).unwrap(),
            end: FinitePoint2::new(Point2::new(end_u, end_v)).unwrap(),
        };
        let arc = |start, end| PlanarCurve::Arc {
            center: FinitePoint2::new(Point2::new(40.0, 30.0)).unwrap(),
            radius: PositiveLength::new(20.0).unwrap(),
            start: Angle::new(start).unwrap(),
            end: Angle::new(end).unwrap(),
        };
        match self {
            Self::Unread => Vec::new(),
            Self::Line => vec![line([10.0, 10.0], [40.0, 10.0])],
            Self::Arc => vec![arc(-FRAC_PI_2, 0.0)],
            Self::LineAndArc => vec![line([10.0, 10.0], [40.0, 10.0]), arc(-FRAC_PI_2, 0.0)],
            Self::Closed => vec![arc(-FRAC_PI_2, FRAC_PI_2), line([40.0, 50.0], [40.0, 10.0])],
        }
    }
}

/// Make the path members of `document` the curves `follow` of a planar Sketch.
fn follow_curves(document: &mut Document, follow: Follow) {
    let curves = follow.curves();
    if curves.is_empty() {
        return;
    }
    let mut members = Vec::new();
    for (record, curve) in (400_u32..).step_by(10).zip(curves) {
        members.push(record);
        let identity = u64::from(record) + 1_000;
        let native_id = format!("{STREAM}:sketch-curve#{record}");
        let mut wire = json::to_value(entity(record, 600, None)).unwrap();
        wire["primary_identity_offset"] = 29.into();
        wire["secondary_identity"] = identity.into();
        wire["secondary_identity_offset"] = 37.into();
        wire["next_byte_offset"] = 45.into();
        document
            .records
            .design_entity_selection_operands
            .push(json::from_value(wire).unwrap());
        document
            .records
            .sketch_curve_identities
            .push(SketchCurveIdentity {
                id: native_id.clone(),
                record_index: record,
                owner_reference: Some(600),
                geometry_group: None,
                class_tag: "372".to_owned().try_into().unwrap(),
                byte_offset: 0,
                geometry_offset: 0,
                entity_genesis: None,
                primary_id: identity.try_into().unwrap(),
                secondary_id: 0,
                geometry: None,
                planar_z_noise: None,
                tail_marker: None,
                construction: None,
                fixed: None,
            });
        document.sketches.entities.push(SketchEntity {
            id: SketchEntityId::mint(format!("synthetic:test:sketch-entity#{record}")).unwrap(),
            sketch: SketchId::mint("synthetic:test:sketch#path").unwrap(),
            definition: EntityDefinition::Free(curve),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: cadmpeg_ir::native::native_record_id(&native_id),
        });
    }
    document.records.design_construction_operand_groups[0] =
        group(0, 333, &members, DesignOperandRole::ROLE_0X5);
}

/// The settings of a path pattern with a start point.
#[derive(Clone, Copy)]
struct Start {
    /// The spacing in millimetres.
    distance: f64,
    /// The stored distance to the first instance, in centimetres.
    first: Option<f64>,
    fraction: Option<f64>,
    flipped: bool,
    symmetric: bool,
    total: Option<bool>,
    follow: Follow,
}

/// A step of 12 mm less a quarter of a path of 30 mm.
const ONE_SIDED: Start = Start {
    distance: 12.0,
    first: Some(0.45),
    fraction: Some(0.25),
    flipped: false,
    symmetric: false,
    total: Some(false),
    follow: Follow::Line,
};

/// A path pattern of five instances with the settings `start`.
fn start_document(start: Start) -> Document {
    let mut document = path_document(false);
    follow_curves(&mut document, start.follow);
    let real = |value: Option<f64>| {
        value.map(|value| Located {
            value: crate::test_support::real(value),
            offset: 0,
        })
    };
    let settings = path_settings(&mut document);
    settings.first_distance = real(start.first);
    settings.start_fraction = real(start.fraction);
    settings.flipped.as_mut().unwrap().value = start.flipped;
    settings.symmetric.as_mut().unwrap().value = start.symmetric;
    settings.total_extent = start.total.map(|value| Located { value, offset: 0 });
    document.parameters[0].value = Some(ParameterValue::Integer(5));
    document.parameters[1].value = Some(ParameterValue::Number(crate::test_support::real(
        start.distance,
    )));
    document
}

fn both_sides() -> RunSides<Length> {
    RunSides::Symmetric {
        count: Some(SymmetricMeasure::Total),
        extent: None,
    }
}

const START_POINT: &str = "a start point that is not the start of the path";

/// Instance `k` lies at `k` times the stored first distance in the run
/// direction, and a negative distance turns the run around. The reading is
/// settled where the settings give the length of the picked path.
#[test]
fn a_path_pattern_with_a_start_point_steps_by_its_first_distance() {
    let settled = [
        (ONE_SIDED, 4.5, RunSides::One),
        (
            Start {
                distance: 5.0,
                first: Some(-0.25),
                ..ONE_SIDED
            },
            2.5,
            RunSides::Against,
        ),
        (
            Start {
                distance: 5.0,
                first: Some(-1.75),
                fraction: Some(0.75),
                flipped: true,
                ..ONE_SIDED
            },
            17.5,
            RunSides::One,
        ),
        (
            Start {
                distance: 5.0,
                first: Some(-0.25),
                symmetric: true,
                ..ONE_SIDED
            },
            2.5,
            both_sides(),
        ),
        (
            Start {
                flipped: true,
                ..ONE_SIDED
            },
            4.5,
            RunSides::Against,
        ),
        // The extent of 60 mm less 7.5 mm, over four steps.
        (
            Start {
                distance: 60.0,
                first: Some(1.3125),
                total: Some(true),
                ..ONE_SIDED
            },
            13.125,
            RunSides::One,
        ),
    ];
    let assumed = [
        // The path is 37.5 mm long and the picked line 30 mm.
        (
            Start {
                fraction: Some(0.2),
                ..ONE_SIDED
            },
            4.5,
            RunSides::One,
        ),
        (
            Start {
                total: Some(true),
                ..ONE_SIDED
            },
            4.5,
            RunSides::One,
        ),
        (
            Start {
                total: None,
                ..ONE_SIDED
            },
            4.5,
            RunSides::One,
        ),
        (
            Start {
                distance: 5.0,
                first: Some(-0.285),
                follow: Follow::Unread,
                ..ONE_SIDED
            },
            2.85,
            RunSides::Against,
        ),
    ];
    let flipped_extent = Start {
        distance: 60.0,
        first: Some(1.3125),
        total: Some(true),
        flipped: true,
        ..ONE_SIDED
    };
    let cases = settled
        .into_iter()
        .map(|case| (case, false, false))
        .chain(assumed.into_iter().map(|case| (case, true, true)))
        .chain([((flipped_extent, 13.125, RunSides::Against), true, false)]);
    for ((start, step, sides), assumption, unplaced) in cases {
        let stated = start_document(start).stated();
        assert_eq!(
            stated.noted(F3dLossCode::FeaturePathPatternStartPlacementAssumed),
            assumption
        );
        assert_eq!(stated.lost(START_POINT), unplaced);
        let FeatureOperation::Pattern(pattern) = &stated.operation else {
            panic!("expected a pattern")
        };
        let PatternLayout::Path { run, .. } = &pattern.layout else {
            panic!("expected a path layout")
        };
        let Spacing::Pitch {
            count: Some(Dimension::Parameter(_)),
            pitch: Some(Dimension::Literal(pitch)),
        } = &run.spacing
        else {
            panic!("expected a pitch: {:?}", run.spacing)
        };
        assert!((pitch.get() - step).abs() < 1e-12, "{pitch:?}");
        assert_eq!(run.sides, Some(sides));
        let mut options = vec![
            "f3d:path_distance",
            "f3d:path_flipped",
            "f3d:path_start",
            "f3d:path_start_fraction",
        ];
        options.extend(start.total.map(|_| "f3d:path_total_extent"));
        assert_eq!(option_names(&pattern.native_options), options);
    }
}

/// On an open path of lines and arcs the step is settled while the run stays
/// on the path. The layout does not hold the start point of a curved path.
#[test]
fn a_path_pattern_from_a_start_point_of_a_curved_path_settles_its_step() {
    let arc = 20.0 * FRAC_PI_2;
    let from = |follow, length: f64, distance: f64| Start {
        distance,
        first: Some((distance - 0.25 * length) / 10.0),
        follow,
        ..ONE_SIDED
    };
    let on_arc = from(Follow::Arc, arc, 12.0);
    for (start, assumption) in [
        (on_arc, false),
        (from(Follow::Arc, arc, 5.0), false),
        (from(Follow::LineAndArc, 30.0 + arc, 26.0), false),
        // The last instance lies past the end of the arc.
        (from(Follow::Arc, arc, 14.0), true),
        // The picked arc is half of the path.
        (from(Follow::Arc, 2.0 * arc, 20.0), true),
        (from(Follow::Closed, 40.0 + 2.0 * arc, 30.0), true),
        (
            Start {
                flipped: true,
                ..on_arc
            },
            true,
        ),
        (
            Start {
                symmetric: true,
                ..on_arc
            },
            true,
        ),
    ] {
        let stated = start_document(start).stated();
        assert_eq!(
            stated.noted(F3dLossCode::FeaturePathPatternStartPlacementAssumed),
            assumption
        );
        assert!(stated.lost(START_POINT));
    }
}

/// Without a stored first distance or a start fraction no pitch is stated.
#[test]
fn a_path_pattern_without_its_first_distance_keeps_its_spacing_native() {
    for (first, fraction, symmetric) in [
        (None, Some(0.25), false),
        (Some(0.0), Some(0.25), false),
        (Some(0.45), None, false),
        (None, Some(0.25), true),
    ] {
        let start = Start {
            first,
            fraction,
            symmetric,
            ..ONE_SIDED
        };
        let stated = start_document(start).stated();
        assert!(stated.lost(START_POINT));
        assert!(!stated.noted(F3dLossCode::FeaturePathPatternStartPlacementAssumed));
        let FeatureOperation::Pattern(pattern) = &stated.operation else {
            panic!("expected a pattern")
        };
        let PatternLayout::Path { run, .. } = &pattern.layout else {
            panic!("expected a path layout")
        };
        assert_eq!(
            run.spacing,
            Spacing::Native(cadmpeg_core::nonblank_literal!("f3d:path_spacing"))
        );
        assert_eq!(run.sides, symmetric.then(both_sides));
        let mut options = vec![
            "f3d:path_count",
            "f3d:path_distance",
            "f3d:path_flipped",
            "f3d:path_start",
        ];
        options.extend(fraction.map(|_| "f3d:path_start_fraction"));
        options.push("f3d:path_total_extent");
        assert_eq!(option_names(&pattern.native_options), options);
    }
}

fn option_names(options: &NativeOptions) -> Vec<String> {
    options.keys().map(ToString::to_string).collect()
}

/// The Compute option is the method of feature seeds, and a setting of other
/// seeds.
#[test]
fn a_path_pattern_states_its_compute_option() {
    let adjust = PatternMethod::Adjust { against: None };
    for (option, expected) in [
        (Some(0), Some(adjust.clone())),
        (Some(1), Some(PatternMethod::Identical)),
        (Some(2), Some(adjust)),
        (None, None),
    ] {
        for features in [true, false] {
            let mut document = path_document(false);
            if features {
                document = document.entities([entity(336, 40, None)]);
                document.records.design_construction_operand_groups[1] =
                    group(1, 335, &[336], DesignOperandRole::BODIES_A);
            }
            path_settings(&mut document).compute_option =
                option.map(|value| Located { value, offset: 0 });
            let stated = document.stated();
            assert_eq!(stated.lost("the Compute option"), option.is_none());
            assert_eq!(
                stated.noted(F3dLossCode::FeaturePatternOptimizedComputeAssumed),
                features && option == Some(0)
            );
            let FeatureOperation::Pattern(pattern) = &stated.operation else {
                panic!("expected a pattern")
            };
            let setting = pattern
                .source_settings
                .get(&cadmpeg_ir::codec_name!("f3d:compute_option"));
            if let PatternSeeds::Features { method, .. } = &pattern.seeds {
                assert!(features && setting.is_none());
                assert_eq!(*method, expected);
            } else {
                assert!(!features);
                assert_eq!(setting.is_some(), option.is_some());
            }
        }
    }
}

/// Settings that are read at fixed places are stated and charged.
#[test]
fn path_settings_of_an_assumed_frame_are_charged() {
    let mut document = path_document(false);
    path_settings(&mut document).assumed_frame = true;
    let stated = document.stated();
    assert!(stated.complete());
    assert!(stated.noted(F3dLossCode::FeaturePathPatternSettingsFrameAssumed));
    assert!(!path_pattern(false).noted(F3dLossCode::FeaturePathPatternSettingsFrameAssumed));
}
