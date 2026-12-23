// SPDX-License-Identifier: Apache-2.0

use super::*;

/// A variable fillet with a station at each of `stations` millimetres along z,
/// on a joined edge from 0 to 20 when `joined`.
fn variable_fillet(stations: &[f64], joined: bool) -> operation::Operation {
    use crate::feature::edge_selection::geometry::EdgeGeometry;
    let edge_read = if joined {
        operands::EdgeRead::Historical {
            edges: vec![operands::InputEdge {
                id: cadmpeg_ir::ids::HistoricalEdgeId::mint("inventor:input-edge#synthetic-9")
                    .expect("edge id"),
                selector: 9,
                sample: EdgeGeometry {
                    start: point(0.0, 0.0, 0.0),
                    end: point(0.0, 0.0, 20.0),
                    interior: point(0.0, 0.0, 10.0),
                    tangent: unit(0.0, 0.0, 1.0),
                },
            }],
            native: SELECTION.to_owned(),
        }
    } else {
        edges(SELECTION)
    };
    operation::Operation::Fillet {
        sets: vec![operands::FilletSet {
            edges: edge_read,
            radius: positive(2.0),
            stations: stations
                .iter()
                .map(|z| {
                    (
                        point(0.0, 0.0, *z),
                        cadmpeg_ir::scalar::NonNegativeLength::new(2.0).expect("radius"),
                        "synthetic-parameter".to_owned(),
                    )
                })
                .collect(),
        }],
    }
}

#[test]
fn a_variable_fillet_keeps_its_stations_and_names_an_uncompared_station() {
    use crate::loss::InventorLossCode;
    for (stations, joined, assumed) in [
        (&[0.0, 20.0][..], true, false),
        (&[0.0, 8.0, 20.0][..], true, true),
        (&[0.0, 20.0][..], false, true),
    ] {
        let (ir, losses) = projected(&variable_fillet(stations, joined));
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id.as_str() == "inventor:design:feature#synthetic")
            .expect("fillet feature");
        let FeatureOperation::Fillet(value) = &feature.definition.operation else {
            panic!("fillet");
        };
        let dressup_ops::FilletSet::Edges { section, .. } = &value.sets[0] else {
            panic!("edge set");
        };
        let Some(dressup_ops::FilletSize::Variable(typed)) = &section.size else {
            panic!("variable size");
        };
        assert_eq!(typed.points.len(), stations.len());
        let count = |code: InventorLossCode| {
            losses
                .iter()
                .filter(|loss| loss.code.local_code() == code.code())
                .count()
        };
        assert_eq!(
            count(InventorLossCode::FeatureVariableFilletControlsAssumed),
            1
        );
        assert_eq!(
            count(InventorLossCode::FeatureVariableFilletStationAssumed),
            usize::from(assumed)
        );
    }
}
