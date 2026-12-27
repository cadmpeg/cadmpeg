// SPDX-License-Identifier: Apache-2.0
//! Round-trip and validation checks for #3568 (`HemForm` length basis and
//! `FlatOrOpen`) and #3570 (`Span::Symmetric.limit` and
//! `HolePositions::PointsAndPlaced`).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;

use super::*;
use cadmpeg_ir::design::construction::{kinds, Construction, FrameValue};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{FeatureId, SheetMetalRuleId};
use cadmpeg_ir::design::ops::dressup::CenterSource;
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendPosition, Hem, HemForm, HemLengthBasis, HemSide, NormalSide, SheetMetal,
    SheetMetalKind, SheetMetalRule,
};
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, SketchPlane};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use cadmpeg_ir::design::options::{Boolean, BooleanOp, SolidOutput, SymmetricMeasure};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use cadmpeg_ir::ReadOptions;

fn round_trip_cadir(ir: &CadIr) -> CadIr {
    let bytes = json::to_vec(ir).expect("serialize CadIr");
    let (document, report, _) = CadIr::read(&bytes, &ReadOptions::default())
        .expect("decode CadIr")
        .without_sidecar();
    assert!(report.is_empty(), "unexpected read findings: {report:#?}");
    document
}

fn non_negative(value: f64) -> NonNegativeLength {
    NonNegativeLength::new(value).unwrap()
}

fn sheet_rule(id_key: &str, thickness: f64) -> SheetMetalRule {
    SheetMetalRule {
        id: id::<SheetMetalRuleId>("sheet-metal-rule", id_key),
        scope: id("definition", "part"),
        name: Some(NonBlankString::new(id_key.to_owned()).unwrap()),
        thickness: Some(Dimension::Literal(positive(thickness))),
        bend: bend(),
        allowance: Some(BendAllowance::KFactor(Dimension::Literal(
            FiniteReal::new(0.44).unwrap(),
        ))),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

fn hem_design(thickness: f64, form: HemForm) -> CadIr {
    let rule = sheet_rule("sheet", thickness);
    let rule_id = rule.id.clone();
    let mut ir = with(FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind: SheetMetalKind::Wall {
            profile: unread(),
            thickness: None,
            side: Some(NormalSide::Along),
            rule: Some(rule_id.clone()),
        },
        allowance: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })));
    ir.design.sheet_metal_rules.push(rule);
    if let Some(Feature { definition, .. }) = ir.design.features.get_mut(1) {
        definition.operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
            kind: SheetMetalKind::Hem(Hem {
                edges: unread(),
                form,
                side: Some(HemSide::SelectedEdgeFace),
                position: Some(BendPosition::AtEdge),
                rule: Some(rule_id),
            }),
            allowance: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }));
    }
    ir
}

fn decoded_hem_form(ir: &CadIr) -> &HemForm {
    let FeatureOperation::SheetMetal(sheet) = &ir.design.features[1].definition.operation else {
        panic!("expected sheet-metal hem feature");
    };
    let SheetMetalKind::Hem(hem) = &sheet.kind else {
        panic!("expected Hem");
    };
    &hem.form
}

#[test]
fn hem_flat_and_open_preserve_length_basis_and_flat_or_open_uncertainty() {
    let len = || Some(Dimension::Literal(positive(10.0)));
    let flat_gap = Some(Dimension::Literal(non_negative(0.2)));
    let open_gap = Some(Dimension::Literal(positive(1.0)));

    for basis in [HemLengthBasis::Developed, HemLengthBasis::OuterApex] {
        for (is_flat, form) in [
            (
                true,
                HemForm::Flat {
                    length: len(),
                    length_basis: Some(basis),
                    gap: flat_gap.clone(),
                },
            ),
            (
                false,
                HemForm::Open {
                    length: len(),
                    length_basis: Some(basis),
                    gap: open_gap.clone(),
                },
            ),
        ] {
            let mut ir = hem_design(1.5, form);
            assert_no_design_finding(&ir);
            let decoded = round_trip_cadir(&ir);
            assert_no_design_finding(&decoded);

            match decoded_hem_form(&decoded) {
                HemForm::Flat {
                    length: Some(Dimension::Literal(d)),
                    length_basis: Some(b),
                    ..
                } if is_flat => {
                    assert_eq!(d.get(), 10.0);
                    assert_eq!(*b, basis);
                }
                HemForm::Open {
                    length: Some(Dimension::Literal(d)),
                    length_basis: Some(b),
                    ..
                } if !is_flat => {
                    assert_eq!(d.get(), 10.0);
                    assert_eq!(*b, basis);
                }
                other => panic!("unexpected decoded form: {other:?}"),
            }

            ir.design.sheet_metal_rules[0].thickness = Some(Dimension::Literal(positive(2.5)));
            if let FeatureOperation::SheetMetal(sheet) =
                &mut ir.design.features[1].definition.operation
            {
                if let SheetMetalKind::Hem(hem) = &mut sheet.kind {
                    match &mut hem.form {
                        HemForm::Flat { gap, .. } => {
                            *gap = Some(Dimension::Literal(non_negative(0.8)));
                        }
                        HemForm::Open { gap, .. } => {
                            *gap = Some(Dimension::Literal(positive(3.0)));
                        }
                        _ => panic!("unexpected branch"),
                    }
                }
            }
            let updated = round_trip_cadir(&ir);
            assert_no_design_finding(&updated);
            match decoded_hem_form(&updated) {
                HemForm::Flat {
                    length: Some(Dimension::Literal(d)),
                    length_basis: Some(b),
                    gap: Some(Dimension::Literal(g)),
                } if is_flat => {
                    assert_eq!(d.get(), 10.0);
                    assert_eq!(*b, basis);
                    assert_eq!(g.get(), 0.8);
                }
                HemForm::Open {
                    length: Some(Dimension::Literal(d)),
                    length_basis: Some(b),
                    gap: Some(Dimension::Literal(g)),
                } if !is_flat => {
                    assert_eq!(d.get(), 10.0);
                    assert_eq!(*b, basis);
                    assert_eq!(g.get(), 3.0);
                }
                other => panic!("unexpected updated form: {other:?}"),
            }
        }
    }

    let unresolved = hem_design(
        1.5,
        HemForm::FlatOrOpen {
            length: len(),
            length_basis: Some(HemLengthBasis::Developed),
            gap: Some(Dimension::Literal(non_negative(0.5))),
        },
    );
    assert_no_design_finding(&unresolved);
    let decoded = round_trip_cadir(&unresolved);
    assert_no_design_finding(&decoded);
    match decoded_hem_form(&decoded) {
        HemForm::FlatOrOpen {
            length: Some(Dimension::Literal(d)),
            length_basis: Some(b),
            gap: Some(Dimension::Literal(g)),
        } => {
            assert_eq!(d.get(), 10.0);
            assert_eq!(*b, HemLengthBasis::Developed);
            assert_eq!(g.get(), 0.5);
        }
        other => panic!("expected FlatOrOpen, got {other:?}"),
    }
}

fn placed_frame(origin: [f64; 3]) -> Construction<kinds::Frame> {
    Construction {
        resolved: Some(FrameValue {
            origin: FinitePoint3::new(Point3::from(origin)).unwrap(),
            x_axis: UnitVector3::X_AXIS,
            y_axis: UnitVector3::Y_AXIS,
            z_axis: UnitVector3::Z_AXIS,
        }),
        ..unsolved_construction()
    }
}

fn base_with_internal_sketch(plane_origin: [f64; 3]) -> CadIr {
    let mut base_extrude = extrude();
    base_extrude.profile = unread();
    base_extrude.span = Some(Span::Between {
        start: Box::new(Limit::AtOrigin),
        end: Box::new(Limit::Amount(Dimension::Literal(length(10.0)))),
    });
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[0].definition.operation = FeatureOperation::Extrude(Box::new(base_extrude));

    let mut sketch_feature =
        cadmpeg_ir::test_support::design::unresolved("sketch", OperationFamily::Sketch);
    sketch_feature.definition.operation = FeatureOperation::Sketch(sketch_id("profile"));
    ir.design.features.push(sketch_feature);
    if let Container::Ordered { members, .. } = &mut ir.design.containers[0] {
        members.insert(1, Member::Feature(feature("sketch")));
    }

    let mut sketch = profile_sketch();
    sketch.owner = feature("sketch");
    sketch.plane = SketchPlane::Placed(Box::new(placed_frame(plane_origin)));
    ir.design.sketches.push(sketch);
    ir
}

fn cut_design(span: Span<Length>, plane_origin: [f64; 3]) -> CadIr {
    let mut ir = base_with_internal_sketch(plane_origin);
    let cut = Extrude {
        profile: named(vec![sketch_pick()]),
        loops: None,
        direction: Some(ExtrudeDirection::ProfileNormal { reversed: None }),
        origin: Some(ExtrudeOrigin::ProfilePlane),
        span: Some(span),
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: None,
            boolean: Some(Boolean::Apply {
                op: BooleanOp::Cut,
                targets: Some(Targets::All {}),
            }),
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    ir.design.features[1].definition.operation = FeatureOperation::Extrude(Box::new(cut));
    ir
}

#[test]
fn symmetric_through_all_cut_remains_distinct_from_two_through_all_limits() {
    let sym_span = Span::Symmetric {
        amount: None,
        measure: None,
        limit: Some(Box::new(Limit::ThroughAll)),
    };
    let between_span = Span::Between {
        start: Box::new(Limit::ThroughAll),
        end: Box::new(Limit::ThroughAll),
    };

    for origin in [[0.0, 0.0, 5.0], [0.0, 0.0, 8.0]] {
        let sym_ir = cut_design(sym_span.clone(), origin);
        let between_ir = cut_design(between_span.clone(), origin);

        assert_no_design_finding(&sym_ir);
        assert_no_design_finding(&between_ir);

        let sym_decoded = round_trip_cadir(&sym_ir);
        let between_decoded = round_trip_cadir(&between_ir);
        assert_no_design_finding(&sym_decoded);
        assert_no_design_finding(&between_decoded);

        let FeatureOperation::Extrude(sym_ex) =
            &sym_decoded.design.features[1].definition.operation
        else {
            panic!("expected extrude");
        };
        let FeatureOperation::Extrude(between_ex) =
            &between_decoded.design.features[1].definition.operation
        else {
            panic!("expected extrude");
        };
        assert_eq!(sym_ex.span.as_ref(), Some(&sym_span));
        assert_eq!(between_ex.span.as_ref(), Some(&between_span));
        assert_ne!(sym_ex.span, between_ex.span);

        let SketchPlane::Placed(frame) = &sym_decoded.design.sketches[0].plane else {
            panic!("expected placed sketch plane");
        };
        assert_eq!(
            frame.resolved.as_ref().unwrap().origin.get(),
            Point3::from(origin)
        );
    }

    assert_finding(
        &cut_design(
            Span::Symmetric {
                amount: Some(Dimension::Literal(length(5.0))),
                measure: None,
                limit: Some(Box::new(Limit::ThroughAll)),
            },
            [0.0, 0.0, 5.0],
        ),
        "design.span-symmetric-states-both-limit-and-amount",
    );
    assert_finding(
        &cut_design(
            Span::Symmetric {
                amount: None,
                measure: Some(SymmetricMeasure::Total),
                limit: Some(Box::new(Limit::ThroughAll)),
            },
            [0.0, 0.0, 5.0],
        ),
        "design.span-symmetric-states-both-limit-and-amount",
    );
    assert_finding(
        &cut_design(
            Span::Symmetric {
                amount: None,
                measure: None,
                limit: Some(Box::new(Limit::AtOrigin)),
            },
            [0.0, 0.0, 5.0],
        ),
        "design.span-symmetric-limit-invalid",
    );
}

fn placed_point(coords: [f64; 3]) -> Construction<kinds::Point> {
    Construction {
        resolved: Some(FinitePoint3::new(Point3::from(coords)).unwrap()),
        ..unsolved_construction()
    }
}

fn hole_with_points_and_placed(placed_coords: Vec<[f64; 3]>, whole_sketch: bool) -> CadIr {
    let mut ir = base_with_internal_sketch([0.0, 0.0, 5.0]);
    ir.design.sketch_entities.extend([
        sketch_entity("p1", PlanarCurve::Point(point(10.0, 20.0)), Vec::new()),
        sketch_entity("p2", PlanarCurve::Point(point(30.0, 40.0)), Vec::new()),
    ]);

    let FeatureOperation::Hole(mut base_hole) = hole(None, false) else {
        panic!("unexpected branch");
    };
    base_hole.thread = None;
    base_hole.targets = Some(Targets::All {});
    base_hole.positions = HolePositions::PointsAndPlaced {
        points: if whole_sketch {
            named(vec![sketch_pick()])
        } else {
            named(vec![sketch_entity_pick("p1"), sketch_entity_pick("p2")])
        },
        centers: whole_sketch.then(|| BTreeSet::from([CenterSource::Points])),
        placed: placed_coords.into_iter().map(placed_point).collect(),
    };
    ir.design.features[1].definition.operation = FeatureOperation::Hole(base_hole);
    ir
}

#[test]
fn hole_retains_points_and_placed_and_reports_disagreement() {
    let matching = hole_with_points_and_placed(vec![[10.0, 20.0, 5.0], [30.0, 40.0, 5.0]], false);
    assert_no_design_finding(&matching);
    let matching_decoded = round_trip_cadir(&matching);
    assert_no_design_finding(&matching_decoded);
    let FeatureOperation::Hole(matching_hole) =
        &matching_decoded.design.features[1].definition.operation
    else {
        panic!("expected Hole");
    };
    assert!(matches!(
        &matching_hole.positions,
        HolePositions::PointsAndPlaced { placed, .. } if placed.len() == 2
    ));

    let disagreeing =
        hole_with_points_and_placed(vec![[10.0, 20.0, 5.0], [31.0, 40.0, 5.0]], false);
    let disagreeing_decoded = round_trip_cadir(&disagreeing);
    let FeatureOperation::Hole(disagreeing_hole) =
        &disagreeing_decoded.design.features[1].definition.operation
    else {
        panic!("expected Hole");
    };
    match &disagreeing_hole.positions {
        HolePositions::PointsAndPlaced { points, placed, .. } => {
            assert_eq!(placed.len(), 2);
            assert_eq!(
                placed[1].resolved.unwrap().get(),
                Point3::new(31.0, 40.0, 5.0)
            );
            assert!(matches!(points.picks, Picks::Named(_)));
        }
        other => panic!("expected PointsAndPlaced, got {other:?}"),
    }
    assert_finding(
        &disagreeing_decoded,
        "design.holepositions-points-and-placed-disagree",
    );

    let sketch_matching =
        hole_with_points_and_placed(vec![[30.0, 40.0, 5.0], [10.0, 20.0, 5.0]], true);
    assert_no_design_finding(&sketch_matching);
    let sketch_disagreeing =
        hole_with_points_and_placed(vec![[30.0, 40.0, 5.0], [10.0, 22.0, 5.0]], true);
    assert_finding(
        &sketch_disagreeing,
        "design.holepositions-points-and-placed-disagree",
    );

    let empty_placed = hole_with_points_and_placed(Vec::new(), false);
    assert_finding(
        &empty_placed,
        "design.holepositions-placed-holds-no-construction",
    );
    let _ = id::<FeatureId>("feature", "unused");
}
