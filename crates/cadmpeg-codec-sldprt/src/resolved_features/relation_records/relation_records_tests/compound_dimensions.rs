//! Sketch dimensions of a compound-file lane whose relation class comes only
//! from their relation-class token (open item EV-05).

use super::{
    class, linear, refused_dimension_lane_of, relation_instances, sketch_history,
    token_form_lane_opening, FeatureInputLane, FeatureInputScalarRole,
};
use crate::records::FeatureInputRelationInstance;
use std::collections::BTreeSet;

fn operand_refs(relation: &FeatureInputRelationInstance) -> Vec<Option<String>> {
    relation
        .operands
        .iter()
        .map(|operand| operand.entity_ref.clone())
        .collect()
}

/// The lane of [`refused_dimension_lane`] in a compound-file stream, which
/// opens with a u16 and a class declaration and does not state where the
/// lane's own class tokens begin (open item EV-05). A length relation
/// declared in place beside the first display scalar's parameter-class
/// token states that token's class. The refused dimension's display scalar
/// stores `display` metres, and its sketch holds four points, the fourth at
/// `reach` metres along the x axis from the second, which its operands name.
fn compound_refused_dimension_lane(display: f64, reach: f64) -> (FeatureInputLane, String) {
    let (mut lane, angle) =
        refused_dimension_lane_of(token_form_lane_opening(&[0x02, 0x00], 0x30, 0x32), 2);
    assert!(crate::archive::compound_opening(&lane.native_payload));
    let name = lane
        .names
        .iter()
        .find(|name| name.id == lane.scalars[1].name)
        .unwrap()
        .offset;
    let prefix = crate::layout::feature_input_scalar_class_prefix::LEN
        - crate::layout::feature_input_scalar_class_prefix::ZERO;
    let end = name - u64::try_from(prefix).unwrap();
    let in_place = "sgLLDist";
    lane.classes.push(class(
        end - u64::try_from(6 + in_place.len()).unwrap(),
        in_place,
    ));
    lane.scalars[3].value = Some(cadmpeg_ir::scalar::FiniteReal::new(display).unwrap());
    lane.sketch_entities = [[1.0, 1.0], [0.0, 0.0], [5.0, 5.0], [reach, 0.0]]
        .into_iter()
        .zip(0u32..)
        .map(|(coordinates, ordinal)| {
            let mut point = crate::records::SketchInputEntity::new(
                format!("point-{ordinal}"),
                "lane",
                ordinal,
                10 * u64::from(ordinal + 1),
                crate::records::SketchInputKind::Point,
            );
            point.feature_ref = Some("sketch".into());
            point.coordinates_m = cadmpeg_ir::units::FiniteVector::new(coordinates);
            point
        })
        .collect();
    (lane, angle.id)
}

const DISPLAY_METRES: f64 = 0.0176;

const DRIVING_METRES: f64 = 0.025;

fn holds(instances: &[crate::records::FeatureInputRelationInstance], scalar: &str) -> bool {
    instances
        .iter()
        .any(|relation| relation.scalar_refs().iter().any(|id| id == scalar))
}

fn named_notes(
    notes: &[cadmpeg_ir::report::loss::LossNote],
) -> Vec<(cadmpeg_ir::report::loss::LossKind, BTreeSet<&str>)> {
    notes
        .iter()
        .map(|note| {
            (
                note.code.clone(),
                note.message.split('`').skip(1).step_by(2).collect(),
            )
        })
        .collect()
}

fn unknown_class<'a>(ids: &[&'a str]) -> (cadmpeg_ir::report::loss::LossKind, BTreeSet<&'a str>) {
    (
        crate::loss::SldprtLossCode::SketchDimensionClassUnknown.kind(),
        ids.iter().copied().collect(),
    )
}

fn repeated<'a>(
    ids: &[&'a str],
    relation: &'a str,
) -> (cadmpeg_ir::report::loss::LossKind, BTreeSet<&'a str>) {
    (
        crate::loss::SldprtLossCode::SketchDimensionRepeated.kind(),
        ids.iter().copied().chain([relation]).collect(),
    )
}

#[test]
fn a_refused_dimension_of_a_compound_lane_forms_where_its_sketch_points_measure_it() {
    let (lane, angle) = compound_refused_dimension_lane(DISPLAY_METRES, DRIVING_METRES);
    let distance = lane
        .classes
        .iter()
        .find(|class| class.name == "sgPntPntDist")
        .unwrap()
        .id
        .clone();
    let relations = relation_instances(&sketch_history(), &lane, linear()).unwrap();
    let instances = relations.instances;
    assert!(instances.iter().all(|relation| relation.class_ref != angle));
    let dimension = instances
        .iter()
        .find(|relation| relation.scalar_refs().contains(&lane.scalars[3].id))
        .expect("the refused dimension's relation");
    assert_eq!(
        (
            dimension.class_ref.clone(),
            dimension.scalar_refs().to_vec(),
            operand_refs(dimension),
        ),
        (
            distance,
            vec![lane.scalars[3].id.clone(), lane.scalars[4].id.clone()],
            vec![Some("point-1".to_owned()), Some("point-3".to_owned())],
        )
    );
    assert!(relations.notes.is_empty());
}

#[test]
fn a_refused_dimension_of_a_compound_lane_is_measured_by_its_driving_value() {
    for (reach, forms) in [(DRIVING_METRES, true), (DISPLAY_METRES, false)] {
        let (lane, _) = compound_refused_dimension_lane(DISPLAY_METRES, reach);
        let instances = relation_instances(&sketch_history(), &lane, linear())
            .unwrap()
            .instances;
        assert_eq!(holds(&instances, &lane.scalars[3].id), forms, "{reach}");
        assert!(instances
            .iter()
            .enumerate()
            .all(|(ordinal, relation)| relation.ordinal == u32::try_from(ordinal).unwrap()));
    }
}

#[test]
fn a_refused_dimension_of_a_compound_lane_is_measured_within_the_linear_tolerance() {
    const TOLERANCE_MM: f64 = 1.0e-3;
    const TOLERANCE_M: f64 = TOLERANCE_MM / 1000.0;
    let tolerance = cadmpeg_ir::scalar::PositiveLength::new(TOLERANCE_MM).unwrap();
    let (lane, _) =
        compound_refused_dimension_lane(DISPLAY_METRES, DRIVING_METRES + 0.5 * TOLERANCE_M);
    let relations = relation_instances(&sketch_history(), &lane, tolerance).unwrap();
    assert!(holds(&relations.instances, &lane.scalars[3].id));
    assert!(relations.notes.is_empty());
    let relations = relation_instances(&sketch_history(), &lane, linear()).unwrap();
    assert!(!holds(&relations.instances, &lane.scalars[3].id));

    let (lane, _) =
        compound_refused_dimension_lane(DISPLAY_METRES, DRIVING_METRES + 2.0 * TOLERANCE_M);
    let relations = relation_instances(&sketch_history(), &lane, tolerance).unwrap();
    assert!(!holds(&relations.instances, &lane.scalars[3].id));
    assert_eq!(
        named_notes(&relations.notes),
        vec![unknown_class(&[&lane.scalars[3].id, &lane.scalars[4].id])]
    );
}

#[test]
fn a_measured_refused_dimension_forms_beside_a_following_driving_value_that_does_not() {
    let (mut lane, _) = compound_refused_dimension_lane(DISPLAY_METRES, DRIVING_METRES);
    let mut following = lane.scalars[4].clone();
    following.id = format!("{}-following", following.id);
    following.offset += 1;
    following.value = Some(cadmpeg_ir::scalar::FiniteReal::new(0.04).unwrap());
    lane.scalars.push(following);
    let relations = relation_instances(&sketch_history(), &lane, linear()).unwrap();
    assert!(holds(&relations.instances, &lane.scalars[3].id));
    assert!(holds(&relations.instances, &lane.scalars[4].id));
    assert!(!holds(&relations.instances, &lane.scalars[5].id));
    assert_eq!(
        named_notes(&relations.notes),
        vec![unknown_class(&[&lane.scalars[5].id])]
    );
}

#[test]
fn a_following_driving_value_that_repeats_a_measured_refused_dimension_forms_no_second_relation() {
    let (mut lane, _) = compound_refused_dimension_lane(DISPLAY_METRES, DRIVING_METRES);
    let mut following = lane.scalars[4].clone();
    following.id = format!("{}-following", following.id);
    following.offset += 1;
    lane.scalars.push(following);
    let relations = relation_instances(&sketch_history(), &lane, linear()).unwrap();
    let on_points = relations
        .instances
        .iter()
        .filter(|relation| {
            let mut points = relation
                .operands
                .iter()
                .map(|operand| operand.entity_ref.as_deref())
                .collect::<Vec<_>>();
            points.sort_unstable();
            points == [Some("point-1"), Some("point-3")]
        })
        .collect::<Vec<_>>();
    let [kept] = on_points.as_slice() else {
        panic!("one relation on the two points: {on_points:#?}");
    };
    assert_eq!(
        kept.scalar_refs(),
        [lane.scalars[3].id.clone(), lane.scalars[4].id.clone()]
    );
    assert!(!holds(&relations.instances, &lane.scalars[5].id));
    assert_eq!(
        named_notes(&relations.notes),
        vec![repeated(&[&lane.scalars[5].id], &kept.id)]
    );
}

#[test]
fn a_refused_dimension_on_the_points_of_a_declared_relation_forms_no_second_relation() {
    for indices in [[1, 3], [3, 1]] {
        let (mut lane, _) = compound_refused_dimension_lane(DISPLAY_METRES, DRIVING_METRES);
        let declared = &mut lane.scalars[0];
        declared.role = FeatureInputScalarRole::Display;
        declared.value = Some(cadmpeg_ir::scalar::FiniteReal::new(DRIVING_METRES).unwrap());
        for (operand, index) in declared.operands.iter_mut().zip(indices) {
            operand.entity_index = index;
        }
        let relations = relation_instances(&sketch_history(), &lane, linear()).unwrap();
        let declared = relations
            .instances
            .iter()
            .find(|relation| relation.scalar_refs().contains(&lane.scalars[0].id))
            .expect("the declared relation");
        let mut points = operand_refs(declared);
        points.sort();
        assert_eq!(
            points,
            vec![Some("point-1".to_owned()), Some("point-3".to_owned())],
            "{indices:?}"
        );
        assert!(
            !holds(&relations.instances, &lane.scalars[3].id)
                && !holds(&relations.instances, &lane.scalars[4].id),
            "{indices:?}"
        );
        assert_eq!(
            named_notes(&relations.notes),
            vec![repeated(
                &[&lane.scalars[3].id, &lane.scalars[4].id],
                &declared.id
            )],
            "{indices:?}"
        );
    }
}

#[test]
fn a_refused_dimension_of_a_compound_lane_whose_token_names_another_family_stays_native() {
    let (mut lane, _) = compound_refused_dimension_lane(DISPLAY_METRES, DRIVING_METRES);
    for class in &mut lane.classes {
        let name = match class.name.as_str() {
            "sgPntPntDist" => "sgLLDist",
            "sgLLDist" => "sgPntPntDist",
            _ => continue,
        };
        let end = class.offset + u64::try_from(class.name.len()).unwrap();
        class.offset = end - u64::try_from(name.len()).unwrap();
        class.name = name.to_owned();
    }
    let tokens = crate::resolved_features::parameter_classes::token_relation_classes(
        &lane,
        &std::collections::HashSet::from(["sketch"]),
    );
    assert_eq!(
        tokens
            .get(lane.scalars[3].id.as_str())
            .map(|class| class.name.as_str()),
        Some("sgLLDist")
    );
    let relations = relation_instances(&sketch_history(), &lane, linear()).unwrap();
    assert!(
        !holds(&relations.instances, &lane.scalars[3].id)
            && !holds(&relations.instances, &lane.scalars[4].id)
    );
    assert_eq!(
        named_notes(&relations.notes),
        vec![unknown_class(&[&lane.scalars[3].id, &lane.scalars[4].id])]
    );
}

#[test]
fn a_display_only_refused_dimension_of_a_compound_lane_forms_where_its_points_measure_it() {
    let (mut lane, _) = compound_refused_dimension_lane(DISPLAY_METRES, DISPLAY_METRES);
    lane.scalars.remove(4);
    let relations = relation_instances(&sketch_history(), &lane, linear()).unwrap();
    let dimension = relations
        .instances
        .iter()
        .find(|relation| relation.scalar_refs().contains(&lane.scalars[3].id))
        .expect("the display-only dimension's relation");
    assert_eq!(
        (
            dimension.scalar_refs().to_vec(),
            dimension.parameter_scalar_ref(),
            operand_refs(dimension),
        ),
        (
            vec![lane.scalars[3].id.clone()],
            None,
            vec![Some("point-1".to_owned()), Some("point-3".to_owned())],
        )
    );
    assert!(relations.notes.is_empty());
}

#[test]
fn a_detached_driving_value_of_a_refused_dimension_is_held_or_named_in_the_loss_note() {
    for (reach, forms) in [(DRIVING_METRES, true), (0.03, false)] {
        let (mut lane, _) = compound_refused_dimension_lane(DISPLAY_METRES, reach);
        lane.scalars[4].operands.clear();
        let driver = lane.scalars[4].id.clone();
        let relations = relation_instances(&sketch_history(), &lane, linear()).unwrap();
        let dimension = relations
            .instances
            .iter()
            .find(|relation| relation.scalar_refs().contains(&lane.scalars[3].id));
        assert_eq!(
            dimension.and_then(|relation| relation.parameter_scalar_ref()),
            forms.then_some(driver.as_str()),
            "{reach}"
        );
        if forms {
            assert!(relations.notes.is_empty());
        } else {
            assert!(!holds(&relations.instances, &driver));
            assert_eq!(
                named_notes(&relations.notes),
                vec![unknown_class(&[&lane.scalars[3].id, &driver])]
            );
        }
    }
}

#[test]
fn a_measured_refused_dimension_of_a_compound_lane_leaves_the_declared_relations_unchanged() {
    let (mut lane, _) = compound_refused_dimension_lane(DISPLAY_METRES, DISPLAY_METRES);
    lane.scalars.remove(4);
    lane.scalars[0].role = FeatureInputScalarRole::Display;
    lane.scalars[2].operands.clear();
    lane.scalars[3].name = lane.scalars[1].name.clone();
    let driver = lane.scalars[2].id.clone();
    let refused = lane.scalars[3].id.clone();
    let mut declared = lane.clone();
    declared.scalars.remove(3);
    let expected = relation_instances(&sketch_history(), &declared, linear())
        .unwrap()
        .instances;
    assert!(expected
        .iter()
        .any(|relation| relation.parameter_scalar_ref() == Some(driver.as_str())));

    let instances = relation_instances(&sketch_history(), &lane, linear())
        .unwrap()
        .instances;
    assert!(holds(&instances, &refused));
    assert_eq!(
        instances
            .into_iter()
            .filter(|relation| !relation.scalar_refs().contains(&refused))
            .collect::<Vec<_>>(),
        expected
    );
}
