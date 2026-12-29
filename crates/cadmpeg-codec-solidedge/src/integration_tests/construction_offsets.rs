// SPDX-License-Identifier: Apache-2.0
use super::*;

fn decode_construction_offset(kept: usize) -> cadmpeg_ir::codec::DecodeResult {
    use test_support::{cluster_and_map, document, navigator_body, part_body, type_table, Object};
    let mut offset = part_body("JMOffsetSurfaceAssocFunc");
    let end = offset.len();
    offset.resize(end + 128, 0);
    for (slot, id) in [(40, 11_u32), (68, 12), (124, 13)] {
        offset[end + slot..end + slot + 4].copy_from_slice(&id.to_le_bytes());
    }
    offset.truncate(end + kept);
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
        ("PSMclustertable", test_support::cluster_table(&[0])),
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
    crate::test_support::decode(bytes)
}

#[track_caller]
fn assert_neutral_model_is_valid(result: &cadmpeg_ir::codec::DecodeResult) {
    let mut ir = result.ir().clone();
    ir.source = None;
    let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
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
fn construction_offset_decodes_and_checks() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let result = decode_construction_offset(128);
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id == crate::feature_list::feature_id(10))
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
    assert_neutral_model_is_valid(&result);
}

/// An offset by `metres` of the faces that `proxy` selects, with the side value
/// `side`, or with no side object.
fn offset_of_faces(
    proxy: &[u8],
    metres: f64,
    side: Option<f64>,
) -> cadmpeg_ir::codec::DecodeResult {
    offset_with_bodies(proxy, metres, side, &[], false)
}

/// [`offset_of_faces`] with the body records `records`, and with a stored
/// construction body of identifier 1 when `stored` is set.
fn offset_with_bodies(
    proxy: &[u8],
    metres: f64,
    side: Option<f64>,
    records: &[Vec<u8>],
    stored: bool,
) -> cadmpeg_ir::codec::DecodeResult {
    use test_support::{cluster_and_map, document, navigator_body, part_body, type_table, Object};
    let mut offset = part_body("JMOffsetSurfaceAssocFunc");
    let end = offset.len();
    offset.resize(end + 128, 0);
    for (slot, id) in [
        (40, 11_u32),
        (68, 12),
        (96, side.map_or(0, |_| 14)),
        (124, 13),
    ] {
        offset[end + slot..end + slot + 4].copy_from_slice(&id.to_le_bytes());
    }
    let mut dimension = vec![0; 182];
    for (at, value) in [(116, 1_u32), (120, 11), (170, 11)] {
        dimension[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    dimension[174..182].copy_from_slice(&metres.to_le_bytes());
    let objects: Vec<_> = [
        (1, 0, vec![0; 8]),
        (2, 0, vec![0; 8]),
        (3, 0, vec![0; 8]),
        (
            7,
            7,
            test_support::part_owner_bodies(1, records)[8..].to_vec(),
        ),
        (10, 1, offset),
        (11, 2, part_body("JMProtrusionFunction")),
        (12, 3, proxy[8..].to_vec()),
        (13, 4, dimension),
        (14, 6, side.unwrap_or_default().to_le_bytes().to_vec()),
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
            "Double Value Object",
            "CLSID_JMPartOwner",
        ],
        &[],
    );
    let mut streams = vec![
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", test_support::cluster_table(&[0])),
        ("PSMtypetable", types),
    ];
    if stored {
        streams.push((
            "PARASOLID/CNSTRCT0.P_B",
            test_support::role_partition_with_identifier(
                "MONIKER/BODY_ID_ATTRIB",
                "SE 7.0.0.1 Type96",
                Some(1.0),
            ),
        ));
    }
    let bytes = document(&streams);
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
        let result = offset_of_faces(
            &test_support::topology_proxy(10, 1, count, &faces),
            0.025,
            Some(2.0),
        );
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.id == crate::feature_list::feature_id(10))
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
        let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
        assert!(!report
            .findings
            .iter()
            .any(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error));
    }
}

#[test]
fn construction_offset_side_gives_the_sign_of_the_distance() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::scalar::Length;
    let faces = test_support::face_record(23, [0.0; 3], 0.005);
    let proxy = test_support::topology_proxy(10, 1, 1, &faces);
    for (metres, side, expected) in [
        (0.025, Some(1.0), -25.0),
        (0.025, Some(2.0), 25.0),
        // A side that does not read keeps the distance.
        (0.025, Some(3.0), 25.0),
        (0.025, None, 25.0),
        // A copy in place has no side.
        (0.0, Some(1.0), 0.0),
    ] {
        let result = offset_of_faces(&proxy, metres, side);
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.id == crate::feature_list::feature_id(10))
            .unwrap();
        assert_eq!(feature.unstated, None);
        let FeatureOperation::Offset(offset) = &feature.definition.operation else {
            panic!("expected an offset")
        };
        let Some(Dimension::Literal(distance)) = &offset.sets[0].distance else {
            panic!("expected a literal distance")
        };
        assert_eq!(Length::new(expected), Some(*distance), "side {side:?}");
        assert_eq!(
            distance.get().is_sign_negative(),
            expected.is_sign_negative(),
            "side {side:?}"
        );
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.construction-offset-assumed"));
        assert_neutral_model_is_valid(&result);
    }
}

#[test]
fn construction_offset_states_the_body_that_its_record_says_it_made() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::names::{CodecName, NativeNameValue};
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::design::selection::{Anchor, Picks};
    let faces = test_support::face_record(23, [0.0; 3], 0.005);
    let proxy = test_support::topology_proxy(10, 1, 1, &faces);
    let name = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "result_body").unwrap();
    let numbered = |kind, creator| test_support::body_record(kind, 0x0c, creator, &[creator], "");
    let texted = |feature| {
        let mut record = test_support::body_records::part_copy_body_record(1, "text", &[feature]);
        record[2] = 2;
        record
    };
    // Each offset charges its assumption once, and a creator text once more.
    for (record, stored, stated, charges) in [
        (numbered(2, 10), false, true, 1),
        (numbered(2, 10), true, true, 1),
        (texted(10), true, true, 2),
        // Records of another feature, and a design body.
        (numbered(2, 11), false, false, 1),
        (texted(11), false, false, 1),
        (numbered(1, 10), false, false, 1),
    ] {
        let result = offset_with_bodies(&proxy, 0.025, Some(2.0), &[record], stored);
        let assumed = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "feature.construction-offset-assumed")
            .count();
        assert_eq!(assumed, charges);
        let ir = result.ir();
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id == crate::feature_list::feature_id(10))
            .unwrap();
        let FeatureOperation::Offset(offset) = &feature.definition.operation else {
            panic!("expected an offset")
        };
        let Some(NativeOption::Selection(selection)) = offset.native_options.get(&name) else {
            assert!(!stated);
            continue;
        };
        assert!(stated);
        assert_eq!(selection.at, Anchor::Current);
        let Picks::Named(picks) = &selection.picks else {
            panic!("expected a named body")
        };
        let [pick] = picks.as_slice() else {
            panic!("expected one body")
        };
        assert_eq!(
            pick.native.as_ref().unwrap().value,
            NativeNameValue::Integers(vec![1])
        );
        let body = stored.then(|| vec![EntityRef::Body(ir.geometry.bodies[0].id.clone())]);
        assert_eq!(pick.resolved, body);
        assert_neutral_model_is_valid(&result);
    }
}
