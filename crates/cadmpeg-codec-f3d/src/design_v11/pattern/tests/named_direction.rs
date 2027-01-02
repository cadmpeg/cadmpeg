// SPDX-License-Identifier: Apache-2.0
//! The axis or sketch line that a pattern direction names.

use super::*;
use crate::design_v11::body::tests::circular_spacing::{sketch_in, work_axis};
use crate::design_v11::body::tests::datum_contexts::{body_context, with_body_contexts};
use crate::design_v11::body::tests::mirror_plane_placement::{
    owner, placed_at, whole, with_part, PART_UUID, ROOT_UUID,
};
use crate::design_v11::body::tests::split_compact_selection::sketch_line;
use crate::design_v11::body::tests::{circular_with, datum, picks, Stated};
use crate::design_v11::extrude::tests::profile_place::place;
use crate::test_support::origin_types::{axis_row, component_row, origin_design_types};
use cadmpeg_f3d_native::records::feature::extrude::profile_places::{
    DesignInputPlaces, DesignProfilePlaces,
};
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_f3d_native::records::feature::patterns::{
    DesignCircularPatternAxis, DesignPatternAxisEntity,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::container::{Container, OrderedKind};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{
    ContainerId, SketchEntityId, SpatialSketchEntityId, SpatialSketchId,
};
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, EntityDefinition, PlanarCurve, SketchEntity, SketchSolve, SpatialCurve,
    SpatialSketch,
};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::PickContext;
use cadmpeg_ir::geometry::{analytic::LineCurve, InlineCurve};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, NonZeroAngle, PositiveLength};
use cadmpeg_ir::transform::Transform;

const DISAGREES: F3dLossCode = F3dLossCode::FeatureRectangularPatternDirectionRecordDisagrees;
const MOVED: F3dLossCode = F3dLossCode::FeaturePatternAxisComponentAssumed;
const CONTROLS: F3dLossCode = F3dLossCode::FeatureCircularPatternControlsAssumed;
const META: &str = "f3d:Design/MetaStream.dat";
const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];
/// The identity that names work axis 459, which runs along Z.
const WORK_AXIS: DesignPatternAxisEntity = names_entity(458, None);
/// The identities that name the curve 120 of Sketch 494.
const CURVE: DesignPatternAxisEntity = names_entity(494, Some(120));

const fn names_entity(identity: u64, curve: Option<u64>) -> DesignPatternAxisEntity {
    DesignPatternAxisEntity {
        identity: Located {
            value: identity,
            offset: 0,
        },
        curve: match curve {
            Some(value) => Some(Located { value, offset: 0 }),
            None => None,
        },
        curve_secondary: None,
    }
}

fn pattern(
    kind: u32,
    displacement: [f64; 3],
    entity: DesignPatternAxisEntity,
) -> DesignParameterScope {
    scope_with([3, 1], [1.5, 0.0], 7, false, |_, direction| {
        direction.selection_kind = kind;
        direction.displacement = crate::test_support::reals(displacement);
        direction.selection_entity = Some(entity);
    })
}

fn circular(entity: DesignPatternAxisEntity, x: f64) -> DesignParameterScope {
    let mut scope = circular_with(3, 1.5, Some((false, Vec::new())), false);
    let construction = scope.circular_pattern_construction_mut().unwrap();
    construction.axis_entity = Some(entity);
    construction.axis = DesignCircularPatternAxis::inline(
        crate::test_support::reals([x, 0.0, 0.0]),
        0,
        Z,
        0,
        Some(7),
        Some(221),
    )
    .unwrap();
    scope
}

fn planar(point: [f64; 2]) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(point[0], point[1])).unwrap()
}

fn line_to(end: [f64; 2]) -> PlanarCurve {
    PlanarCurve::Line {
        start: planar([0.0; 2]),
        end: planar(end),
    }
}

/// Work axis 459 and the scope 480 of Sketch 494, whose curve 120 is `curve`,
/// beside `pattern`.
fn beside_axes(pattern: DesignParameterScope, curve: PlanarCurve) -> Document {
    let mut document = document(pattern);
    let records = &mut document.records;
    records.design_parameter_scopes.extend([
        work_axis(1.0, 1.0),
        scope_at(DesignFeatureKind::Sketch, 480),
    ]);
    records.design_types = origin_design_types(META, 40);
    records
        .design_types
        .extend([component_row(META, [1]), axis_row(META, 458)]);
    records
        .design_sketch_placements
        .push(DesignSketchPlacement {
            frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
            id: "f3d:Design/BulkStream.dat:placement#494".to_owned(),
            scope_record_index: Some(480),
            entity_id: "Sketch_494".to_owned().try_into().unwrap(),
            visibility: None,
            class_tag: "256".to_owned().try_into().unwrap(),
            record_index: 494,
            paired_class_tag: "257".to_owned().try_into().unwrap(),
            display_name: None,
        });
    let (native, mut entity) = sketch_line(494, 120, "line");
    entity.definition = EntityDefinition::Free(curve);
    records.sketch_curve_identities.push(native);
    let frame = FrameValue {
        origin: FinitePoint3::ZERO,
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    document
        .sketches
        .records
        .push(sketch_in(entity.sketch.clone(), frame));
    document.sketches.entities.push(entity);
    document
}

fn first_pick(stated: &Stated) -> Picked {
    let (first, _) = linear(&stated.operation);
    picks(reference(&first.direction.inputs[0]))[0].clone()
}

fn is_native(pick: &Picked) -> bool {
    matches!(pick.target, PickTarget::Native { .. }) && pick.context.is_none()
}

fn sketch_entity() -> PickTarget {
    PickTarget::SketchEntity(SketchEntityId::mint("synthetic:test:sketch-entity#line").unwrap())
}

fn work_axis_target() -> PickTarget {
    datum(&scope_at(DesignFeatureKind::WorkAxis, 459))
}

fn z_axis() -> PickTarget {
    PickTarget::Principal {
        entity: PrincipalEntity::ZAxis,
        container: None,
    }
}

#[test]
fn a_direction_picks_the_work_axis_or_the_sketch_line_that_its_selection_names() {
    let circle = PlanarCurve::Circle {
        center: planar([0.0; 2]),
        radius: PositiveLength::new(6.0).unwrap(),
    };
    let line = || line_to([5.0, 0.0]);
    for kind in [8, 16] {
        for (displacement, entity, curve, target, disagrees) in [
            (X, CURVE, line(), Some(sketch_entity()), false),
            (X, CURVE, line_to([-5.0, 0.0]), Some(sketch_entity()), false),
            (X, CURVE, line_to([5.0, 1.0]), None, true),
            (Z, CURVE, circle.clone(), None, true),
            (Z, WORK_AXIS, line(), Some(work_axis_target()), false),
            (X, WORK_AXIS, line(), None, true),
            (X, names_entity(494, Some(121)), line(), None, false),
            (X, names_entity(700, None), line(), None, false),
        ] {
            let stated = beside_axes(pattern(kind, displacement, entity), curve).stated();
            let pick = first_pick(&stated);
            match target {
                Some(target) => assert_eq!(pick.target, target),
                None => assert!(is_native(&pick), "{entity:?}"),
            }
            assert_eq!(stated.noted(DISAGREES), disagrees, "{entity:?}");
            let (first, _) = linear(&stated.operation);
            assert_eq!(
                Vector3::from(first.direction.resolved.unwrap()),
                Vector3::new(displacement[0], displacement[1], displacement[2])
            );
        }
    }
}

#[test]
fn a_direction_names_no_work_axis_that_the_type_table_does_not_list() {
    let mut document = beside_axes(pattern(16, Z, WORK_AXIS), line_to([5.0, 0.0]));
    document.records.design_types.pop();
    let stated = document.stated();
    assert!(is_native(&first_pick(&stated)));
    assert!(!stated.noted(DISAGREES));
}

fn spatial_sketch() -> SpatialSketchId {
    SpatialSketchId::mint("synthetic:test:spatial-sketch#one").unwrap()
}

/// Curve 120 becomes the curve `curve` of a spatial sketch.
fn make_spatial(document: &mut Document, curve: SpatialCurve) -> SpatialSketchEntityId {
    let entity = document.sketches.entities.remove(0);
    let id = SpatialSketchEntityId::mint("synthetic:test:spatial-entity#line").unwrap();
    document.sketches.spatial_entities.push(SketchEntity {
        native_ref: entity.native_ref,
        ..SketchEntity::new(id.clone(), spatial_sketch(), EntityDefinition::Free(curve))
    });
    id
}

/// Curve 120 becomes a line along X of the spatial sketch of `owner`.
fn make_spatial_line(document: &mut Document, owner: FeatureId) -> SpatialSketchEntityId {
    let along = LineCurve::new(FinitePoint3::ZERO, UnitVector3::X_AXIS);
    let line = BoundedCurve::new(InlineCurve::Line(along));
    document.sketches.spatial = vec![SpatialSketch::new(
        spatial_sketch(),
        owner,
        SketchSolve::new(EvaluationStatus::Current),
    )];
    make_spatial(document, SpatialCurve::Bounded(line))
}

#[test]
fn a_direction_picks_a_spatial_sketch_line_that_runs_along_it() {
    let point = FinitePoint3::ZERO;
    let line = |direction| {
        SpatialCurve::Bounded(BoundedCurve::new(InlineCurve::Line(LineCurve::new(
            point, direction,
        ))))
    };
    for (curve, picked) in [
        (line(UnitVector3::X_AXIS), true),
        (line(UnitVector3::Y_AXIS), false),
        (SpatialCurve::Point(point), false),
    ] {
        let mut document = beside_axes(pattern(16, X, CURVE), line_to([5.0, 0.0]));
        let id = make_spatial(&mut document, curve);
        let stated = document.stated();
        let pick = first_pick(&stated);
        assert_eq!(pick.target == PickTarget::SpatialSketchEntity(id), picked);
        assert_eq!(is_native(&pick), !picked);
        assert_eq!(stated.noted(DISAGREES), !picked);
    }
}

#[test]
fn a_direction_names_no_entity_of_a_later_feature() {
    for (displacement, entity, record, sketch) in [
        (X, CURVE, 480, None),
        (Z, WORK_AXIS, 459, None),
        (X, CURVE, 480, Some(false)),
        (X, CURVE, 480, Some(true)),
    ] {
        for precedes in [true, false] {
            let mut document = beside_axes(pattern(16, displacement, entity), line_to([5.0, 0.0]));
            let scopes = &document.records.design_parameter_scopes;
            let named = scopes
                .iter()
                .find(|scope| scope.record_index == record)
                .unwrap();
            let mut members = [&scopes[1], named, &scopes[0]]
                .map(|scope| Member::Feature(crate::record_ids::neutral_feature_id(scope)));
            if !precedes {
                members.swap(1, 2);
            }
            // Only the sketch itself names the feature that makes it.
            if let Some(spatial) = sketch {
                document.records.design_sketch_placements[0].scope_record_index = None;
                let owner = crate::record_ids::neutral_feature_id(&scope_at(
                    DesignFeatureKind::Sketch,
                    record,
                ));
                if spatial {
                    make_spatial_line(&mut document, owner);
                } else {
                    document.sketches.records[0].owner = owner;
                }
            }
            document.ir.design.containers = vec![Container::Ordered {
                id: ContainerId::mint("synthetic:test:container#1").unwrap(),
                name: None,
                kind: OrderedKind::Timeline,
                members: members.into(),
                folders: Vec::new(),
                rollback: None,
                placement: None,
            }];
            let stated = document.stated();
            assert_eq!(is_native(&first_pick(&stated)), !precedes, "{record}");
            assert!(!stated.noted(DISAGREES));
        }
    }
}

/// The part stands turned in the root, so that its Z axis runs along the X axis
/// of the root.
fn turned() -> Option<Transform> {
    Transform::affine([
        [0.0, 0.0, 1.0, 20.0],
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
    ])
}

/// `scope` in the root component or in the part, beside the axes of the other
/// component.
fn across_document(
    mut scope: DesignParameterScope,
    inside: bool,
    place: Option<Transform>,
    places: &[&str],
) -> Document {
    let home = |inside| Some(owner(if inside { PART_UUID } else { ROOT_UUID }));
    scope.product_owner = home(inside);
    let mut document = beside_axes(scope, line_to([5.0, 0.0]));
    for held in &mut document.records.design_parameter_scopes {
        if matches!(held.record_index, 459 | 480) {
            held.product_owner = home(!inside);
        }
    }
    let mut document = with_part(document, inside, places);
    document.records.design_types.push(axis_row(META, 458));
    for occurrence in &mut document.occurrences {
        occurrence.transform = place;
    }
    document
}

fn across(
    scope: DesignParameterScope,
    inside: bool,
    place: Option<Transform>,
    places: &[&str],
) -> Stated {
    across_document(scope, inside, place, places).stated()
}

/// cadir-v11.md §5.8: a pick resolves in the component of its feature unless its
/// context names another one.
#[test]
fn a_direction_states_the_component_that_holds_its_entity() {
    let in_part = PickContext::Occurrence(placed_at("part"));
    let from_part = PickContext::InContext {
        assembly: whole(crate::tree::file_root_id()),
        own: Some(placed_at("part")),
        target: None,
    };
    for (inside, entity, target, now) in [
        (false, names_entity(62, None), z_axis(), X),
        (true, names_entity(12, None), z_axis(), X),
        (false, WORK_AXIS, work_axis_target(), X),
        (true, WORK_AXIS, work_axis_target(), X),
        (false, CURVE, sketch_entity(), Z),
        (true, CURVE, sketch_entity(), Z),
    ] {
        let context = if inside { &from_part } else { &in_part };
        // The entity runs along `now` where the part now stands. The part can
        // have stood in any other way when the pattern was made.
        for along in [X, Y, Z] {
            let stated = across(pattern(16, along, entity), inside, turned(), &["part"]);
            let pick = first_pick(&stated);
            assert_eq!(pick.target, target, "{inside}");
            assert_eq!(pick.context.as_ref(), Some(context), "{inside}");
            assert_eq!(stated.noted(MOVED), along != now, "{inside} {target:?}");
            assert!(!stated.noted(DISAGREES), "{inside} {target:?}");
        }
    }

    let twice = across(
        pattern(16, Z, WORK_AXIS),
        false,
        turned(),
        &["part", "second"],
    );
    let pick = first_pick(&twice);
    assert_eq!(pick.target, work_axis_target());
    assert!(matches!(pick.context, Some(PickContext::Definition(_))));
    assert!(!twice.noted(DISAGREES));
    assert!(twice.noted(MOVED));
}

/// f3d/08-sweep-surface-and-recipes.md, "Occurrences of a suppressed item".
#[test]
fn a_suppressed_occurrence_is_no_second_place_of_a_component() {
    let to_the_axis = Transform::affine([
        [1.0, 0.0, 0.0, -10.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    for (scope, stands) in [
        (pattern(16, X, WORK_AXIS), turned()),
        (circular(WORK_AXIS, 0.0), to_the_axis),
    ] {
        let both = &["part", "second"][..];
        for (places, suppressed, assumed) in [
            (both, [None, Some(true)], false),
            (both, [None, None], true),
            (&both[..1], [Some(true), None], false),
        ] {
            let mut document = across_document(scope.clone(), false, None, places);
            document.occurrences[0].transform = stands;
            for (occurrence, state) in document.occurrences.iter_mut().zip(suppressed) {
                occurrence.suppressed = state;
            }
            let stated = document.stated();
            assert_eq!(stated.noted(MOVED) || stated.noted(CONTROLS), assumed);
        }
    }
}

#[test]
fn a_direction_names_no_curve_that_is_no_line_in_another_component() {
    let mut document = across_document(pattern(16, Z, CURVE), false, None, &["part"]);
    document.sketches.entities[0].definition = EntityDefinition::Free(PlanarCurve::Circle {
        center: planar([0.0; 2]),
        radius: PositiveLength::new(6.0).unwrap(),
    });
    let stated = document.stated();
    assert!(is_native(&first_pick(&stated)));
    assert!(stated.noted(DISAGREES));
}

#[test]
fn a_curve_whose_sketch_placement_names_no_scope_belongs_to_the_only_component() {
    let stated = |scope| {
        let mut document = beside_axes(scope, line_to([5.0, 0.0]));
        document.records.design_sketch_placements[0].scope_record_index = None;
        document.stated()
    };
    let direction = stated(pattern(16, X, CURVE));
    let axis = stated(circular(CURVE, 0.0));
    for (pick, stated) in [
        (first_pick(&direction), &direction),
        (axis_pick(&axis).0, &axis),
    ] {
        assert_eq!((pick.target, pick.context), (sketch_entity(), None));
        assert!(!stated.noted(MOVED));
    }
}

#[test]
fn an_entity_whose_component_does_not_read_is_no_direction_and_an_assumed_axis() {
    let part = PickContext::Occurrence(placed_at("part"));
    for known in [true, false] {
        let stated = |scope| {
            let mut document = across_document(scope, false, None, &["part"]);
            document.records.design_sketch_placements[0].scope_record_index = None;
            if known {
                let sketch = document.sketches.records[0].id.clone();
                let part = document.occurrences[0].prototype.clone();
                document.sketch_components.insert(sketch, part);
            }
            document.stated()
        };
        let direction = stated(pattern(16, X, CURVE));
        let pick = first_pick(&direction);
        assert_eq!(is_native(&pick), !known);
        assert_eq!(pick.context, known.then(|| part.clone()));
        assert!(!direction.noted(MOVED) && !direction.noted(DISAGREES));

        let axis = stated(circular(CURVE, 0.0));
        let (pick, _) = axis_pick(&axis);
        assert_eq!(pick.target, sketch_entity());
        assert_eq!(pick.context, known.then(|| part.clone()));
        assert_eq!(axis.noted(MOVED), !known);
    }
}

#[test]
fn a_spatial_sketch_line_belongs_to_the_component_of_its_sketch() {
    let mut document = across_document(pattern(16, X, CURVE), false, None, &["part"]);
    document.records.design_sketch_placements[0].scope_record_index = None;
    let owner = crate::record_ids::neutral_feature_id(&scope_at(DesignFeatureKind::Sketch, 480));
    let line = make_spatial_line(&mut document, owner);
    document.spatial_sketch_component = Some(document.occurrences[0].prototype.clone());
    let pick = first_pick(&document.stated());
    assert_eq!(pick.target, PickTarget::SpatialSketchEntity(line));
    assert_eq!(
        pick.context,
        Some(PickContext::Occurrence(placed_at("part")))
    );
}

/// A part can have a second definition that holds its stored frame.
#[test]
fn an_entity_belongs_to_the_definition_that_its_owner_names() {
    let mut document = across_document(pattern(16, Z, WORK_AXIS), false, None, &["part"]);
    let part = &document.occurrences[0].prototype;
    let frame = ProductDefinitionId::mint(format!("{}/stored-frame", part.as_str())).unwrap();
    document
        .definitions
        .push(ProductDefinition::new(frame, Storage::Embedded));
    let stated = document.stated();
    let pick = first_pick(&stated);
    assert_eq!(pick.target, work_axis_target());
    assert_eq!(
        pick.context,
        Some(PickContext::Occurrence(placed_at("part")))
    );
    assert!(!stated.noted(MOVED));
}

/// The part stands with its origin on work axis 459.
fn beside_the_axis() -> Option<Transform> {
    Transform::affine([
        [1.0, 0.0, 0.0, 10.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
}

/// A feature of an archive member states no component, so its pick resolves in
/// the definition of the member.
#[test]
fn an_axis_of_the_root_of_an_archive_member_needs_no_context() {
    let mut document =
        across_document(circular(WORK_AXIS, 0.0), true, beside_the_axis(), &["part"]);
    for held in &mut document.records.design_parameter_scopes {
        if held.record_index == 459 {
            held.product_owner = Some(DesignScopeOwner::Document);
        }
    }
    let stated = document.in_archive().stated();
    let (pick, sense) = axis_pick(&stated);
    assert!(matches!(pick.target, PickTarget::Datum { .. }));
    assert_eq!(pick.context, None);
    assert_eq!(sense, Some(false));
    assert!(!stated.noted(MOVED));
}

#[test]
fn a_pattern_without_a_component_names_the_origin_axis_of_the_root() {
    let stated = |scope| {
        let mut document = across_document(scope, false, None, &["part"]);
        document.records.design_parameter_scopes[0].product_owner = None;
        document.stated()
    };
    let z = names_entity(12, None);
    let direction = stated(pattern(16, Z, z));
    let axis = stated(circular(z, 1.0));
    for (pick, stated) in [
        (first_pick(&direction), &direction),
        (axis_pick(&axis).0, &axis),
    ] {
        assert_eq!((pick.target, pick.context), (z_axis(), None));
        assert!(!stated.noted(MOVED));
    }
    assert!(axis.noted(F3dLossCode::FeatureCircularPatternControlsAssumed));
}

#[test]
fn an_origin_plane_of_another_component_is_no_direction_and_no_axis() {
    let identity = names_entity(63, None);
    let stated = across(pattern(16, Z, identity), false, None, &["part"]);
    assert!(is_native(&first_pick(&stated)));
    let stated = across(circular(identity, 0.0), false, None, &["part"]);
    assert!(is_native(&axis_pick(&stated).0));
}

fn axis_pick(stated: &Stated) -> (Picked, Option<bool>) {
    let FeatureOperation::Pattern(circular) = &stated.operation else {
        panic!("typed pattern");
    };
    let PatternLayout::Circular(layout) = &circular.layout else {
        panic!("circular layout");
    };
    let input = &layout.axis.inputs[0];
    (picks(reference(input))[0].clone(), input.reversed)
}

#[test]
fn a_circular_axis_states_the_component_that_holds_it() {
    const ASSUMED: F3dLossCode = F3dLossCode::FeatureCircularPatternControlsAssumed;
    let upside_down = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
    ]);
    let at_the_axis = Transform::affine([
        [1.0, 0.0, 0.0, -10.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    for (entity, x, target, place, reversed, moved) in [
        (
            names_entity(62, None),
            0.0,
            z_axis(),
            None,
            Some(false),
            false,
        ),
        (
            names_entity(62, None),
            0.0,
            z_axis(),
            upside_down,
            Some(true),
            false,
        ),
        (
            names_entity(62, None),
            0.0,
            z_axis(),
            turned(),
            Some(false),
            true,
        ),
        (
            WORK_AXIS,
            0.0,
            work_axis_target(),
            at_the_axis,
            Some(false),
            false,
        ),
        (
            WORK_AXIS,
            1.0,
            work_axis_target(),
            upside_down,
            Some(true),
            false,
        ),
        (
            WORK_AXIS,
            1.0,
            work_axis_target(),
            at_the_axis,
            Some(false),
            true,
        ),
        (WORK_AXIS, 0.0, work_axis_target(), None, None, false),
    ] {
        let stated = across(circular(entity, x), false, place, &["part"]);
        let (pick, sense) = axis_pick(&stated);
        assert_eq!(pick.target, target);
        assert_eq!(
            pick.context,
            Some(PickContext::Occurrence(placed_at("part")))
        );
        assert_eq!(sense, reversed, "{target:?}");
        assert_eq!(stated.noted(ASSUMED), reversed.is_none(), "{target:?}");
        assert_eq!(stated.noted(MOVED), moved, "{target:?}");
    }
    let scope = circular(WORK_AXIS, 1.0);
    let stated = across(scope, false, None, &["part", "second"]);
    let (pick, sense) = axis_pick(&stated);
    assert_eq!(pick.target, work_axis_target());
    assert_eq!(sense, Some(false));
    assert!(stated.noted(MOVED));

    // Over a full turn the sense decides no placement, but another line does.
    let mut scope = circular(WORK_AXIS, 0.0);
    scope.circular_pattern_construction_mut().unwrap().angle =
        NonZeroAngle::new(std::f64::consts::TAU).unwrap();
    let stated = across(scope, false, None, &["part", "second"]);
    assert_eq!(axis_pick(&stated).0.target, work_axis_target());
    assert!(stated.noted(ASSUMED) && !stated.noted(MOVED));
}

/// cadir-v11.md §5.8: a pick resolves in the component of its feature unless its
/// context names another one.
#[test]
fn a_direction_along_an_edge_states_the_component_that_its_locators_name() {
    for (own, placed, charged) in [
        (Some("2"), Some("2"), false),
        (Some("9"), None, true),
        (None, None, false),
    ] {
        let mut pattern = scope([3, 1], [1.5, 0.0], 8, false);
        pattern.product_owner = Some(owner(PART_UUID));
        pattern.input_places = Vec::from_iter(own.map(|own| DesignInputPlaces {
            input: 23,
            context_id: body_context(ROOT_UUID).try_into().unwrap(),
            selects_elsewhere: false,
            places: DesignProfilePlaces {
                group_record_index: 20,
                own: place(&[own], 0.0),
                source: place(&[], 0.0),
            },
        }));
        let document = with_part(document(pattern), true, &["1", "2"]);
        let stated = with_body_contexts(document).stated();
        let pick = first_pick(&stated);
        assert_eq!(pick.target, PickTarget::Native { within: None }, "{own:?}");
        let context = placed.map(|own| PickContext::InContext {
            assembly: whole(crate::tree::file_root_id()),
            own: Some(placed_at(own)),
            target: None,
        });
        assert_eq!(pick.context, context, "{own:?}");
        let unplaced = F3dLossCode::FeatureOccurrencePathUnresolved;
        assert_eq!(stated.noted(unplaced), charged, "{own:?}");
    }
}

/// `f3d.md` §3.1 "Direction of a pattern along an edge of another component": the
/// two places take the direction into the component of the pattern.
#[test]
fn a_direction_along_an_edge_of_a_turned_component_is_taken_into_the_frame_of_the_pattern() {
    let directions = |turn: bool, generated: bool| {
        let counts = [3, if generated { 1 } else { 2 }];
        let mut pattern = scope(counts, [1.5, 2.5], 7, false);
        if generated {
            let frames = component_instances([0.0, 0.5, 1.0])
                .frames()
                .copied()
                .collect();
            stored(&mut pattern)
                .try_set_instances(Some(DesignRectangularPatternInstances::Bodies(frames)))
                .unwrap();
        }
        let mut source = place(&[], 0.0);
        if turn {
            let quarter_about_y = [
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ];
            source.placement = quarter_about_y.try_into().unwrap();
        }
        pattern.product_owner = Some(owner(PART_UUID));
        pattern.input_places = vec![DesignInputPlaces {
            input: 23,
            context_id: body_context(ROOT_UUID).try_into().unwrap(),
            selects_elsewhere: false,
            places: DesignProfilePlaces {
                group_record_index: 20,
                own: place(&["2"], 0.0),
                source,
            },
        }];
        let document = with_part(document(pattern), true, &["1", "2"]);
        let stated = with_body_contexts(document).stated();
        let FeatureOperation::Pattern(pattern) = &stated.operation else {
            panic!("typed pattern");
        };
        let PatternLayout::Linear(LinearLayout { first, .. }) = &pattern.layout else {
            panic!("linear layout");
        };
        let direction = Vector3::from(first.direction.resolved.unwrap());
        let assumed = stated.noted(F3dLossCode::FeatureDirectionFrameAssumed);
        ([direction.x, direction.y, direction.z], assumed)
    };
    assert_eq!(directions(false, false), (X, false));
    assert_eq!(directions(true, false), ([0.0, 0.0, -1.0], true));
    assert_eq!(directions(true, true), (X, false));
}
