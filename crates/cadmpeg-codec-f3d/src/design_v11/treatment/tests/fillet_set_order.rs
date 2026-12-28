// SPDX-License-Identifier: Apache-2.0

use super::*;

fn short_set(record: u32, group: u32, owner: u32) -> Value {
    cadmpeg_core::json!({
        "record_index": record, "byte_offset": 0,
        "frame_length": crate::layout::fillet_set_short_constant::LEN,
        "group_record_index": group,
        "law": {"kind": "constant", "radius_owner_record_index": owner}
    })
}

fn short_sets(weights: &[f64]) -> Stated {
    let document = Document::new([fillet_scope(cadmpeg_core::json!({
        "form": "compact", "rolling_ball_corner": true,
        "sets": [short_set(200, 100, 20), short_set(201, 110, 24)]
    }))])
    .groups([group(0, 100, &[101], EDGES), group(1, 110, &[111], EDGES)])
    .owners([(20, 0.2), (24, 0.3)]);
    weights
        .iter()
        .fold(document, |document, weight| {
            document.parameter(
                "TangencyWeight",
                ValueKind::Quantity(Quantity::REAL),
                ParameterValue::Number(FiniteReal::new(*weight).unwrap()),
            )
        })
        .stated()
}

#[test]
fn weights_that_no_short_set_names_follow_the_order_of_the_sets_with_a_loss() {
    let code = F3dLossCode::FeatureFilletSetInputUnresolved;
    let stated = short_sets(&[0.9, 1.1]);
    assert!(stated.noted(code));
    assert!(stated.complete(), "{:?}", stated.losses);
    let held = fillet(&stated);
    let sections = held.sets.iter().map(section).collect::<Vec<_>>();
    assert_eq!(names(sections[0].0), [101]);
    assert_eq!(names(sections[1].0), [111]);
    assert_eq!(sections[0].1.size, Some(radius(2.0)));
    assert_eq!(sections[1].1.size, Some(radius(3.0)));
    let weight = |section: &FilletSection| match &section.weight {
        Some(Dimension::Parameter(id)) => id.as_str().to_owned(),
        other => panic!("expected a parameter, not {other:?}"),
    };
    assert_eq!(weight(sections[0].1), "f3d:model:parameter#0");
    assert_eq!(weight(sections[1].1), "f3d:model:parameter#1");

    let unmatched = short_sets(&[0.9]);
    assert!(!unmatched.noted(code), "one weight belongs to no known set");
    assert!(unmatched.lost("a tangency weight"));
    assert!(fillet(&unmatched)
        .sets
        .iter()
        .all(|set| section(set).1.weight.is_none()));
}

#[test]
fn a_sole_set_without_a_radius_group_takes_the_sole_weight() {
    let mut set = short_set(200, 100, 20);
    set["tangent_chain"] = true.into();
    let stated = Document::new([fillet_scope(cadmpeg_core::json!({
        "form": "compact", "rolling_ball_corner": true, "sets": [set]
    }))])
    .groups([group(0, 100, &[101], EDGES)])
    .owners([(20, 0.2)])
    .parameter(
        "TangencyWeight",
        ValueKind::Quantity(Quantity::REAL),
        ParameterValue::Number(FiniteReal::new(0.9).unwrap()),
    )
    .stated();
    let held = fillet(&stated);
    let [set] = held.sets.as_slice() else {
        panic!("one set: {:?}", held.sets)
    };
    assert!(section(set).1.weight.is_some());
}

fn variable_set(positions: [f64; 2]) -> Stated {
    Document::new([fillet_scope(cadmpeg_core::json!({
        "form": "current", "rolling_ball_corner": true,
        "sets": [{
            "record_index": 200, "byte_offset": 0, "frame_length": 153,
            "group_record_index": 100,
            "law": {
                "kind": "variable",
                "start_radius_owner_record_index": 20, "end_radius_owner_record_index": 24,
                "middle": [
                    {"radius_owner_record_index": 28, "position_owner_record_index": 32},
                    {"radius_owner_record_index": 36, "position_owner_record_index": 40}
                ]
            },
            "tangency_weight_owner_record_index": 44,
            "tangent_chain": false, "curvature_continuity": false
        }]
    }))])
    .groups([group(0, 100, &[101], EDGES)])
    .owners([
        (20, 0.1),
        (24, 0.4),
        (28, 0.2),
        (32, positions[0]),
        (36, 0.3),
        (40, positions[1]),
        (44, 1.0),
    ])
    .stated()
}

#[test]
fn middle_radii_out_of_position_order_are_stated_in_order_with_a_loss() {
    for (positions, radii, assumed) in [
        ([0.25, 0.75], [1.0, 2.0, 3.0, 4.0], false),
        ([0.75, 0.25], [1.0, 3.0, 2.0, 4.0], true),
    ] {
        let stated = variable_set(positions);
        assert_eq!(
            stated.noted(F3dLossCode::FeatureFilletMidpointOrderAssumed),
            assumed,
            "{positions:?}"
        );
        assert!(stated.complete(), "{:?}", stated.losses);
        let Some(FilletSize::Variable(stations)) = &section(&fillet(&stated).sets[0]).1.size else {
            panic!("expected a variable radius")
        };
        let expected = [0.0, 0.25, 0.75, 1.0]
            .into_iter()
            .zip(radii)
            .map(|(position, radius)| ValueStation {
                value: Some(Dimension::Literal(NonNegativeLength::new(radius).unwrap())),
                ..ValueStation::new(StationAt::Parameter {
                    along: Along::Chain {},
                    fraction: Some(Dimension::Literal(Fraction::new(position).unwrap())),
                })
            })
            .collect::<Vec<_>>();
        for (point, expected) in stations.points.iter().zip(&expected) {
            assert_eq!(point.at, expected.at);
            let (Some(Dimension::Literal(value)), Some(Dimension::Literal(wanted))) =
                (&point.value, &expected.value)
            else {
                panic!("expected two radii")
            };
            assert!((value.get() - wanted.get()).abs() < 1e-9);
        }
        assert_eq!(stations.points.len(), expected.len());
    }
}
