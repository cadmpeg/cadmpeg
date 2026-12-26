// SPDX-License-Identifier: Apache-2.0
//! Sketches: every type in both spaces, written, read back strictly, and
//! written again, and the stated wire forms.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::num::NonZeroU32;

use cadmpeg_core::json;

use super::{native_options, point2};
use crate::design::construction::{kinds, Construction, ConstructionKind, FrameValue};
use crate::design::evaluation::EvaluationStatus;
use crate::design::feature::LinkState;
use crate::design::ids::SpatialSketchConstraintId;
use crate::design::ids::{
    SketchConstraintId, SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId,
};
use crate::design::names::{NativeName, NativeNameValue};
use crate::design::ops::shared::tests::fixtures::{
    angle, bound, construction, id, length, lit, point as point3, positive, real, selection, text,
    unread,
};
use crate::design::ops::sketch::{
    BlockInstance, BoundedCurve, DefiningRole, Derivation, DerivationMode, EntityDefinition,
    EntityForm, EntityRole, InterpolatedSpline, Operand, Planar, PlanarCurve, Sketch,
    SketchConstraint, SketchEntity, SketchLoop, SketchPlane, SketchRelation, SketchSolve,
    SketchSpace, SketchText, SolveState, Spatial, SpatialCurve, SpatialSketch, SplineHandle,
    TextAlign, TextContent, TextHorizontalBox, TextLayout, TextVerticalBox,
};
use crate::design::options::NativeOptions;
use crate::design::selection::{BoundaryUse, Fragment};
use crate::document::{CadIr, Design};
use crate::geometry::analytic::LineCurve;
use crate::geometry::InlineCurve;
use crate::test_support::nurbs;
use crate::test_support::round_trip::{refuses, round_trip, to_value};
use crate::topology::IncreasingParameterInterval;
use crate::transform::Transform2;
use crate::units::FinitePoint3;
use crate::units::{UnitVector2, UnitVector3};

/// The ids, a direction, and curves of one sketch space.
trait Fixture: SketchSpace + Clone + Debug + PartialEq {
    fn sketch(key: u32) -> Self::Sketch;
    fn entity(key: u32) -> Self::Entity;
    fn constraint(key: u32) -> Self::Constraint;
    fn direction() -> Self::Direction;
    fn curves() -> Vec<Self::Curve>;
}

impl Fixture for Planar {
    fn sketch(key: u32) -> SketchId {
        id("sketch", key)
    }

    fn entity(key: u32) -> SketchEntityId {
        id("sketch-entity", key)
    }

    fn constraint(key: u32) -> SketchConstraintId {
        id("sketch-constraint", key)
    }

    fn direction() -> UnitVector2 {
        unit2(0.6, 0.8)
    }

    fn curves() -> Vec<PlanarCurve> {
        planar_curves()
    }
}

impl Fixture for Spatial {
    fn sketch(key: u32) -> SpatialSketchId {
        id("spatial-sketch", key)
    }

    fn entity(key: u32) -> SpatialSketchEntityId {
        id("spatial-sketch-entity", key)
    }

    fn constraint(key: u32) -> SpatialSketchConstraintId {
        id("spatial-sketch-constraint", key)
    }

    fn direction() -> UnitVector3 {
        UnitVector3::Y_AXIS
    }

    fn curves() -> Vec<SpatialCurve> {
        spatial_curves()
    }
}

fn unit2(x: f64, y: f64) -> UnitVector2 {
    UnitVector2::new([x, y]).unwrap()
}

fn frame() -> Construction<kinds::Frame> {
    construction(Some(FrameValue {
        origin: point3(0.0, 0.0, 0.0),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    }))
}

fn unbuilt<K: ConstructionKind>() -> Construction<K> {
    Construction {
        after: Vec::new(),
        ..construction(None)
    }
}

fn native_name() -> NativeName {
    NativeName {
        codec: crate::codec_id!("sldprt"),
        value: NativeNameValue::Integers(vec![12]),
    }
}

fn sketch_planes() -> Vec<SketchPlane> {
    vec![
        SketchPlane::Placed(Box::new(frame())),
        SketchPlane::Placed(Box::new(unbuilt())),
        SketchPlane::Block,
    ]
}

fn solves() -> Vec<SketchSolve> {
    vec![
        SketchSolve {
            state: Some(SolveState::Full),
            status: EvaluationStatus::Current,
        },
        SketchSolve {
            state: None,
            status: EvaluationStatus::Stale,
        },
    ]
}

fn sketch_loops() -> Vec<SketchLoop> {
    let piece = BoundaryUse {
        fragment: Some(Fragment {
            ends: Some([point2(1.0, 0.0), point2(0.0, 1.0)]),
            ..Fragment::of(1, 3)
        }),
        reversed: Some(true),
        ..BoundaryUse::whole(id("sketch-entity", 2))
    };
    vec![
        SketchLoop::Boundary(vec![
            BoundaryUse {
                reversed: Some(false),
                ..BoundaryUse::whole(id("sketch-entity", 1))
            },
            piece,
        ]),
        SketchLoop::Unread,
        SketchLoop::Boundary(vec![BoundaryUse::whole(id("sketch-entity", 3))]),
    ]
}

fn sketches() -> Vec<Sketch> {
    sketch_planes()
        .into_iter()
        .zip(solves().into_iter().cycle())
        .enumerate()
        .map(|(key, (plane, solve))| {
            let named = key % 2 == 0;
            Sketch {
                loops: if named { sketch_loops() } else { Vec::new() },
                id: id("sketch", u32::try_from(key).unwrap()),
                owner: id("feature", 1),
                name: named.then(|| "Sketch1".to_owned()),
                plane,
                origin: named.then_some(crate::design::ops::sketch::SketchOrigin::DesignOriginFoot),
                solve,
                native_options: native_options(),
                source_settings: NativeOptions::new(),
                native_ref: named
                    .then(|| crate::ids::Identity::new("sldprt:history:sketch#3").unwrap()),
            }
        })
        .collect()
}

fn spatial_sketches() -> Vec<SpatialSketch> {
    vec![
        SpatialSketch {
            id: id("spatial-sketch", 1),
            owner: id("feature", 2),
            name: Some("3DSketch1".to_owned()),
            solve: solves().remove(0),
            native_options: NativeOptions::new(),
            source_settings: native_options(),
            native_ref: Some(crate::ids::Identity::new("sldprt:history:sketch#4").unwrap()),
        },
        SpatialSketch {
            id: id("spatial-sketch", 2),
            owner: id("feature", 3),
            name: None,
            solve: solves().remove(1),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        },
    ]
}

fn line_carrier() -> InlineCurve {
    InlineCurve::Line(LineCurve::new(FinitePoint3::ZERO, UnitVector3::X_AXIS))
}

fn spatial_curves() -> Vec<SpatialCurve> {
    vec![
        SpatialCurve::Point(point3(1.0, 2.0, 3.0)),
        SpatialCurve::Bounded(BoundedCurve {
            carrier: line_carrier(),
            range: IncreasingParameterInterval::new([0.0, 4.0]),
        }),
        SpatialCurve::Bounded(BoundedCurve {
            carrier: line_carrier(),
            range: None,
        }),
    ]
}

fn planar_curves() -> Vec<PlanarCurve> {
    let mut curves = vec![
        PlanarCurve::Point(point2(1.0, 2.0)),
        PlanarCurve::Line {
            start: point2(0.0, 0.0),
            end: point2(3.0, 4.0),
        },
        PlanarCurve::InfiniteLine {
            through: point2(0.0, 1.0),
            direction: unit2(1.0, 0.0),
        },
        PlanarCurve::Circle {
            center: point2(0.0, 0.0),
            radius: positive(5.0),
        },
        PlanarCurve::Arc {
            center: point2(1.0, 1.0),
            radius: positive(2.0),
            start: angle(0.0),
            end: angle(1.5),
        },
        PlanarCurve::Ellipse {
            center: point2(0.0, 0.0),
            major: unit2(0.6, 0.8),
            radii: [positive(4.0), positive(2.0)],
            range: Some([angle(0.0), angle(3.0)]),
        },
        PlanarCurve::Ellipse {
            center: point2(0.0, 0.0),
            major: unit2(0.0, 1.0),
            radii: [positive(4.0), positive(2.0)],
            range: None,
        },
        PlanarCurve::Parabola {
            vertex: point2(0.0, 0.0),
            axis: unit2(0.0, 1.0),
            focal: positive(1.5),
            range: Some([real(-2.0), real(2.0)]),
        },
        PlanarCurve::Hyperbola {
            center: point2(0.0, 0.0),
            major: unit2(1.0, 0.0),
            radii: [positive(3.0), positive(1.0)],
            range: None,
        },
        PlanarCurve::Nurbs(nurbs::pcurve()),
    ];
    curves.extend(spatial_curves().into_iter().map(PlanarCurve::Spatial));
    curves
}

fn entity_roles<S: Fixture>() -> Vec<EntityRole<S>> {
    vec![
        EntityRole {
            of: S::entity(1),
            role: DefiningRole::Start,
        },
        EntityRole {
            of: S::entity(2),
            role: DefiningRole::Pole(1),
        },
    ]
}

fn spline_handles<S: Fixture>() -> Vec<SplineHandle<S>> {
    vec![
        SplineHandle {
            direction: Some(S::direction()),
            magnitude: Some(lit(real(1.5))),
            curvature: Some(real(0.25)),
        },
        SplineHandle {
            direction: None,
            magnitude: Some(bound(3)),
            curvature: None,
        },
    ]
}

fn interpolated_splines<S: Fixture>() -> Vec<InterpolatedSpline<S>> {
    vec![
        InterpolatedSpline {
            degree: NonZeroU32::new(3),
            closed: Some(false),
            handles: spline_handles()
                .into_iter()
                .enumerate()
                .map(|(fit, handle)| (u32::try_from(fit * 4).unwrap(), handle))
                .collect(),
        },
        InterpolatedSpline {
            degree: None,
            closed: None,
            handles: BTreeMap::new(),
        },
    ]
}

fn derivations() -> Vec<Derivation> {
    vec![
        Derivation {
            mode: DerivationMode::Project,
            source: selection(7),
            piece: Some(2),
            link: Some(LinkState::Broken),
        },
        Derivation {
            mode: DerivationMode::Include,
            source: unread(),
            piece: None,
            link: None,
        },
    ]
}

fn text_contents() -> Vec<TextContent> {
    vec![
        TextContent {
            content: text("CADMPEG"),
            font: Some(text("Arial")),
            height: Some(lit(length(5.0))),
            width_factor: Some(lit(real(1.2))),
            angle: Some(lit(angle(0.5))),
            horizontal: Some(TextAlign::Center),
            vertical: Some(TextAlign::Start),
            horizontal_box: Some(TextHorizontalBox::Pen),
            vertical_box: Some(TextVerticalBox::CapHeight),
            tracking: Some(lit(length(0.2))),
            oblique: Some(lit(angle(0.1))),
            filled: Some(lit(false)),
        },
        TextContent {
            content: text("A"),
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
    ]
}

fn text_layouts<S: Fixture>() -> Vec<TextLayout<S>> {
    vec![
        TextLayout::Frame(vec![S::entity(1), S::entity(2)]),
        TextLayout::Path {
            curve: S::entity(3),
            reversed: Some(true),
        },
        TextLayout::Path {
            curve: S::entity(4),
            reversed: None,
        },
    ]
}

fn sketch_texts<S: Fixture>() -> Vec<SketchText<S>> {
    let mut layouts = text_layouts::<S>()
        .into_iter()
        .map(Some)
        .collect::<Vec<_>>();
    layouts.push(None);
    layouts
        .into_iter()
        .zip(text_contents().into_iter().cycle())
        .map(|(layout, text)| SketchText { text, layout })
        .collect()
}

fn block_instances() -> Vec<BlockInstance> {
    vec![
        BlockInstance {
            block: id("sketch", 9),
            angle: Some(lit(angle(0.75))),
            scale: Some(lit(real(2.0))),
            placement: Some(
                Transform2::affine([[0.0, -2.0, 10.0], [2.0, 0.0, 20.0]]).expect("finite map"),
            ),
        },
        BlockInstance {
            block: id("sketch", 9),
            angle: None,
            scale: None,
            placement: None,
        },
        BlockInstance {
            block: id("sketch", 9),
            angle: None,
            scale: None,
            placement: Some(Transform2::identity()),
        },
        BlockInstance {
            block: id("sketch", 9),
            angle: None,
            scale: None,
            placement: Some(
                Transform2::affine([[2.0, 0.5, 4.0], [0.0, -3.0, -5.0]]).expect("finite map"),
            ),
        },
    ]
}

fn entity_forms<S: Fixture>() -> Vec<EntityForm<S>> {
    let mut forms = interpolated_splines::<S>()
        .into_iter()
        .map(EntityForm::Interpolated)
        .collect::<Vec<_>>();
    forms.push(EntityForm::Conic {
        rho: lit(real(0.5)),
    });
    forms.extend(
        derivations()
            .into_iter()
            .map(|derivation| EntityForm::Derived(Box::new(derivation))),
    );
    forms.extend(
        sketch_texts::<S>()
            .into_iter()
            .map(|text| EntityForm::Text(Box::new(text))),
    );
    forms.extend(block_instances().into_iter().map(EntityForm::BlockInstance));
    forms.push(EntityForm::Instanced {
        instance: S::entity(5),
        of: id("sketch-entity", 1),
    });
    forms.push(EntityForm::Frame);
    forms.push(EntityForm::Native(text("creo:section_entity")));
    forms
}

fn entity_definitions<S: Fixture>() -> Vec<EntityDefinition<S>> {
    let mut definitions = S::curves()
        .into_iter()
        .map(EntityDefinition::Free)
        .collect::<Vec<_>>();
    let solved = S::curves().into_iter().map(Some).chain([None]).cycle();
    definitions.extend(
        entity_forms::<S>()
            .into_iter()
            .zip(solved)
            .map(|(form, solved)| EntityDefinition::Defined {
                form: Box::new(form),
                solved,
            }),
    );
    definitions
}

fn sketch_entities<S: Fixture>() -> Vec<SketchEntity<S>> {
    let mut definitions = entity_definitions::<S>();
    let free = definitions.remove(0);
    let defined = definitions.pop().unwrap();
    vec![
        SketchEntity {
            id: S::entity(1),
            sketch: S::sketch(1),
            definition: free,
            roles: entity_roles(),
            construction: Some(true),
            centerline: Some(false),
            native: Some(native_name()),
            native_options: native_options(),
            source_settings: NativeOptions::new(),
            native_ref: Some(crate::ids::Identity::new("sldprt:sketch:segment#12").unwrap()),
        },
        SketchEntity {
            id: S::entity(2),
            sketch: S::sketch(1),
            definition: defined,
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: native_options(),
            native_ref: None,
        },
    ]
}

fn entity<S: Fixture>(key: u32) -> Operand<S> {
    Operand::Entity(S::entity(key))
}

fn sketch_constraints<S: Fixture>() -> Vec<SketchConstraint<S>> {
    vec![
        SketchConstraint {
            id: S::constraint(1),
            sketch: S::sketch(1),
            relation: SketchRelation::Fixed { of: entity(1) },
            name: Some("Fix1".to_owned()),
            active: Some(bound(2)),
            native_options: native_options(),
            source_settings: NativeOptions::new(),
            native_ref: Some(crate::ids::Identity::new("catia:sketch:constraint#4").unwrap()),
        },
        SketchConstraint {
            id: S::constraint(2),
            sketch: S::sketch(1),
            relation: SketchRelation::Equal {
                members: Vec::new(),
            },
            name: None,
            active: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        },
    ]
}

#[test]
fn a_planar_direction_is_a_unit_pair() {
    let line = PlanarCurve::InfiniteLine {
        through: point2(0.0, 1.0),
        direction: unit2(0.6, 0.8),
    };
    let written = to_value(&line);
    assert_eq!(written["value"]["direction"], json!([0.6, 0.8]));
    let mut long = written.clone();
    long["value"]["direction"] = json!([1.0, 1.0]);
    refuses::<PlanarCurve>(&long.to_string());
    long["value"]["direction"] = json!([1.0, 0.0, 0.0]);
    refuses::<PlanarCurve>(&long.to_string());
}

/// §2.5: a map with a non-string key writes sorted `[key, value]` pairs and
/// refuses a repeated key.
#[test]
fn spline_handles_are_sorted_pairs() {
    let spline = interpolated_splines::<Planar>().remove(0);
    let written = to_value(&spline);
    assert_eq!(written["handles"][0][0], json!(0));
    assert_eq!(written["handles"][1][0], json!(4));
    let repeated = json!({
        "handles": [[1, {}], [1, {}]],
    });
    let message = refuses::<InterpolatedSpline<Planar>>(&repeated.to_string());
    assert!(message.contains("stated twice"), "{message}");
}

const SKETCH_ARENAS: [&str; 6] = [
    "sketches",
    "sketch_entities",
    "sketch_constraints",
    "spatial_sketches",
    "spatial_sketch_entities",
    "spatial_sketch_constraints",
];

pub(in crate::design) fn sketch_arenas() -> Design {
    Design {
        sketches: sketches(),
        sketch_entities: sketch_entities::<Planar>(),
        sketch_constraints: sketch_constraints::<Planar>(),
        spatial_sketches: spatial_sketches(),
        spatial_sketch_entities: sketch_entities::<Spatial>(),
        spatial_sketch_constraints: sketch_constraints::<Spatial>(),
        ..Design::default()
    }
}

fn values<T: serde::Serialize>(records: &[T]) -> serde_json::Value {
    json!(records.iter().map(to_value).collect::<Vec<_>>())
}

/// §5: planar and spatial sketches, their entities, and their constraints
/// are arenas of the design root, and a document holding them reads back.
#[test]
fn the_sketch_arenas_are_arenas_of_the_design_root() {
    let design = sketch_arenas();
    let value = to_value(&design);
    assert_eq!(value["sketches"], values(&sketches()));
    assert_eq!(
        value["sketch_entities"],
        values(&sketch_entities::<Planar>())
    );
    assert_eq!(
        value["sketch_constraints"],
        values(&sketch_constraints::<Planar>())
    );
    assert_eq!(value["spatial_sketches"], values(&spatial_sketches()));
    assert_eq!(
        value["spatial_sketch_entities"],
        values(&sketch_entities::<Spatial>())
    );
    assert_eq!(
        value["spatial_sketch_constraints"],
        values(&sketch_constraints::<Spatial>())
    );
    for arena in SKETCH_ARENAS {
        assert!(!value[arena].as_array().unwrap().is_empty(), "{arena}");
    }
    round_trip(&design).unwrap();

    let mut ir = CadIr::empty();
    ir.design = design;
    round_trip(&ir).unwrap();
    for arena in SKETCH_ARENAS {
        assert!(
            ir.census()[format!("design.{arena}").as_str()] > 0,
            "{arena}"
        );
    }
}

/// §2.5: each sketch arena of the design root refuses omission, `null`, and
/// an unknown key in a record.
#[test]
fn each_sketch_arena_reads_strictly() {
    let written = to_value(&sketch_arenas());
    for arena in SKETCH_ARENAS {
        let mut omitted = written.clone();
        omitted.as_object_mut().unwrap().remove(arena);
        refuses::<Design>(&omitted.to_string());
        let mut null = written.clone();
        null[arena] = serde_json::Value::Null;
        refuses::<Design>(&null.to_string());
        let mut unknown = written.clone();
        unknown[arena][0]["colour"] = json!(3);
        refuses::<Design>(&unknown.to_string());
    }
}

fn ellipse_point(axes: crate::design::ops::sketch::EllipseAxes, parameter: f64) -> [f64; 2] {
    let (sin, cos) = axes.angle.sin_cos();
    let along = axes.radii[0] * parameter.cos();
    let across = axes.radii[1] * parameter.sin();
    [along * cos - across * sin, along * sin + across * cos]
}

#[test]
fn an_ellipse_ordered_by_its_radii_keeps_its_points_and_direction() {
    let stored = crate::design::ops::sketch::EllipseAxes {
        angle: 0.3,
        radii: [2.0, 5.0],
        range: Some([0.25, 1.75]),
    };
    let ordered = stored.major_first();
    assert_eq!(ordered.radii, [5.0, 2.0]);
    let ([from, to], [start, end]) = (stored.range.unwrap(), ordered.range.unwrap());
    for step in [0.0, 0.25, 0.5, 1.0] {
        let expected = ellipse_point(stored, from + step * (to - from));
        let actual = ellipse_point(ordered, start + step * (end - start));
        for (expected, actual) in expected.into_iter().zip(actual) {
            assert!((expected - actual).abs() < 1e-14);
        }
    }
    assert_eq!(ordered.major_first(), ordered);

    let direction = |angle: f64| UnitVector2::new([angle.cos(), angle.sin()]).unwrap();
    let major = stored.major_direction(direction(stored.angle)).get();
    for (expected, actual) in direction(ordered.angle).get().into_iter().zip(major) {
        assert!((expected - actual).abs() < 1e-15);
    }
    assert_eq!(
        ordered.major_direction(direction(ordered.angle)),
        direction(ordered.angle)
    );
}

#[test]
fn block_instance_placement_distinguishes_identity_from_unresolved_and_reads_strictly() {
    use crate::one_zero::OneZero;

    let unresolved = BlockInstance {
        block: id("sketch", 9),
        angle: None,
        scale: None,
        placement: None,
    };
    let unresolved_json = to_value(&unresolved);
    assert_eq!(unresolved_json, json!({"block": "test:design:sketch#9"}));

    let identity = BlockInstance {
        block: id("sketch", 9),
        angle: None,
        scale: None,
        placement: Some(Transform2::identity()),
    };
    let identity_json = to_value(&identity);
    assert_eq!(
        identity_json,
        json!({
            "block": "test:design:sketch#9",
            "placement": [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        })
    );
    assert_ne!(unresolved_json, identity_json);

    let legacy_read: BlockInstance =
        serde_json::from_str(r#"{"block":"test:design:sketch#9"}"#).expect("legacy reads");
    assert_eq!(legacy_read, unresolved);
    let identity_read: BlockInstance =
        cadmpeg_core::serde_erase::json::from_value(identity_json.clone()).expect("identity reads");
    assert_eq!(identity_read, identity);
    assert_ne!(legacy_read, identity_read);

    let mut nulled = identity_json.clone();
    nulled["placement"] = serde_json::Value::Null;
    let message = refuses::<BlockInstance>(&nulled.to_string());
    assert!(message.contains("placement"), "{message}");

    refuses::<BlockInstance>(
        r#"{"block":"test:design:sketch#9","placement":[[1.0,0.0,0.0],[0.0,1.0,0.0],[0.0,0.0,1.0]]}"#,
    );
    refuses::<BlockInstance>(
        r#"{"block":"test:design:sketch#9","placement":[[1.0,0.0,0.0],[0.0,null,0.0]]}"#,
    );

    let mut neg_zero = BlockInstance {
        block: id("sketch", 9),
        angle: None,
        scale: None,
        placement: Some(
            Transform2::affine([[1.0, -0.0, -0.0], [-0.0, 1.0, -0.0]]).expect("finite map"),
        ),
    };
    neg_zero.one_zero();
    let rows = neg_zero.placement.expect("placement").affine_rows();
    for value in rows.into_iter().flatten() {
        if value == 0.0 {
            assert_eq!(value.to_bits(), 0);
        }
    }
}
