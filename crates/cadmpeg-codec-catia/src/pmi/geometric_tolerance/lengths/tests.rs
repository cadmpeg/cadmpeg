// SPDX-License-Identifier: Apache-2.0
//! The projection of synthetic extended cylinders (`catia.md` §7.3.1).

use cadmpeg_core::decode::View;

use super::*;
use crate::native::CatiaNative;
use crate::test_support::test_feature_tree::{named_stream, NamedEntity, Stored};

/// The projection that `cylinders` state, each by its class, its length, and
/// its offset.
fn projected(cylinders: &[(&'static str, f64, f64)]) -> Option<f64> {
    let mut records = Vec::new();
    let mut references = Vec::new();
    for (at, (class, length, offset)) in (40_u8..).step_by(3).zip(cylinders) {
        let stated =
            |entity_id, value| NamedEntity::new(entity_id, "LENGTH").stores(Stored::Real(value));
        records.extend([
            NamedEntity::new(at, class)
                .one("Length", at + 1)
                .one("Offset", at + 2),
            stated(at + 1, *length),
            stated(at + 2, *offset),
        ]);
        references.push(at + 0x81);
    }
    if records.is_empty() {
        records.push(NamedEntity::new(40, EXTENDED_CYLINDER));
    }
    let source = named_stream(&records);
    let native = CatiaNative::decode(&source);
    let named = NamedRecords::new(&source, &native);
    let graph = named.graphs().first().expect("a graph");
    let graph = &named.records(graph)[0].entity.object_graph;
    let group = Group {
        view: View::over_retained(&references),
        count: cylinders.len(),
    };
    projection(&named, graph, group).map(PositiveLength::get)
}

#[test]
fn the_cylinders_of_a_tolerance_state_one_projection_from_the_reference_plane() {
    const CYLINDER: &str = EXTENDED_CYLINDER;
    assert_eq!(projected(&[(CYLINDER, 6.604, 0.0)]), Some(6.604));
    assert_eq!(
        projected(&[(CYLINDER, 6.604, 0.0), (CYLINDER, 6.604, 0.0)]),
        Some(6.604)
    );
    for other in [
        &[][..],
        &[(CYLINDER, 6.604, 0.0), (CYLINDER, 6.605, 0.0)],
        &[(CYLINDER, 6.604, 0.0), ("TPSCGCylinder", 6.604, 0.0)],
        &[(CYLINDER, 6.604, 1.0)],
        &[(CYLINDER, 0.0, 0.0)],
    ] {
        assert_eq!(projected(other), None, "{other:?}");
    }
}

#[test]
fn a_lower_segment_shares_the_projection_alone() {
    let size = PmiValue::new(6.35, PmiQuantity::Length).expect("a size");
    let lengths = Lengths {
        unit: Some(UnitBasis {
            size,
            area: None,
            second: None,
        }),
        displacement: Length::new(0.254),
        projection: PositiveLength::new(6.604),
    };
    let lower = lengths.lower();
    assert_eq!(lower.projection, lengths.projection);
    assert!(lower.unit.is_none() && lower.displacement.is_none());
}
