//! Sketch dimensions of a compound-file lane whose relation class comes only
//! from their relation-class token (open item EV-05).

use super::{
    class, linear, refused_dimension_lane_of, relation_instances, sketch_history,
    token_form_lane_opening, FeatureInputLane,
};
use crate::resolved_features::relation_records::NO_DIMENSION;
use std::collections::BTreeSet;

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
            point.coordinates_m = cadmpeg_ir::scalar::FiniteVector::new(coordinates);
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
fn a_refused_dimension_of_a_compound_lane_is_measured_within_the_linear_tolerance() {
    const TOLERANCE_MM: f64 = 1.0e-3;
    const TOLERANCE_M: f64 = TOLERANCE_MM / 1000.0;
    let tolerance = cadmpeg_ir::scalar::PositiveLength::new(TOLERANCE_MM).unwrap();
    let (lane, _) =
        compound_refused_dimension_lane(DISPLAY_METRES, DRIVING_METRES + 0.5 * TOLERANCE_M);
    let relations = relation_instances(&sketch_history(), &lane, tolerance, NO_DIMENSION).unwrap();
    assert!(holds(&relations.instances, &lane.scalars[3].id));
    assert!(relations.notes.is_empty());
    let relations = relation_instances(&sketch_history(), &lane, linear(), NO_DIMENSION).unwrap();
    assert!(!holds(&relations.instances, &lane.scalars[3].id));

    let (lane, _) =
        compound_refused_dimension_lane(DISPLAY_METRES, DRIVING_METRES + 2.0 * TOLERANCE_M);
    let relations = relation_instances(&sketch_history(), &lane, tolerance, NO_DIMENSION).unwrap();
    assert!(!holds(&relations.instances, &lane.scalars[3].id));
    assert_eq!(
        named_notes(&relations.notes),
        vec![unknown_class(&[&lane.scalars[3].id, &lane.scalars[4].id])]
    );
}

#[test]
fn a_following_driving_value_that_repeats_a_measured_refused_dimension_forms_no_second_relation() {
    let (mut lane, _) = compound_refused_dimension_lane(DISPLAY_METRES, DRIVING_METRES);
    let mut following = lane.scalars[4].clone();
    following.id = format!("{}-following", following.id);
    following.offset += 1;
    lane.scalars.push(following);
    let relations = relation_instances(&sketch_history(), &lane, linear(), NO_DIMENSION).unwrap();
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
    let relations = relation_instances(&sketch_history(), &lane, linear(), NO_DIMENSION).unwrap();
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
fn a_detached_driving_value_of_a_refused_dimension_is_held_or_named_in_the_loss_note() {
    for (reach, forms) in [(DRIVING_METRES, true), (0.03, false)] {
        let (mut lane, _) = compound_refused_dimension_lane(DISPLAY_METRES, reach);
        lane.scalars[4].operands.clear();
        let driver = lane.scalars[4].id.clone();
        let relations =
            relation_instances(&sketch_history(), &lane, linear(), NO_DIMENSION).unwrap();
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
fn a_refused_dimension_that_the_walk_read_has_no_note() {
    let (lane, _) = compound_refused_dimension_lane(DISPLAY_METRES, DRIVING_METRES + 1.0e-3);
    let notes = |walked| {
        let relations = relation_instances(&sketch_history(), &lane, linear(), walked).unwrap();
        relations.notes.len()
    };
    assert_eq!(notes(NO_DIMENSION), 1);
    let read = |id: &str, _: u64| id == lane.id;
    assert_eq!(notes(&read), 0);
}
