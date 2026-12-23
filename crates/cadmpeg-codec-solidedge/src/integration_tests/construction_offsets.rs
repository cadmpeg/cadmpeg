// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn construction_offset_decodes_and_checks() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use test_support::{cluster_and_map, document, navigator_body, part_body, type_table, Object};
    let mut offset = part_body("JMOffsetSurfaceAssocFunc");
    let end = offset.len();
    offset.resize(end + 128, 0);
    for (slot, id) in [(40, 11_u32), (68, 12), (124, 13)] {
        offset[end + slot..end + slot + 4].copy_from_slice(&id.to_le_bytes());
    }
    let mut dimension = vec![0; 182];
    for (at, value) in [(116, 1_u32), (120, 11), (170, 11)] {
        dimension[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    dimension[174..182].copy_from_slice(&0.025_f64.to_le_bytes());
    let mut objects = Vec::new();
    for id in 1..=3 {
        objects.push(Object {
            id,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        });
    }
    for (id, form, body) in [
        (10, 1, offset),
        (11, 2, part_body("JMProtrusionFunction")),
        (12, 3, vec![]),
        (13, 4, dimension),
        (5000, 5, navigator_body([1, 2, 3], &[11, 10])),
    ] {
        objects.push(Object {
            id,
            form,
            flags: 0,
            body,
        });
    }
    let (cluster, map) = cluster_and_map(&objects);
    let bytes = document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        (
            "PSMtypetable",
            type_table(
                &[
                    "ReferencePlaneObject",
                    "CLSID_JMConstruction",
                    "CLSID_JMPart",
                    "CLSID_JMTopologyProxy",
                    "CLSID_JDim",
                    "FeatureNavigatorObject",
                ],
                &[],
            ),
        ),
    ]);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id == crate::features::feature_id(10))
        .unwrap();
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert!(matches!(
        feature.definition.operation,
        FeatureOperation::Offset(_)
    ));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|l| l.code.local_code() == "feature.construction-offset-assumed"));
    let mut ir = result.ir().clone();
    ir.source = None;
    let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|f| f.severity >= cadmpeg_ir::report::Severity::Error),
        "{:?}",
        report.findings
    );
}

#[test]
fn construction_offset_truncated_distance_retains_unstated_feature() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use test_support::{cluster_and_map, document, navigator_body, part_body, type_table, Object};
    let mut offset = part_body("JMOffsetSurfaceAssocFunc");
    let end = offset.len();
    offset.resize(end + 128, 0);
    for (slot, id) in [(40, 11_u32), (68, 12), (124, 13)] {
        offset[end + slot..end + slot + 4].copy_from_slice(&id.to_le_bytes());
    }
    offset.truncate(end + 127);
    let mut dimension = vec![0; 182];
    for (at, value) in [(116, 1_u32), (120, 11), (170, 11)] {
        dimension[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    dimension[174..182].copy_from_slice(&0.025_f64.to_le_bytes());
    let mut objects = Vec::new();
    for id in 1..=3 {
        objects.push(Object {
            id,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        });
    }
    for (id, form, body) in [
        (10, 1, offset),
        (11, 2, part_body("JMProtrusionFunction")),
        (12, 3, vec![]),
        (13, 4, dimension),
        (5000, 5, navigator_body([1, 2, 3], &[11, 10])),
    ] {
        objects.push(Object {
            id,
            form,
            flags: 0,
            body,
        });
    }
    let (cluster, map) = cluster_and_map(&objects);
    let bytes = document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        (
            "PSMtypetable",
            type_table(
                &[
                    "ReferencePlaneObject",
                    "CLSID_JMConstruction",
                    "CLSID_JMPart",
                    "CLSID_JMTopologyProxy",
                    "CLSID_JDim",
                    "FeatureNavigatorObject",
                ],
                &[],
            ),
        ),
    ]);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id == crate::features::feature_id(10))
        .unwrap();
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert!(matches!(
        feature.definition.operation,
        FeatureOperation::Native { .. }
    ));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|l| l.code.local_code() == "feature.construction-offset-unread"));
    let mut ir = result.ir().clone();
    ir.source = None;
    let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|f| f.severity >= cadmpeg_ir::report::Severity::Error),
        "{:?}",
        report.findings
    );
}

/// A document whose offset surface takes the faces of `proxy`.
fn offset_of_faces(proxy: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    use test_support::{cluster_and_map, document, navigator_body, part_body, type_table, Object};
    let mut offset = part_body("JMOffsetSurfaceAssocFunc");
    let end = offset.len();
    offset.resize(end + 128, 0);
    for (slot, id) in [(40, 11_u32), (68, 12), (124, 13)] {
        offset[end + slot..end + slot + 4].copy_from_slice(&id.to_le_bytes());
    }
    let mut dimension = vec![0; 182];
    for (at, value) in [(116, 1_u32), (120, 11), (170, 11)] {
        dimension[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    dimension[174..182].copy_from_slice(&0.025_f64.to_le_bytes());
    let objects: Vec<_> = [
        (1, 0, vec![0; 8]),
        (2, 0, vec![0; 8]),
        (3, 0, vec![0; 8]),
        (10, 1, offset),
        (11, 2, part_body("JMProtrusionFunction")),
        (12, 3, proxy[8..].to_vec()),
        (13, 4, dimension),
        (5000, 5, navigator_body([1, 2, 3], &[11, 10])),
    ]
    .into_iter()
    .map(|(id, form, body)| Object {
        id,
        form,
        flags: 0,
        body,
    })
    .collect();
    let (cluster, map) = cluster_and_map(&objects);
    let types = type_table(
        &[
            "ReferencePlaneObject",
            "CLSID_JMConstruction",
            "CLSID_JMPart",
            "CLSID_JMTopologyProxy",
            "CLSID_JDim",
            "FeatureNavigatorObject",
        ],
        &[],
    );
    let bytes = document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMtypetable", types),
    ]);
    SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

#[test]
fn construction_offset_states_each_face_that_its_proxy_counts() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::selection::Picks;
    let faces = [
        test_support::face_record(14, [0.0; 3], 1.0),
        test_support::face_record(23, [0.0; 3], 0.005),
    ]
    .concat();
    for (count, unstated) in [
        (2, None),
        (3, Some(cadmpeg_ir::topology::Unstated::Members)),
    ] {
        let result = offset_of_faces(&test_support::topology_proxy(10, 1, count, &faces));
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.id == crate::features::feature_id(10))
            .unwrap();
        assert_eq!(feature.unstated, unstated);
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "feature.selection-unread"),
            unstated.is_some()
        );
        let FeatureOperation::Offset(offset) = &feature.definition.operation else {
            panic!("expected an offset")
        };
        let Picks::Named(picks) = &offset.sets[0].faces.picks else {
            panic!("expected named faces")
        };
        assert_eq!(picks.as_slice().len(), 2);
        let mut ir = result.ir().clone();
        ir.source = None;
        let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error));
    }
}
