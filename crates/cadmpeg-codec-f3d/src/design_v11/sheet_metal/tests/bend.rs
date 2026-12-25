// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::referring;

/// A Bend scope with one bend-line record for each line group, angle owner and
/// line position of `links`. No link leaves the records unread.
fn bend_scope(references: &[u32], links: &[(u32, u32, u32)]) -> DesignParameterScope {
    use crate::records::feature::sheet_metal::fold::{DesignBendLine, DesignBendOperation};
    let mut bend = scope(DesignFeatureKind::Bend);
    if !references.is_empty() {
        bend = referring(bend, references);
    }
    let DesignScopePayloadMut::Bend(slot) = bend.payload_mut() else {
        panic!("a bend scope")
    };
    let at = |value| Located { value, offset: 0 };
    let lines = links
        .iter()
        .map(|(line_group, angle_owner, position)| DesignBendLine {
            record: at(line_group + 8),
            control_bytes: Located {
                value: [1, 0].into(),
                offset: 0,
            },
            line_position: at(*position),
            angle_owner: at(*angle_owner),
            line_group: at(*line_group),
        })
        .collect::<Vec<_>>();
    *slot = (!lines.is_empty()).then_some(DesignBendOperation { lines });
    bend
}

#[test]
fn a_bend_states_its_line_and_one_positive_angle() {
    let angle = ValueKind::Quantity(Quantity::ANGLE);
    let document = |angles: &[f64]| {
        let document = Document::new([bend_scope(&[], &[(100, 105, 1)])])
            .groups([
                group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
                group(1, 110, &[111], DesignOperandRole::ROLE_0X10),
            ])
            .parameter(
                "BendRadius",
                ValueKind::Quantity(Quantity::LENGTH),
                ParameterValue::Number(real(2.0)),
            );
        angles.iter().fold(document, |document, value| {
            document.parameter(
                "BendAngle",
                angle.clone(),
                ParameterValue::Number(real(*value)),
            )
        })
    };
    let bend = |stated: &Stated| {
        let SheetMetalKind::Bend {
            line,
            angle,
            radius,
            radius_side,
            ..
        } = &sheet(stated).kind
        else {
            panic!("expected a bend")
        };
        assert_eq!(names(line), [101]);
        assert!(radius.is_some());
        assert_eq!(*radius_side, Some(RadiusSide::Inside));
        angle.clone()
    };
    let stated = document(&[1.5]).stated();
    assert!(stated.complete());
    assert!(matches!(bend(&stated), Some(Dimension::Parameter(_))));
    let NativeOption::Selection(stationary) =
        &sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:bend_stationary")]
    else {
        panic!("expected a selection")
    };
    assert_eq!(names(stationary), [111]);
    assert!(noted_with(
        &stated,
        F3dLossCode::BendStationaryRoleAssumed,
        "stationary face"
    ));

    for angles in [&[-1.5][..], &[1.5, 0.5]] {
        let stated = document(angles).stated();
        assert!(stated.complete());
        assert_eq!(bend(&stated), None);
        let NativeOption::List(values) =
            &sheet(&stated).native_options[&cadmpeg_ir::codec_name!("f3d:bend_angle")]
        else {
            panic!("expected a list")
        };
        assert_eq!(values.len(), angles.len());
    }
    assert!(document(&[]).stated().lost("the angle"));
}

/// A two-line bend whose first line group picks the record that sorts last. Its
/// angle owners, one parameter each, stand at `owners` of the reference table.
/// Each link names a line group and an angle owner.
fn two_line_bend(
    references: &[u32],
    owners: [(u32, f64); 2],
    links: Option<[(u32, u32); 2]>,
) -> Stated {
    use crate::design_v11::parameters::OwnerPlace;
    let links = links.map(|links| links.map(|(group, owner)| (group, owner, 1)));
    let links = links.as_ref().map_or(&[][..], |links| &links[..]);
    let mut document = Document::new([bend_scope(references, links)]).groups([
        group(0, 110, &[111], DesignOperandRole::ROLE_0X10),
        group(2, 200, &[203], DesignOperandRole::ROLE_0X21),
        group(5, 300, &[103], DesignOperandRole::ROLE_0X21),
    ]);
    for (ordinal, (owner, value)) in (0..).zip(owners) {
        document = document.parameter(
            "BendAngle",
            ValueKind::Quantity(Quantity::ANGLE),
            ParameterValue::Number(real(value)),
        );
        let native = format!("{STREAM}:design-parameter#{owner}");
        document.parameters.last_mut().unwrap().native_ref = native_record_id(native.clone());
        document.places.insert(
            native,
            OwnerPlace {
                list: (STREAM.to_owned(), SCOPE),
                ordinal,
                owner_index: owner,
                evaluated: real(value),
            },
        );
    }
    document
        .parameter(
            "BendRadius",
            ValueKind::Quantity(Quantity::LENGTH),
            ParameterValue::Number(real(2.0)),
        )
        .stated()
}

/// The operand that a bend without one known position of its lines leaves out.
const POSITION: &str = "the position of the lines in the bend";

#[test]
fn a_bend_states_its_zone_where_its_lines_store_one_known_position() {
    let bend = |positions: &[u32]| {
        let groups = [(200, 203), (300, 303)].into_iter().zip(0..);
        let groups = groups
            .take(positions.len().max(1))
            .map(|((record, pick), ordinal)| {
                group(ordinal, record, &[pick], DesignOperandRole::ROLE_0X21)
            })
            .chain([group(5, 110, &[111], DesignOperandRole::ROLE_0X10)]);
        let links = [(200, 205), (300, 305)].into_iter().zip(positions);
        let links = links
            .map(|((group, owner), position)| (group, owner, *position))
            .collect::<Vec<_>>();
        let stated = Document::new([bend_scope(&[], &links)])
            .groups(groups)
            .stated();
        let SheetMetalKind::Bend { zone, .. } = &sheet(&stated).kind else {
            panic!("expected a bend")
        };
        (*zone, stated.lost(POSITION))
    };
    for (position, zone) in [
        (0, BendZone::MovingSide),
        (1, BendZone::Centered),
        (2, BendZone::FixedSide),
    ] {
        assert_eq!(bend(&[position]), (Some(zone), false));
        assert_eq!(bend(&[position; 2]), (Some(zone), false));
    }
    for unstated in [&[][..], &[3], &[0, 2], &[1, 3], &[3, 3]] {
        assert_eq!(bend(unstated), (None, true), "{unstated:?}");
    }
}

/// The parameter ids that `f3d:bend_angle` lists.
fn listed_angles(stated: &Stated) -> Vec<String> {
    let NativeOption::List(values) =
        &sheet(stated).native_options[&cadmpeg_ir::codec_name!("f3d:bend_angle")]
    else {
        panic!("expected a list")
    };
    values
        .iter()
        .map(|value| match value {
            NativeOption::Angle(Dimension::Parameter(id)) => id.to_string(),
            other => panic!("expected an angle parameter, got {other:?}"),
        })
        .collect()
}

#[test]
fn each_angle_of_a_two_line_bend_stands_with_its_line() {
    let lines = cadmpeg_ir::codec_name!("f3d:bend_lines");
    let references = [110, 111, 200, 203, 205, 300, 103, 305];
    let owners = [(305, 1.0), (205, 0.5)];
    let agreeing = Some([(300, 305), (200, 205)]);
    let stated = two_line_bend(&references, owners, agreeing);
    assert!(stated.complete());
    assert!(!stated.noted(F3dLossCode::BendLineOwnerOrderAssumed));
    let SheetMetalKind::Bend { line, angle, .. } = &sheet(&stated).kind else {
        panic!("expected a bend")
    };
    assert_eq!((names(line), angle), (vec![103, 203], &None));
    let NativeOption::OrderedSelection(ordered) = &sheet(&stated).native_options[&lines] else {
        panic!("expected an ordered selection")
    };
    assert_eq!(names(ordered), [203, 103]);
    assert_eq!(
        listed_angles(&stated),
        ["f3d:model:parameter#1", "f3d:model:parameter#0"]
    );

    for links in [
        None,
        Some([(200, 305), (300, 205)]),
        Some([(200, 205), (300, 306)]),
    ] {
        let assumed = two_line_bend(&references, owners, links);
        assert_eq!(assumed.complete(), links.is_some());
        assert_eq!(assumed.lost(POSITION), links.is_none());
        assert!(assumed.noted(F3dLossCode::BendLineOwnerOrderAssumed));
        assert_eq!(listed_angles(&assumed), listed_angles(&stated));
    }

    // The table gives no angle to the first line.
    let references = [110, 111, 200, 203, 300, 103, 205, 305];
    let linked = two_line_bend(&references, owners, agreeing);
    assert!(linked.complete());
    assert!(!linked.noted(F3dLossCode::BendLineOwnerOrderAssumed));
    assert_eq!(listed_angles(&linked), listed_angles(&stated));

    let unpaired = two_line_bend(&references, owners, None);
    assert!(unpaired.lost("the line of each angle"));
    assert!(!sheet(&unpaired).native_options.contains_key(&lines));
    assert_eq!(listed_angles(&unpaired).len(), 2);
}
