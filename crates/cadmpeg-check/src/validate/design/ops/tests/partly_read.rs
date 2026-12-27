// SPDX-License-Identifier: Apache-2.0
//! Operations the decoder read in part.

use super::*;
use cadmpeg_ir::design::ops::dressup::{Chamfer, ChamferSet, ChamferSize};
use cadmpeg_ir::design::ops::sketch::TextContent;
use cadmpeg_ir::design::ops::surface::{CurveDefinition, CurveFeature, TextCurve, TextPlacement};

#[test]
fn a_native_option_frame_is_checked_in_a_nested_list() {
    let frame = cadmpeg_ir::design::construction::FrameValue {
        origin: cadmpeg_ir::units::FinitePoint3::ZERO,
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::X_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    let ir = extruding(|extrude| {
        extrude.native_options.insert(
            cadmpeg_ir::codec_name!("fcstd:frame"),
            NativeOption::List(vec![NativeOption::List(vec![NativeOption::Frame(
                frame.clone(),
            )])]),
        );
    });
    assert_finding(&ir, "design.native-option-frame-orthonormal");
}

#[test]
fn an_operand_an_operation_needs_is_absent_only_on_a_marked_feature() {
    let sized = |size: [Option<Dimension<PositiveLength>>; 3]| {
        FeatureOperation::Primitive(Box::new(Primitive {
            shape: PrimitiveShape::Box { size },
            placement: None,
            output: solid(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    };
    let size = || Some(Dimension::Literal(positive(1.0)));
    let absent = "design.operand-absent-feature-not-marked-unstated";
    assert_no_finding(&with(sized([size(), size(), size()])), absent);
    let mut partial = with(sized([size(), None, size()]));
    assert_finding(&partial, absent);
    partial.design.features[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert_no_finding(&partial, absent);

    let configured = partial.design.features[0].definition.clone();
    partial.design.features[0].unstated = None;
    partial.design.features[0].definition.operation = sized([size(), size(), size()]);
    let feature = partial.design.features[0].id.clone();
    partial.design.configurations[0].overrides.features.insert(
        feature,
        FeatureStateOverride {
            suppressed: None,
            definition: Some(configured),
        },
    );
    assert_finding(&partial, absent);
    partial.design.features[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert_no_finding(&partial, absent);
}

#[test]
fn a_run_states_the_member_of_its_spacing_that_was_read() {
    let spaced = |count, pitch| {
        let mut layout = linear_layout(None, 1);
        layout.first.run.spacing = Spacing::Pitch { count, pitch };
        with(pattern(PatternLayout::Linear(layout), Vec::new()))
    };
    let absent_rule = "design.operand-absent-feature-not-marked-unstated";
    let mut counted = spaced(Some(Dimension::Literal(3)), None);
    assert!(design_findings(&counted).iter().any(|finding| {
        finding.rule.as_str() == absent_rule && finding.message.contains("Spacing::Pitch.pitch")
    }));
    assert!(!design_findings(&counted).iter().any(|finding| {
        finding.rule.as_str() == absent_rule && finding.message.contains("Spacing::Pitch.count")
    }));
    counted.design.features[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert_no_finding(&counted, absent_rule);
    let mut none = spaced(Some(Dimension::Literal(0)), None);
    none.design.features[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert_finding(&none, "design.bounded-value");
}

#[test]
fn a_datum_can_state_its_kind_with_an_unread_construction() {
    use cadmpeg_ir::design::construction::{ConstructionInput, InputReference};
    let mut plane = unsolved_construction();
    plane.inputs.push(ConstructionInput {
        role: None,
        reference: Some(InputReference::Picks(unread())),
        value: None,
        reversed: None,
    });
    let datum = FeatureOperation::Datum(Box::new(Datum {
        element: DatumElement::Plane(plane),
        link: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    for rule in [
        "design.construction-no-input-no-step-no",
        "design.construction-input-neither-reference-nor-value",
        "design.construction-subject",
    ] {
        assert_no_finding(&with(datum.clone()), rule);
    }
}

#[test]
fn each_member_of_a_size_is_read_alone() {
    let chamfered = |size| {
        FeatureOperation::Chamfer(Box::new(Chamfer {
            sets: vec![ChamferSet {
                edges: unread(),
                size: Some(size),
                reference: None,
                flip: None,
                measure: None,
            }],
            controls: BlendControls {
                corner_style: None,
                corners: Vec::new(),
                limits: Vec::new(),
                keep: None,
                transitions: Vec::new(),
                overflow: None,
                keep_features: None,
                round_corners: None,
            },
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    };
    let listed = {
        let mut layout = linear_layout(None, 1);
        layout.first.run.spacing = Spacing::List(vec![None, Some(Dimension::Literal(length(1.0)))]);
        pattern(PatternLayout::Linear(layout), Vec::new())
    };
    for (operation, absent) in [
        (
            chamfered(ChamferSize::DistanceAngle {
                distance: Some(Dimension::Literal(positive(1.0))),
                angle: None,
            }),
            "ChamferSize::DistanceAngle.angle is absent",
        ),
        (
            chamfered(ChamferSize::Distances {
                first: None,
                second: Some(Dimension::Literal(positive(1.0))),
            }),
            "ChamferSize::Distances.first is absent",
        ),
        (listed, "Spacing::List is absent"),
    ] {
        let mut ir = with(operation);
        assert!(design_findings(&ir).iter().any(|finding| {
            finding.rule.as_str() == "design.operand-absent-feature-not-marked-unstated"
                && finding.message.contains(absent)
        }));
        ir.design.features[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        assert_no_finding(&ir, "design.operand-absent-feature-not-marked-unstated");
        let json = ir.to_canonical_json().expect("JSON");
        assert_eq!(CadIr::from_json(&json).expect("CADIR").design, ir.design);
    }
}

#[test]
fn a_text_curve_leaves_its_placement_out_only_on_a_marked_feature() {
    let absent = "design.operand-absent-feature-not-marked-unstated";
    let text = |placement| {
        FeatureOperation::Curve(Box::new(CurveFeature {
            definition: CurveDefinition::Text(TextCurve {
                text: TextContent {
                    content: cadmpeg_core::nonblank_literal!("plate label"),
                    font: None,
                    height: None,
                    width_factor: None,
                    angle: None,
                    horizontal: None,
                    vertical: None,
                    horizontal_box: None,
                    vertical_box: None,
                    tracking: None,
                    oblique: None,
                    filled: None,
                },
                placement,
            }),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    };
    let on_curve = TextPlacement::OnCurve { path: unread() };
    assert_no_finding(&with(text(Some(on_curve))), absent);
    let mut unplaced = with(text(None));
    assert_finding(&unplaced, absent);
    unplaced.design.features[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert_no_finding(&unplaced, absent);
    let json = unplaced.to_canonical_json().expect("JSON");
    assert_eq!(
        CadIr::from_json(&json).expect("CADIR").design,
        unplaced.design
    );
}

#[test]
fn a_marked_draft_may_leave_its_sides_unread() {
    let mut drafted = with(FeatureOperation::Draft(Box::new(Draft {
        sets: vec![DraftSet {
            faces: Some(named(vec![entity(NameKind::Face, 1)])),
            fixed: None,
            angle: Some(DraftAngle::One(Dimension::Literal(
                cadmpeg_ir::scalar::SlopeAngle::new(0.1).unwrap(),
            ))),
        }],
        pull: None,
        neutral: None,
        parting: None,
        steps: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })));
    let sides = "design.draft-states-none-neutral-parting-set";
    assert_warning(&drafted, sides);
    drafted.design.features[0].unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    assert_no_finding(&drafted, sides);
}
