// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn an_eight_item_timeline_walks_past_geometric_relationship_features() {
    let mut design = design(
        &["f1", "f2", "f3", "f4", "gr", "f6", "f7", "f8"],
        "f8",
        vec![body("b", None)],
    );
    design.ir.design.features[4].definition.operation = operation("joint");
    let entries_kinds = vec![
        bound(0, 1, None),
        bound(0, 2, Some(1)),
        bound(0, 3, Some(2)),
        bound(0, 4, Some(3)),
        Kind::NoState,
        bound(0, 5, Some(4)),
        bound(0, 6, Some(5)),
        bound(0, 7, Some(6)),
    ];
    let stored = [Stored {
        name: "BREP.x",
        states: &[1, 2, 3, 4, 5, 6, 7],
    }];
    let outcome = run(
        &design,
        entries_kinds,
        &stored,
        &[Ok(read(
            7,
            points(vec![point("p7", 7.0)]),
            vec![
                (want(6, &[]), Ok(records(points(vec![point("p6", 6.0)])))),
                (want(5, &[]), Ok(records(points(vec![point("p5", 5.0)])))),
                (want(4, &[]), Ok(records(points(vec![point("p4", 4.0)])))),
                (want(3, &[]), Ok(records(points(vec![point("p3", 3.0)])))),
                (want(2, &[]), Ok(records(points(vec![point("p2", 2.0)])))),
                (want(1, &[]), Ok(records(points(vec![point("p1", 1.0)])))),
            ],
        ))],
        &[Consumed::default()],
        &no_fidelity(),
    );
    assert_eq!(outcome.evaluations.len(), 7, "{:#?}", outcome.losses);
    let native_gr = FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), "GeometricRelationship")
            .expect("codec name"),
        marker: None,
        geometry: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    assert_eq!(role(&native_gr), Role::Assembly);
}
