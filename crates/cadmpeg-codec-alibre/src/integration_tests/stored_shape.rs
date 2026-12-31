// SPDX-License-Identifier: Apache-2.0
//! The settings of a loft and of a sweep that the stored faces of the
//! specimens prove, and changed copies of those faces that do not prove them.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{
    CouplingMode, Loft, LoftStyle, ScalingLaw, Sweep, SweepOrientation,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, SectionCondition};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::TorusSurface;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::Exactness;

use super::history::operation;
use super::{decode, LOFT, LOFT_HALF_WIDTH, LOFT_HEIGHT, P10A, P10B};
use crate::frame::{Frame, Vec2};
use crate::history::{Feature, History, Operation};
use crate::loss::AlibreLossCode;
use crate::sketch::{Curve, Primitive, Sketch, Support};

const LOFT_CIRCLE_RADIUS: f64 = 8.0;
const LOFT_FIT_MM: f64 = 0.003;
const LOFT_ROW: usize = 4;

fn loft_of(ir: &CadIr) -> &Loft {
    let FeatureOperation::Loft(loft) = operation(ir, "L1") else {
        panic!("loft");
    };
    loft
}

fn sweep_of(ir: &CadIr) -> &Sweep {
    let FeatureOperation::Sweep(sweep) = operation(ir, "Sweep3") else {
        panic!("sweep");
    };
    sweep
}

fn message(result: &DecodeResult, code: AlibreLossCode) -> &str {
    let mut found = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind());
    let loss = found.next().expect("the loss is reported");
    assert!(found.next().is_none());
    &loss.message
}

fn derived(result: &DecodeResult, name: &str) -> Vec<String> {
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap();
    result
        .source_fidelity()
        .annotations
        .exactness()
        .get(feature.id.as_str())
        .map(|note| {
            note.fields()
                .iter()
                .filter(|(_, exactness)| **exactness == Exactness::Derived)
                .map(|(field, _)| {
                    let field = String::from(field.clone());
                    field
                        .strip_prefix("definition.operation.value.")
                        .unwrap()
                        .to_owned()
                })
                .collect()
        })
        .unwrap_or_default()
}

fn text(options: &NativeOptions, name: &str) -> String {
    let Some((_, NativeOption::Text(Dimension::Literal(text)))) =
        options.iter().find(|(key, _)| key.as_str() == name)
    else {
        panic!("no text option {name}");
    };
    text.as_str().to_owned()
}

fn joints(loft: &Loft) -> Vec<[FinitePoint3; 2]> {
    let Some((_, NativeOption::List(joints))) = loft
        .native_options
        .iter()
        .find(|(key, _)| key.as_str() == "alibre:loft-joints")
    else {
        panic!("no joints");
    };
    joints
        .iter()
        .map(|joint| {
            let NativeOption::List(ends) = joint else {
                panic!("a joint is a list");
            };
            let [NativeOption::Point(first), NativeOption::Point(last)] = ends.as_slice() else {
                panic!("a joint has two points");
            };
            [*first, *last]
        })
        .collect()
}

#[test]
fn the_side_faces_of_the_loft_prove_a_straight_loft() {
    let result = decode(LOFT);
    let loft = loft_of(result.ir());
    assert_eq!(loft.shape.ruled, Some(Dimension::Literal(true)));
    assert!(loft.shape.style.is_none());
    for section in &loft.sections {
        assert_eq!(
            section.condition,
            Some(SectionCondition::Free { support: None })
        );
        assert!(section.seam.is_none());
    }
    assert_eq!(
        derived(&result, "L1"),
        [
            "correspondence",
            "native_options.alibre:loft-joints",
            "sections.0.condition",
            "sections.1.condition",
            "shape.ruled",
        ]
    );
    let attributes = text(&loft.native_options, "alibre:step-data-attributes");
    for value in ["Int(2048)", "Real(0.1)", "Int(4)"] {
        assert!(attributes.contains(value), "{attributes}");
    }
}

#[test]
fn the_loft_states_how_its_faces_match_the_sections() {
    let result = decode(LOFT);
    let loft = loft_of(result.ir());
    let correspondence = loft.correspondence.as_ref().unwrap();
    assert!(matches!(
        &correspondence.mode,
        Some(CouplingMode::Native(name)) if name.as_str() == "alibre:loft-joints"
    ));
    assert!(correspondence.connectors.is_empty());
    let joints = joints(loft);
    assert_eq!(joints.len(), 4);
    let nearest = LOFT_CIRCLE_RADIUS * std::f64::consts::FRAC_1_SQRT_2;
    for (corner, on_circle) in [
        ([1.0, 1.0], [LOFT_CIRCLE_RADIUS, 0.0]),
        ([-1.0, 1.0], [-nearest, nearest]),
        ([-1.0, -1.0], [-nearest, -nearest]),
        ([1.0, -1.0], [nearest, -nearest]),
    ] {
        let near = |at: &FinitePoint3, [x, y]: [f64; 2], z: f64| {
            (at.x - x).abs() <= LOFT_FIT_MM
                && (at.y - y).abs() <= LOFT_FIT_MM
                && (at.z - z).abs() <= LOFT_FIT_MM
        };
        assert!(
            joints.iter().any(|[first, last]| {
                near(first, corner.map(|side| side * LOFT_HALF_WIDTH), 0.0)
                    && near(last, on_circle, LOFT_HEIGHT)
            }),
            "{corner:?}"
        );
    }
    let message = message(&result, AlibreLossCode::HistoryLoftSettingsUnmapped);
    for part in [
        "are straight between the two sections",
        "no end condition shapes them at the first section",
        "no end condition shapes them at the last section",
        "3 end(s) of the 4 edges",
    ] {
        assert!(message.contains(part), "{message}");
    }
}

#[test]
fn the_faces_of_both_sweeps_prove_a_section_that_follows_the_path() {
    for bytes in [P10A, P10B] {
        let result = decode(bytes);
        let sweep = sweep_of(result.ir());
        assert_eq!(
            sweep.controls.orientation,
            Some(SweepOrientation::FollowPath)
        );
        assert_eq!(
            sweep.controls.scaling,
            Some(ScalingLaw::Taper(Dimension::Literal(Angle::ZERO)))
        );
        assert!(sweep.controls.twist.is_none());
        assert!(sweep.transition.is_none());
        let extent = sweep.extent.as_ref().unwrap();
        assert!(matches!(
            extent.along,
            Some(Dimension::Literal(whole)) if whole.get().total_cmp(&1.0).is_eq()
        ));
        assert!(extent.against.is_none());
        assert_eq!(
            derived(&result, "Sweep3"),
            ["controls.orientation", "controls.scaling", "extent"]
        );
        assert_eq!(
            text(&sweep.native_options, "alibre:path-condition"),
            "SWEEPENTIREPATHCONDITION"
        );
        let attributes = text(&sweep.native_options, "alibre:step-data-attributes");
        assert!(attributes.contains("Int(2)"), "{attributes}");
        let message = message(&result, AlibreLossCode::HistorySweepSettingsUnmapped);
        for part in [
            "SWEEPENTIREPATHCONDITION",
            "the section keeps its angle to the path",
            "a twist of circles and arcs about the path does not show",
            "the path has no sharp corner",
        ] {
            assert!(message.contains(part), "{message}");
        }
    }
}

const UPRIGHT: Frame = Frame {
    origin: [0.0; 3],
    x: [1.0, 0.0, 0.0],
    y: [0.0, 1.0, 0.0],
    z: [0.0, 0.0, 1.0],
};

fn sketch(record: u32, frame: Frame, curves: Vec<Curve>) -> Feature {
    Feature {
        record,
        name: format!("S{record}"),
        operation: Operation::Sketch(Box::new(Sketch {
            record: record * 10,
            name: format!("S{record}"),
            frame,
            support: Support::Plane(0),
            primitives: curves
                .into_iter()
                .zip(record * 10 + 1..)
                .map(|(curve, record)| Primitive {
                    record,
                    curve,
                    number: None,
                })
                .collect(),
            points: Vec::new(),
            constraints: Vec::new(),
        })),
    }
}

fn history(sketches: [Feature; 2], name: &str, operation: Operation) -> History {
    let mut features = vec![Feature {
        record: 1,
        name: "XY-Plane".to_owned(),
        operation: Operation::Plane { frame: UPRIGHT },
    }];
    features.extend(sketches);
    features.push(Feature {
        record: 4,
        name: name.to_owned(),
        operation,
    });
    History {
        features,
        ..History::default()
    }
}

fn loft_history() -> History {
    let half = LOFT_HALF_WIDTH;
    let corners: [Vec2; 4] = [[half, half], [-half, half], [-half, -half], [half, -half]];
    let sides = (0..4)
        .map(|at| Curve::Line {
            start: corners[at],
            end: corners[(at + 1) % 4],
        })
        .collect();
    let above = Frame {
        origin: [0.0, 0.0, LOFT_HEIGHT],
        ..UPRIGHT
    };
    let circle = vec![Curve::Circle {
        center: [0.0, 0.0],
        radius: LOFT_CIRCLE_RADIUS,
    }];
    history(
        [sketch(2, UPRIGHT, sides), sketch(3, above, circle)],
        "L1",
        Operation::Loft {
            sections: vec![1, 2],
            attributes: Vec::new(),
        },
    )
}

fn sweep_history() -> History {
    let path = vec![
        Curve::Line {
            start: [0.0, 0.0],
            end: [30.0, 0.0],
        },
        Curve::Arc {
            center: [30.0, 10.0],
            radius: 10.0,
            start: [30.0, 0.0],
            end: [40.0, 10.0],
        },
        Curve::Line {
            start: [40.0, 10.0],
            end: [40.0, 30.0],
        },
    ];
    let across = Frame {
        origin: [0.0; 3],
        x: UPRIGHT.y,
        y: UPRIGHT.z,
        z: UPRIGHT.x,
    };
    let circle = vec![Curve::Circle {
        center: [0.0, 0.0],
        radius: 2.0,
    }];
    history(
        [sketch(2, UPRIGHT, path), sketch(3, across, circle)],
        "Sweep3",
        Operation::Sweep {
            profile: 2,
            path: vec![1],
            attributes: Vec::new(),
            condition: None,
        },
    )
}

fn projected(
    bytes: &[u8],
    history: &History,
    code: AlibreLossCode,
    change: impl FnOnce(&mut CadIr),
) -> (FeatureOperation, String) {
    let decoded = decode(bytes);
    let mut ir = CadIr::empty();
    ir.tolerances = decoded.ir().tolerances;
    ir.geometry = decoded.ir().geometry.clone();
    change(&mut ir);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let definition = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    );
    let mut losses = Vec::new();
    crate::design::project(&ctx, &mut ir, history, None, &definition, &mut losses).unwrap();
    let loss = losses
        .iter()
        .find(|loss| loss.code == code.kind())
        .expect("the loss is reported");
    let feature = ir.design.features[3].definition.operation.clone();
    (feature, loss.message.clone())
}

fn projected_loft(history: &History, change: impl FnOnce(&mut CadIr)) -> (Loft, String) {
    let code = AlibreLossCode::HistoryLoftSettingsUnmapped;
    let (operation, message) = projected(LOFT, history, code, change);
    let FeatureOperation::Loft(loft) = operation else {
        panic!("loft");
    };
    (*loft, message)
}

fn projected_sweep(history: &History, change: impl FnOnce(&mut CadIr)) -> (Sweep, String) {
    let code = AlibreLossCode::HistorySweepSettingsUnmapped;
    let (operation, message) = projected(P10A, history, code, change);
    let FeatureOperation::Sweep(sweep) = operation else {
        panic!("sweep");
    };
    (*sweep, message)
}

fn move_poles(ir: &mut CadIr, change: impl Fn(&[Vec<FinitePoint3>], usize) -> FinitePoint3) {
    let mut faces = 0;
    for surface in &mut ir.geometry.surfaces {
        let SurfaceGeometry::Procedural {
            cache: Some(SolvedSurfaceGeometry::Nurbs(nurbs)),
            ..
        } = &mut surface.geometry
        else {
            continue;
        };
        move_face(nurbs, &change);
        faces += 1;
    }
    assert_eq!(faces, 4);
}

fn move_face(
    nurbs: &mut NurbsSurface,
    change: &impl Fn(&[Vec<FinitePoint3>], usize) -> FinitePoint3,
) {
    let rows = nurbs.pole_grid().points();
    assert!(rows.iter().all(|row| row.len() == LOFT_ROW));
    nurbs
        .try_map_control_points(|index, _| Ok::<_, std::convert::Infallible>(change(&rows, index)))
        .unwrap();
}

fn upright(rows: &[Vec<FinitePoint3>], index: usize) -> FinitePoint3 {
    let row = &rows[index / LOFT_ROW];
    let (first, last) = (row[0].get(), row[LOFT_ROW - 1].get());
    let up = Vector3::new(0.0, 0.0, last.z - first.z);
    let moved = match index % LOFT_ROW {
        0 => first,
        1 => first.translated(up, 1.0 / 3.0),
        2 => last.translated(up, -1.0 / 3.0),
        _ => last,
    };
    FinitePoint3::new(moved).unwrap()
}

#[test]
fn faces_that_leave_the_sections_upright_state_a_normal_end_and_no_plain_loft() {
    let (loft, message) = projected_loft(&loft_history(), |ir| move_poles(ir, upright));
    assert_eq!(loft.shape.ruled, Some(Dimension::Literal(false)));
    assert!(matches!(
        &loft.shape.style,
        Some(LoftStyle::Native(name)) if name.as_str() == "alibre:not-straight"
    ));
    for section in &loft.sections {
        assert_eq!(
            section.condition,
            Some(SectionCondition::NormalToProfile {
                angle: Some(Dimension::Literal(Angle::ZERO)),
                weight: None,
            })
        );
    }
    for part in [
        "a plain loft is not the shape of the part",
        "leave the first section normal to its plane, with a derivative of 20.0000 to 20.0000 mm",
        "1.0000 to 1.0000 times the distance between the planes of the sections",
    ] {
        assert!(message.contains(part), "{message}");
    }
}

#[test]
fn faces_that_are_not_straight_and_not_normal_state_no_end_condition() {
    let (loft, message) = projected_loft(&loft_history(), |ir| {
        move_poles(ir, |rows, index| {
            let pole = rows[index / LOFT_ROW][index % LOFT_ROW];
            if index % LOFT_ROW == 1 {
                let aside = Vector3::new(1.0, 0.0, 0.0);
                FinitePoint3::new(pole.get().translated(aside, 1.0)).unwrap()
            } else {
                pole
            }
        });
    });
    assert_eq!(loft.shape.ruled, Some(Dimension::Literal(false)));
    assert!(loft.shape.style.is_some());
    assert!(loft
        .sections
        .iter()
        .all(|section| section.condition.is_none()));
    assert!(
        message.contains("in directions that differ along it, so its end condition is not known"),
        "{message}"
    );
}

fn assert_open_loft(loft: &Loft) {
    assert!(loft.shape.ruled.is_none());
    assert!(loft.shape.style.is_none());
    assert!(loft.correspondence.is_none());
    assert!(loft
        .sections
        .iter()
        .all(|section| section.condition.is_none()));
    assert!(!loft
        .native_options
        .keys()
        .any(|key| key.as_str() == "alibre:loft-joints"));
}

fn assert_open_sweep(sweep: &Sweep) {
    assert!(sweep.controls.orientation.is_none());
    assert!(sweep.controls.twist.is_none());
    assert!(sweep.controls.scaling.is_none());
    assert!(sweep.extent.is_none());
    assert!(sweep.transition.is_none());
}

#[test]
fn a_section_of_another_size_proves_nothing_about_the_loft() {
    let mut history = loft_history();
    let Operation::Sketch(circle) = &mut history.features[2].operation else {
        panic!("sketch");
    };
    circle.primitives[0].curve = Curve::Circle {
        center: [0.0, 0.0],
        radius: LOFT_CIRCLE_RADIUS + 0.1,
    };
    let (loft, message) = projected_loft(&history, |_| {});
    assert_open_loft(&loft);
    assert!(
        message.contains("does not lie on the curves of its section"),
        "{message}"
    );
}

#[test]
fn a_loft_of_three_sections_is_not_compared() {
    let mut history = loft_history();
    let Operation::Loft { sections, .. } = &mut history.features[3].operation else {
        panic!("loft");
    };
    sections.push(1);
    let (loft, message) = projected_loft(&history, |_| {});
    assert_open_loft(&loft);
    assert_eq!(loft.sections.len(), 3);
    assert!(message.contains("two sketch sections"), "{message}");
}

#[test]
fn another_feature_that_makes_a_body_leaves_the_settings_open() {
    let extra = || Feature {
        record: 5,
        name: "later".to_owned(),
        operation: Operation::Unmapped("SHELLOPERATION".to_owned()),
    };
    let mut history = loft_history();
    history.features.push(extra());
    let (loft, message) = projected_loft(&history, |_| {});
    assert_open_loft(&loft);
    assert!(message.contains("another feature of the part"), "{message}");
    let mut history = sweep_history();
    history.features.push(extra());
    let (sweep, message) = projected_sweep(&history, |_| {});
    assert_open_sweep(&sweep);
    assert!(message.contains("another feature of the part"), "{message}");
}

#[test]
fn a_state_that_does_not_read_leaves_the_settings_open() {
    let mut history = loft_history();
    history.first_unread = Some(4);
    let (loft, _) = projected_loft(&history, |_| {});
    assert_open_loft(&loft);
}

#[test]
fn loft_keeps_unread_section_and_refuses_without_false_loss_when_all_fail() {
    let project_with = |sections: Vec<usize>| {
        let mut history = loft_history();
        let Operation::Loft {
            sections: target, ..
        } = &mut history.features[3].operation
        else {
            panic!("loft");
        };
        *target = sections;
        let decoded = decode(LOFT);
        let mut ir = CadIr::empty();
        ir.tolerances = decoded.ir().tolerances;
        ir.geometry = decoded.ir().geometry.clone();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        let definition = ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("alibre", "model", "product-definition"),
            cadmpeg_ir::identity_key!("root"),
        );
        let mut losses = Vec::new();
        let res = crate::design::project(&ctx, &mut ir, &history, None, &definition, &mut losses);
        (res, ir, losses)
    };

    let (partial_res, partial_ir, partial_losses) = project_with(vec![1, 99]);
    partial_res.expect("partial loft must succeed");
    let FeatureOperation::Loft(partial_loft) =
        partial_ir.design.features[3].definition.operation.clone()
    else {
        panic!("expected partial loft");
    };
    assert_eq!(partial_loft.sections.len(), 2);
    let cadmpeg_ir::design::ops::swept::SectionForm::Profile(unread) =
        &partial_loft.sections[1].form
    else {
        panic!("expected profile section");
    };
    assert_eq!(unread.picks, cadmpeg_ir::design::selection::Picks::Unread);
    assert!(partial_losses.iter().any(|loss| {
        loss.code == AlibreLossCode::HistoryOperationUnmapped.kind()
            && loss.message.contains("1 loft section(s)")
    }));

    let (all_bad_res, _, all_bad_losses) = project_with(vec![98, 99]);
    assert!(all_bad_res.is_err());
    assert!(!all_bad_losses
        .iter()
        .any(|loss| loss.message.contains("were kept as unread")));
}

#[test]
fn a_part_with_no_body_leaves_the_settings_open() {
    let (sweep, message) = projected_sweep(&sweep_history(), |ir| ir.geometry.bodies.clear());
    assert_open_sweep(&sweep);
    assert!(message.contains("does not store one body"), "{message}");
}

#[test]
fn a_bend_of_another_size_proves_nothing_about_the_sweep() {
    let (sweep, message) = projected_sweep(&sweep_history(), |ir| {
        let mut bends = 0;
        for surface in &mut ir.geometry.surfaces {
            if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) =
                &mut surface.geometry
            {
                *torus = TorusSurface::try_new(
                    torus.center().get(),
                    *torus.frame().axis().as_raw(),
                    *torus.frame().reference().as_raw(),
                    torus.major_radius().get(),
                    torus.minor_radius().get() * 1.1,
                )
                .unwrap();
                bends += 1;
            }
        }
        assert_eq!(bends, 1);
    });
    assert_open_sweep(&sweep);
    assert!(
        message.contains("keeps its size and its angle to the path"),
        "{message}"
    );
}
