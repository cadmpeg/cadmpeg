// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::construction::{InputReference, Relation};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude as IrExtrude, ExtrudeDirection};
use cadmpeg_ir::design::options::{BodyForm, Thickness};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_test_support::losses::charged_kind;

use crate::decode::design_v11::tests::{
    design_findings, history, install_measures, operation, project_history, sketch,
};
use crate::loss::NxLossCode;
use crate::native::operation::{Definition, Extrude, Operation, PickedFace};
use crate::om::datum_definitions::extrudes::{DirectionSource, ThinOffsets};
use crate::om::datum_definitions::DatumTarget;
use crate::om::feature_constructions::{
    FeatureBooleanMode, ResolvedExtrudeLimit, ResolvedExtrudeLimits,
};

fn sketch_of(operation: &Operation) -> SketchId {
    let Definition::Sketch(record) = &operation.definition else {
        panic!("a sketch");
    };
    record.id.clone()
}

fn body() -> Operation {
    let parameters = std::collections::BTreeMap::new();
    operation("body", "BODY", Definition::Native { parameters })
}

fn face() -> PickedFace {
    PickedFace {
        feature: body().id,
        label: 7,
        curve: None,
    }
}

/// An extrude of the sketch `a` whose operands all read.
fn complete() -> Extrude {
    let distance = |name: &str| ResolvedExtrudeLimit::Distance(name.to_owned());
    Extrude {
        sketch: Some(sketch_of(&sketch("a"))),
        direction: Some(UnitVector3::Z_AXIS),
        source: Some(DirectionSource::Sketch {
            sketch: sketch_of(&sketch("a")),
            against: false,
        }),
        limits: Some(ResolvedExtrudeLimits::Between {
            start: distance("p1"),
            end: distance("p2"),
        }),
        boolean: Some(FeatureBooleanMode::Create),
        form: Some(BodyForm::Solid),
        operands_read: true,
        ..Extrude::default()
    }
}

/// The extrude behind the sketches `a` and `b` and a body, and whether the loss
/// for an incomplete construction is charged. The part has the lengths `p1` to
/// `p4` of 0, 2, -3, and 4, and the angle `p5`.
fn projected(extrude: Extrude) -> (IrExtrude, Feature, bool) {
    let mut ir = CadIr::empty();
    install_measures(
        &mut ir,
        &[
            ("1", "p1", "0", "mm"),
            ("2", "p2", "2", "mm"),
            ("3", "p3", "-3", "mm"),
            ("4", "p4", "4", "mm"),
            ("5", "p5", "30", "degrees"),
        ],
    );
    let extrude = operation("extrude", "EXTRUDE", Definition::Extrude(Box::new(extrude)));
    let operations = vec![sketch("a"), sketch("b"), body(), extrude];
    let losses = project_history(&mut ir, &history(operations));
    assert_eq!(design_findings(&ir), Vec::<String>::new());
    let feature = ir.design.features.last().expect("an extrude").clone();
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("an extrude");
    };
    let code = NxLossCode::FeatureConstructionIncomplete;
    let charged = charged_kind(&losses, &code.kind());
    let charged = charged.iter().any(|loss| loss.contains("EXTRUDE"));
    (extrude.as_ref().clone(), feature.clone(), charged)
}

#[test]
fn an_extrude_with_all_operands_is_complete() {
    for against in [false, true] {
        let sketch = sketch_of(&sketch("a"));
        let (extrude, feature, incomplete) = projected(Extrude {
            source: Some(DirectionSource::Sketch { sketch, against }),
            ..complete()
        });
        let normal = ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(against)),
        };
        assert_eq!(extrude.direction, Some(normal));
        assert_eq!(feature.unstated, None);
        assert!(!incomplete);
    }
}

#[test]
fn an_extrude_without_one_operand_is_not_complete() {
    let without: [fn(&mut Extrude); 7] = [
        |extrude| extrude.operands_read = false,
        |extrude| extrude.sketch = None,
        |extrude| extrude.direction = None,
        |extrude| extrude.source = None,
        |extrude| extrude.limits = None,
        |extrude| extrude.boolean = None,
        |extrude| extrude.form = None,
    ];
    for (place, remove) in without.into_iter().enumerate() {
        let mut extrude = complete();
        remove(&mut extrude);
        let (_, feature, incomplete) = projected(extrude);
        assert!(incomplete, "{place}");
        // The design states an unread profile and an unread direction itself.
        assert_eq!(
            feature.unstated.is_none(),
            [1, 3].contains(&place),
            "{place}"
        );
    }
    // The body that the Boolean changes is not read.
    let (_, feature, incomplete) = projected(Extrude {
        boolean: Some(FeatureBooleanMode::Subtract),
        ..complete()
    });
    assert!(incomplete);
    assert_eq!(feature.unstated, None);
}

#[test]
fn another_sketch_and_a_face_are_picked() {
    let other = sketch_of(&sketch("b"));
    let on_sketch = DirectionSource::Sketch {
        sketch: other.clone(),
        against: true,
    };
    let on_face = DirectionSource::Face {
        face: face(),
        against: true,
    };
    for source in [on_sketch, on_face] {
        let is_sketch = matches!(source, DirectionSource::Sketch { .. });
        let (extrude, _, incomplete) = projected(Extrude {
            source: Some(source),
            ..complete()
        });
        let Some(ExtrudeDirection::Along { direction, .. }) = &extrude.direction else {
            panic!("a constructed direction");
        };
        let [input] = direction.inputs.as_slice() else {
            panic!("one input");
        };
        assert_eq!(direction.resolved, Some(UnitVector3::Z_AXIS));
        assert_eq!(input.reversed, Some(true));
        let role = input.role.as_ref().expect("a role");
        assert_eq!(role.relation, Relation::Parallel);
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("a pick");
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("a named pick");
        };
        match &picks.as_slice()[0].target {
            PickTarget::Sketch(sketch) => assert!(is_sketch && *sketch == other),
            PickTarget::Entity(_) => assert!(!is_sketch),
            other => panic!("a sketch or a face: {other:?}"),
        }
        assert!(!incomplete);
    }
    let (extrude, _, incomplete) = projected(Extrude {
        source: Some(DirectionSource::Fixed),
        ..complete()
    });
    assert_eq!(extrude.direction_inputs(), []);
    assert!(!incomplete);
}

#[test]
fn a_limit_at_a_face_picks_the_face() {
    let limits = ResolvedExtrudeLimits::Between {
        start: ResolvedExtrudeLimit::Distance("p1".to_owned()),
        end: ResolvedExtrudeLimit::Selected,
    };
    for target in [None, Some(DatumTarget::Face(face()))] {
        let is_named = target.is_some();
        let (extrude, feature, incomplete) = projected(Extrude {
            limits: Some(limits.clone()),
            until: [None, target],
            ..complete()
        });
        let Some(Span::Between { end, .. }) = &extrude.span else {
            panic!("two limits");
        };
        let Limit::ToGeometry { target, .. } = &**end else {
            panic!("a limit at a face");
        };
        assert_eq!(matches!(target.picks, Picks::Named(_)), is_named);
        assert_eq!(incomplete, !is_named);
        assert_eq!(feature.unstated, None);
    }
}

#[test]
fn a_thin_wall_states_the_offset_that_is_not_zero() {
    let wall = |start: &str, end: &str| {
        let offsets = ThinOffsets {
            start: start.to_owned(),
            end: end.to_owned(),
        };
        let (extrude, ..) = projected(Extrude {
            wall: Some(offsets),
            ..complete()
        });
        let Some(BodyForm::Thin(wall)) = extrude.output.body else {
            panic!("a thin wall");
        };
        wall.thickness
    };
    for (start, end, negated) in [("p1", "p2", false), ("p3", "p1", true)] {
        let Thickness::OneSide {
            value: Some(value),
            side: None,
        } = wall(start, end)
        else {
            panic!("a wall of one thickness");
        };
        assert_eq!(matches!(value, Dimension::Negated(_)), negated);
    }
    for (start, end) in [("p2", "p4"), ("p1", "p1"), ("p1", "missing")] {
        let Thickness::Native(text) = wall(start, end) else {
            panic!("the two offsets");
        };
        assert_eq!(text.as_str(), format!("start {start}, end {end}"));
    }
}

#[test]
fn a_taper_states_its_angle_toward_the_end() {
    for (angle, is_read) in [("p5", true), ("p2", false)] {
        let (extrude, feature, incomplete) = projected(Extrude {
            taper: Some(angle.to_owned()),
            ..complete()
        });
        let end = extrude.draft.and_then(|draft| draft.end);
        assert_eq!(matches!(end, Some(Dimension::Parameter(_))), is_read);
        assert_eq!(incomplete, !is_read);
        assert_eq!(feature.unstated.is_none(), is_read);
    }
}
