// SPDX-License-Identifier: Apache-2.0
//! The axis or sketch line that a pattern direction names.

use super::*;
use crate::design_v11::body::tests::circular_spacing::{sketch_in, work_axis};
use crate::design_v11::body::tests::mirror_plane_placement::{
    owner, placed_at, whole, with_part, PART_UUID, ROOT_UUID,
};
use crate::design_v11::body::tests::split_compact_selection::sketch_line;
use crate::design_v11::body::tests::{circular_with, datum, picks, Stated};
use crate::test_support::origin_types::{component_row, origin_design_types};
use cadmpeg_f3d_native::records::feature::patterns::{
    DesignCircularPatternAxis, DesignPatternAxisEntity,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::selection::PickContext;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3};

const DISAGREES: F3dLossCode = F3dLossCode::FeatureRectangularPatternDirectionRecordDisagrees;

fn names_entity(identity: u64, curve: Option<u64>) -> DesignPatternAxisEntity {
    let located = |value| Located { value, offset: 0 };
    DesignPatternAxisEntity {
        identity: located(identity),
        curve: curve.map(located),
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

/// A pattern along `displacement` beside work axis 459, whose axis entity is
/// 458, and sketch line 120 of sketch 494 from the sketch origin to `end`.
fn stated_beside_axes(
    kind: u32,
    displacement: [f64; 3],
    entity: DesignPatternAxisEntity,
    end: [f64; 2],
) -> Stated {
    let mut scopes = document(pattern(kind, displacement, entity));
    scopes
        .records
        .design_parameter_scopes
        .push(work_axis(1.0, 1.0));
    scopes.records.design_types = origin_design_types("f3d:Design/MetaStream.dat", 40);
    scopes
        .records
        .design_types
        .push(component_row("f3d:Design/MetaStream.dat", [1]));
    let (native, mut line) = sketch_line(494, 120, "line");
    line.definition = EntityDefinition::Free(PlanarCurve::Line {
        start: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
        end: FinitePoint2::new(Point2::new(end[0], end[1])).unwrap(),
    });
    let frame = FrameValue {
        origin: FinitePoint3::ZERO,
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    scopes.records.sketch_curve_identities.push(native);
    scopes
        .sketches
        .records
        .push(sketch_in(line.sketch.clone(), frame));
    scopes.sketches.entities.push(line);
    scopes.stated()
}

fn first_pick(stated: &Stated) -> Picked {
    let (first, _) = linear(&stated.operation);
    picks(reference(&first.direction.inputs[0]))[0].clone()
}

#[test]
fn a_direction_picks_the_work_axis_or_the_sketch_line_that_its_selection_names() {
    let line = || {
        PickTarget::SketchEntity(SketchEntityId::mint("synthetic:test:sketch-entity#line").unwrap())
    };
    let work = || datum(&scope_at(DesignFeatureKind::WorkAxis, 459));
    let native = || PickTarget::Native { within: None };
    let (x, z) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    let (sketched, datum_axis) = (names_entity(494, Some(120)), names_entity(458, None));
    for kind in [8, 16] {
        for (displacement, entity, end, target, disagrees) in [
            (x, sketched, [5.0, 0.0], line(), false),
            (x, sketched, [-5.0, 0.0], line(), false),
            (x, sketched, [5.0, 1.0], native(), true),
            (z, datum_axis, [5.0, 0.0], work(), false),
            (x, datum_axis, [5.0, 0.0], native(), true),
            (x, names_entity(494, Some(121)), [5.0, 0.0], native(), false),
            (x, names_entity(700, None), [5.0, 0.0], native(), false),
        ] {
            let stated = stated_beside_axes(kind, displacement, entity, end);
            let pick = first_pick(&stated);
            if target == native() {
                assert!(matches!(pick.target, PickTarget::Native { .. }));
            } else {
                assert_eq!(pick.target, target);
            }
            assert_eq!(stated.noted(DISAGREES), disagrees, "{entity:?} {end:?}");
            let (first, _) = linear(&stated.operation);
            assert_eq!(
                Vector3::from(first.direction.resolved.unwrap()),
                Vector3::new(displacement[0], displacement[1], displacement[2])
            );
        }
    }
}

/// cadir-v11.md §5.8: a pick resolves in the component of its feature unless its
/// context names another one.
#[test]
fn the_pick_of_an_origin_axis_states_the_component_that_holds_it() {
    let from_part = || PickContext::InContext {
        assembly: whole(crate::tree::file_root_id()),
        own: Some(placed_at("part")),
        target: None,
    };
    let in_part = || PickContext::Occurrence(placed_at("part"));
    for (inside, identity, context) in [
        (true, 12, Some(from_part())),
        (true, 62, None),
        (false, 12, None),
        (false, 62, Some(in_part())),
    ] {
        let home = Some(owner(if inside { PART_UUID } else { ROOT_UUID }));
        let axis = PickTarget::Principal {
            entity: PrincipalEntity::ZAxis,
            container: None,
        };

        let mut scope = pattern(16, [0.0, 0.0, 1.0], names_entity(identity, None));
        scope.product_owner.clone_from(&home);
        let stated = with_part(document(scope), inside, &["part"]).stated();
        let pick = first_pick(&stated);
        assert_eq!((&pick.target, &pick.context), (&axis, &context));
        assert!(!stated.noted(DISAGREES));

        let mut scope = circular_with(3, 1.5, Some((false, Vec::new())), false);
        scope.product_owner = home;
        let construction = scope.circular_pattern_construction_mut().unwrap();
        construction.axis_entity = Some(names_entity(identity, None));
        construction.axis = DesignCircularPatternAxis::inline(
            crate::test_support::reals([0.0; 3]),
            0,
            [0.0, 0.0, 1.0],
            0,
            Some(7),
            Some(221),
        )
        .unwrap();
        let stated = with_part(document(scope), inside, &["part"]).stated();
        let FeatureOperation::Pattern(circular) = &stated.operation else {
            panic!("typed pattern");
        };
        let PatternLayout::Circular(layout) = &circular.layout else {
            panic!("circular layout");
        };
        let input = &layout.axis.inputs[0];
        let pick = &picks(reference(input))[0];
        assert_eq!((&pick.target, &pick.context), (&axis, &context));
        if context.is_some() {
            assert_eq!(input.reversed, None);
        }
    }

    let other = pattern(16, [1.0, 0.0, 0.0], names_entity(62, None));
    for (component, context, disagrees) in
        [(PART_UUID, None, true), (ROOT_UUID, Some(in_part()), false)]
    {
        let mut scope = other.clone();
        scope.product_owner = Some(owner(component));
        let stated = with_part(document(scope), component == PART_UUID, &["part"]).stated();
        let pick = first_pick(&stated);
        assert_eq!(pick.context, context);
        assert_eq!(
            pick.target == PickTarget::Native { within: None },
            disagrees
        );
        assert_eq!(stated.noted(DISAGREES), disagrees);
    }
}
