// SPDX-License-Identifier: Apache-2.0
//! The operands of composite curves.

use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::surface::CurveDefinition;

use super::*;
use crate::carchive::reader::WalkedEntity;
use crate::carchive::references::ReferenceList;
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;

/// The operation of a composite curve whose object names `entities`, after the
/// helix 5 and the sheet 7.
fn composite(entities: Vec<Option<WalkedEntity>>) -> Operation {
    composite_with(entities, Vec::new())
}

/// [`composite`] with a list of references for each member of `lists`, of which the walk did not
/// read one that is `None`.
fn composite_with(
    entities: Vec<Option<WalkedEntity>>,
    lists: Vec<Option<Vec<Option<WalkedEntity>>>>,
) -> Operation {
    read(entities, lists).0
}

/// [`composite_with`], and whether the members come from the first of two different lists.
fn read(
    entities: Vec<Option<WalkedEntity>>,
    lists: Vec<Option<Vec<Option<WalkedEntity>>>>,
) -> (Operation, bool) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Helix1" id="5"/><Feature Name="Sheet1" id="7"/><Feature Name="Curve1" id="9"/></Keywords>"#,
        &[
            ("moHelix_c", "Helix1", 5),
            ("moExtruRefSurface_c", "Sheet1", 7),
            ("moCompositeCurve_c", "Curve1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Curve1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let mut exact = ExactProfiles::default();
    let entities = entities.into_iter().enumerate();
    let entities = entities.map(|(index, entity)| (at + 1 + index, entity));
    walk_of(&mut exact, &lane.id).entities = entities.collect();
    let lists = lists
        .into_iter()
        .map(|items| ReferenceList { at: at + 1, items });
    walk_of(&mut exact, &lane.id).reference_lists = lists.collect();
    let mut objects = super::super::objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Curve1");
    let assumed = SldprtLossCode::DesignCompositeCurveListAssumed.kind();
    let assumed = typed.operations.iter().any(|note| note.code == assumed);
    (feature.definition.operation.clone(), assumed)
}

#[test]
fn a_composite_curve_joins_the_curves_and_edges_that_its_object_names() {
    let side = |local| vec![74, 7, 1, 0, local];
    let edge = Some(WalkedEntity::Edge(vec![side(1), side(2)]));
    let helix = Some(WalkedEntity::Curve(5));
    let both = vec![helix.clone(), edge.clone()];
    let turned = vec![edge, helix.clone()];
    for operation in [
        composite(both.clone()),
        composite_with(Vec::new(), vec![Some(both.clone())]),
        composite_with(Vec::new(), vec![Some(turned), Some(both.clone())]),
    ] {
        let Operation::Knit(knit) = operation else {
            panic!("a join of curves")
        };
        let Picks::Named(picks) = &knit.elements.picks else {
            panic!("named elements")
        };
        assert!(matches!(
            picks.as_slice(),
            [first, second]
                if first != second && matches!(first.target, PickTarget::Entity(_))
                    && matches!(second.target, PickTarget::Entity(_))
        ));
    }
    // An element that the walk does not read, one of a feature that the part does not hold,
    // and no element.
    for entities in [
        vec![helix.clone(), None],
        vec![helix, Some(WalkedEntity::Curve(99))],
        Vec::new(),
    ] {
        let Operation::Curve(curve) = composite(entities) else {
            panic!("a curve without its operands")
        };
        assert!(matches!(curve.definition, CurveDefinition::Native(_)));
    }
}

/// The object of a composite curve holds the components of its lists too. They are no operands of
/// their own where a list is not read or where the lists do not agree.
#[test]
fn a_composite_curve_whose_lists_do_not_state_two_elements_keeps_its_kind() {
    let side = |local| vec![74, 7, 1, 0, local];
    let edge = |local| Some(WalkedEntity::Edge(vec![side(1), side(local)]));
    let helix = || Some(WalkedEntity::Curve(5));
    let components = vec![helix(), edge(2), edge(3)];
    for lists in [
        vec![Some(vec![helix()])],
        vec![Some(vec![helix(), helix()])],
        vec![Some(Vec::new())],
        vec![None],
        vec![Some(vec![helix(), edge(2)]), None],
        vec![Some(vec![helix(), edge(2)]), Some(vec![edge(3), edge(2)])],
        vec![
            Some(vec![helix(), helix(), edge(2)]),
            Some(vec![helix(), edge(2), edge(3)]),
        ],
        vec![Some(vec![helix(), helix()]), Some(vec![helix(), edge(2)])],
        vec![Some(vec![helix(), edge(2)]); 3],
    ] {
        let Operation::Curve(curve) = composite_with(components.clone(), lists.clone()) else {
            panic!("a curve without its operands: {lists:?}")
        };
        assert!(matches!(curve.definition, CurveDefinition::Native(_)));
    }
    for entities in [vec![helix()], vec![helix(), helix()]] {
        assert!(matches!(composite(entities), Operation::Curve(_)));
    }
}

#[test]
fn a_longer_second_list_leaves_the_members_to_the_first() {
    let side = |local| vec![74, 7, 1, 0, local];
    let edge = |local| Some(WalkedEntity::Edge(vec![side(1), side(local)]));
    let helix = || Some(WalkedEntity::Curve(5));
    let members = vec![helix(), edge(2)];
    let longer = vec![edge(3), edge(4), helix()];
    let (operation, assumed) = read(Vec::new(), vec![Some(members.clone()), Some(longer)]);
    let (alone, _) = read(Vec::new(), vec![Some(members)]);
    assert!(matches!(operation, Operation::Knit(_)));
    assert_eq!(operation, alone);
    assert!(assumed);
}

#[test]
fn a_composite_curve_that_stays_untyped_assumes_no_list() {
    let helix = || Some(WalkedEntity::Curve(5));
    let unknown = || Some(WalkedEntity::Curve(999));
    // The first list has a member that names no feature, or one member only.
    for members in [vec![helix(), unknown()], vec![helix()]] {
        let mut longer = members.clone();
        longer.push(Some(WalkedEntity::Curve(6)));
        let (operation, assumed) = read(Vec::new(), vec![Some(members), Some(longer)]);
        assert!(matches!(operation, Operation::Curve(_)));
        assert!(!assumed);
    }
}
