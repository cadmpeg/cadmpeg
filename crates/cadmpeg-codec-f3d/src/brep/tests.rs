// SPDX-License-Identifier: Apache-2.0

use super::{body_link_groups, persistent_subentity_tags, tracked_pick, Brep};
use cadmpeg_asm::brep::annotations::{AnnotationRecord, AnnotationSource, AnnotationTag};
use cadmpeg_asm::brep::records::BodyNativeKey;
use cadmpeg_asm::brep::AsmBrep;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::recipes::CreationTimestamp;
use cadmpeg_f3d_native::records::sketch_links::{
    PersistentDesignLink, PersistentSubentityTag, SketchCurveLink,
};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::{BodyId, EdgeId, FaceId, RegionId};
use cadmpeg_ir::topology::{Body, BodyKind, Region};
use std::collections::HashSet;

fn with_limits<T>(
    max_retained: u64,
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &[],
        |policy| policy.limits.max_retained_bytes = max_retained,
        run,
    )
}

fn with_context<T>(run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    with_limits(u64::MAX, run)
}

fn generic_tag_attribute(
    target: AttributeTarget,
    versions: (i64, i64),
    group_count: i64,
    groups: Vec<AttributeValue>,
) -> SourceAttribute {
    SourceAttribute {
        values: [
            AttributeValue::String("generic_tag_attrib_def".into()),
            AttributeValue::Integer(versions.0),
            AttributeValue::Integer(versions.1),
            AttributeValue::Integer(-1),
            AttributeValue::String("generic_tag_attrib_def ".into()),
            AttributeValue::Integer(group_count),
        ]
        .into_iter()
        .chain(groups)
        .map(Some)
        .collect(),
        ..SourceAttribute::new(
            "f3d:brep:attribute#1".try_into().expect("valid identity"),
            target.into(),
            "ATTRIB_CUSTOM-attrib".into(),
        )
    }
}

/// An attribute of `target` that stores the pick values `values`.
fn tracking_attribute(target: AttributeTarget, values: &[i64]) -> SourceAttribute {
    SourceAttribute {
        values: std::iter::once(AttributeValue::String("FPM_tracked_attrib_def".into()))
            .chain(values.iter().copied().map(AttributeValue::Integer))
            .map(Some)
            .collect(),
        ..SourceAttribute::new(
            "f3d:brep:attribute#1".try_into().expect("valid identity"),
            target.into(),
            "ATTRIB_CUSTOM-attrib".into(),
        )
    }
}

#[test]
fn a_tracking_attribute_stores_the_record_index_of_one_pick() {
    for (values, pick) in [
        (&[1, 52][..], Some(52)),
        (&[2, 52][..], None),
        (&[1, -1][..], None),
        (&[1][..], None),
        (&[1, 52, 0][..], None),
    ] {
        let face = AttributeTarget::Face(FaceId::mint("f3d:test:face#1").unwrap());
        assert_eq!(tracked_pick(&tracking_attribute(face, values)), pick);
    }
}

#[test]
fn a_state_lists_the_picks_of_its_faces_and_edges_by_entity() {
    use cadmpeg_f3d_native::history_records::AsmHistoricalPickTags;
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;

    let face =
        |slot: i64| AttributeTarget::Face(FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap());
    let edge =
        |slot: i64| AttributeTarget::Edge(EdgeId::mint(format!("f3d:brep:entity#{slot}")).unwrap());
    let body = AttributeTarget::Body(BodyId::mint("f3d:brep:entity#1").unwrap());
    let asm = AsmBrep {
        attributes: [
            (face(7), 52),
            (edge(3), 60),
            (face(7), 41),
            (body, 9),
            (face(5), 52),
        ]
        .into_iter()
        .map(|(target, pick)| tracking_attribute(target, &[1, pick]))
        .collect(),
        ..AsmBrep::default()
    };
    let topology =
        crate::history::topology_rows::historical_topology_with_tags(&Brep::from_asm(asm).unwrap())
            .unwrap()
            .unwrap();
    let row = |entity_ref, entity_kind, picks: &[u32]| AsmHistoricalPickTags {
        entity_ref,
        entity_kind,
        picks: picks.to_vec(),
    };
    assert_eq!(
        topology.pick_tags,
        vec![
            row(3, AsmHistoricalEntityKind::Edge, &[60]),
            row(5, AsmHistoricalEntityKind::Face, &[52]),
            row(7, AsmHistoricalEntityKind::Face, &[41, 52]),
        ]
    );
}

#[test]
fn a_face_group_of_version_three_states_its_discriminator() {
    for (word, read) in [
        (0, Some(0)),
        (67_109_376, Some(67_109_376)),
        (i64::from(u32::MAX), Some(u32::MAX)),
        (-1, None),
        (i64::from(u32::MAX) + 1, None),
    ] {
        let attribute = generic_tag_attribute(
            AttributeTarget::Face(FaceId::mint("f3d:test:face#1").expect("identity grammar")),
            (3, 3),
            1,
            vec![
                AttributeValue::Integer(1),
                AttributeValue::String("2".into()),
                AttributeValue::Integer(0),
                AttributeValue::Integer(2),
                AttributeValue::Integer(307),
                AttributeValue::Integer(309),
                AttributeValue::Integer(word),
            ],
        );
        let tags = persistent_subentity_tags(&attribute).unwrap();
        assert_eq!(tags.first().map(|tag| tag.discriminator), read, "{word}");
    }
}

#[test]
fn generic_tag_payload_rejects_mixed_or_unsupported_envelope_versions() {
    let groups = vec![
        AttributeValue::Integer(7),
        AttributeValue::String("97".into()),
        AttributeValue::Integer(0),
        AttributeValue::Integer(0),
        AttributeValue::Integer(0),
    ];
    for versions in [(2, 3), (1, 1), (4, 4)] {
        let attribute = generic_tag_attribute(
            AttributeTarget::Face(FaceId::mint("f3d:test:face#1").expect("identity grammar")),
            versions,
            1,
            groups.clone(),
        );
        assert!(persistent_subentity_tags(&attribute).unwrap().is_empty());
    }
}

#[test]
fn a_body_group_links_its_design_id_and_tells_whether_it_states_its_length() {
    for (version, terminators) in [(2, 1), (3, 2)] {
        let groups = [
            (3, "301", 1),
            (4, "1092", 7),
            (4, "900", 42),
            (3, "1096", 5),
            (5, "12345", 27),
            (1, "9", 2),
        ];
        let attribute = generic_tag_attribute(
            AttributeTarget::Body(BodyId::mint("f3d:test:body#1").expect("identity grammar")),
            (version, version),
            6,
            groups
                .into_iter()
                .flat_map(|(length, id, reference)| {
                    [
                        AttributeValue::Integer(length),
                        AttributeValue::String(id.into()),
                        AttributeValue::Integer(reference),
                    ]
                    .into_iter()
                    .chain(std::iter::repeat_n(AttributeValue::Integer(0), terminators))
                })
                .collect(),
        );
        let (read, malformed) = body_link_groups(&attribute).unwrap();
        assert!(!malformed);
        assert_eq!(
            read.iter()
                .map(|group| (
                    group.link.ordinal,
                    group.link.design_id.as_str(),
                    group.link.design_reference,
                    group.states_length
                ))
                .collect::<Vec<_>>(),
            [
                (0, "301", 1, true),
                (1, "1092", 7, true),
                (2, "900", 42, false),
                (3, "1096", 5, false),
                (4, "12345", 27, true),
                (5, "9", 2, true)
            ]
        );
    }
}

#[test]
fn brep_qualification_rewrites_owned_ids_and_cross_references() {
    let body = BodyId::mint("f3d:brep:entity#1").expect("identity grammar");
    let region = RegionId::mint("f3d:brep:entity#2").expect("identity grammar");
    let mut brep = Brep {
        asm: AsmBrep {
            bodies: vec![Body::new(body.clone(), BodyKind::default())],
            regions: vec![Region::new(region, body.clone(), Vec::new())],

            body_native_keys: vec![BodyNativeKey {
                source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                    cadmpeg_f3d_native::ids::ID_FORMAT,
                ),
                body,
                record_index: 1,
                body_ordinal: 0,
                source_brep: Some("BREP.source.smbh".into()),
                asm_body_key: Some(7),
            }],
            annotation_records: vec![AnnotationRecord {
                id: cadmpeg_ir::ids::Identity::new("f3d:brep:entity#1").unwrap(),
                source: Some(AnnotationSource {
                    stream: "asset/BREP.source.smbh".into(),
                    offset: 10,
                    tag: AnnotationTag::Record("body".into()),
                    derived_fields: Vec::new(),
                }),
            }],
            ..AsmBrep::default()
        },
        ..Brep::default()
    };

    with_context(|ctx| brep.qualify_ids(ctx, cadmpeg_f3d_native::ids::ID_FORMAT, "source"))
        .expect("qualify BREP");

    let qualified = BodyId::mint("f3d:brep/source/brep:entity#1").expect("identity grammar");
    assert_eq!(brep.asm.bodies[0].id, qualified);
    assert_eq!(brep.asm.regions[0].body, qualified);
    assert_eq!(brep.asm.body_native_keys[0].body, qualified);
    assert_eq!(
        brep.asm
            .body_native_keys
            .iter()
            .find(|record| record.body == qualified)
            .and_then(|record| record.asm_body_key.as_ref()),
        Some(&7)
    );
    assert_eq!(
        brep.asm.annotation_records[0].id.as_str(),
        qualified.as_str()
    );
    assert_eq!(
        brep.asm.body_native_keys[0].source_brep.as_deref(),
        Some("BREP.source.smbh")
    );
}

#[test]
fn body_key_retention_keeps_only_the_selected_connected_graph() {
    let body = |index| {
        Body::new(
            BodyId::mint(format!("f3d:brep:entity#{index}")).expect("identity grammar"),
            BodyKind::default(),
        )
    };
    let native_key = |index, key| BodyNativeKey {
        source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
            cadmpeg_f3d_native::ids::ID_FORMAT,
        ),
        body: BodyId::mint(format!("f3d:brep:entity#{index}")).expect("identity grammar"),
        record_index: index,
        body_ordinal: index - 1,
        source_brep: Some("BREP.source.smbh".into()),
        asm_body_key: Some(key),
    };
    let mut brep = Brep {
        asm: AsmBrep {
            bodies: vec![
                Body {
                    name: Some("f3d:brep:entity#3".into()),
                    ..body(1)
                },
                body(3),
            ],
            regions: vec![
                Region::new(
                    RegionId::mint("f3d:brep:entity#2").expect("identity grammar"),
                    BodyId::mint("f3d:brep:entity#1").expect("identity grammar"),
                    Vec::new(),
                ),
                Region::new(
                    RegionId::mint("f3d:brep:entity#4").expect("identity grammar"),
                    BodyId::mint("f3d:brep:entity#3").expect("identity grammar"),
                    Vec::new(),
                ),
            ],

            body_native_keys: vec![native_key(1, 10), native_key(3, 20)],
            ..AsmBrep::default()
        },
        ..Brep::default()
    };

    with_context(|ctx| brep.retain_body_keys(ctx, &HashSet::from([20]), false))
        .expect("retain body graph");

    assert_eq!(brep.asm.bodies.len(), 1);
    assert_eq!(brep.asm.bodies[0].id.as_str(), "f3d:brep:entity#3");
    assert_eq!(brep.asm.regions.len(), 1);
    assert_eq!(brep.asm.regions[0].id.as_str(), "f3d:brep:entity#4");
    assert_eq!(brep.asm.body_native_keys.len(), 1);
    assert_eq!(
        brep.asm
            .body_native_keys
            .iter()
            .filter(|record| record.asm_body_key.is_some())
            .count(),
        1
    );
}

#[test]
fn body_key_retention_preserves_derived_links_for_reachable_targets() {
    let body = |index| {
        Body::new(
            BodyId::mint(format!("f3d:brep:entity#{index}")).expect("identity grammar"),
            BodyKind::default(),
        )
    };
    let native_key = |index, key| BodyNativeKey {
        source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
            cadmpeg_f3d_native::ids::ID_FORMAT,
        ),
        body: BodyId::mint(format!("f3d:brep:entity#{index}")).expect("identity grammar"),
        record_index: index,
        body_ordinal: index - 1,
        source_brep: Some("BREP.source.smbh".into()),
        asm_body_key: Some(key),
    };
    let target = |index| {
        AttributeTarget::Body(
            BodyId::mint(format!("f3d:brep:entity#{index}")).expect("identity grammar"),
        )
    };
    let mut brep = Brep {
        asm: AsmBrep {
            bodies: vec![body(1), body(3)],

            body_native_keys: vec![native_key(1, 10), native_key(3, 20)],
            ..AsmBrep::default()
        },
        sketch_curve_links: vec![
            SketchCurveLink {
                id: "link-retained".into(),
                target: target(1),
                sketch_curve_id: 1,
                ref_b: 0,
                sense: None,
                role: 0,
                closure: 0,
            },
            SketchCurveLink {
                id: "link-dropped".into(),
                target: target(3),
                sketch_curve_id: 3,
                ref_b: 0,
                sense: None,
                role: 0,
                closure: 0,
            },
        ],
        persistent_design_links: vec![
            PersistentDesignLink {
                id: "design-retained".into(),
                target: target(1),
                design_id: "301".to_owned().try_into().unwrap(),

                design_reference: 1,
                ordinal: 0,
            },
            PersistentDesignLink {
                id: "design-dropped".into(),
                target: target(3),
                design_id: "303".to_owned().try_into().unwrap(),

                design_reference: 3,
                ordinal: 0,
            },
        ],
        persistent_subentity_tags: vec![
            PersistentSubentityTag {
                id: "tag-retained".into(),
                target: target(1),
                selector: 1,
                token: cadmpeg_core::text::NonBlankString::new("97").unwrap(),
                token_integer: 0,
                discriminator: 0,
                design_references: vec![1],
                ordinal: 0,
            },
            PersistentSubentityTag {
                id: "f3d:design:persistent-subentity-tag#3:0".into(),
                target: target(3),
                selector: 1,
                token: cadmpeg_core::text::NonBlankString::new("97").unwrap(),
                token_integer: 0,
                discriminator: 0,
                design_references: vec![3],
                ordinal: 0,
            },
        ],
        replaced_subentity_tags: Vec::new(),
        creation_timestamps: vec![
            CreationTimestamp {
                id: "time-retained".into(),
                target: target(1),
                record_index: 1,
                unix_microseconds: cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
            },
            CreationTimestamp {
                id: "time-dropped".into(),
                target: target(3),
                record_index: 3,
                unix_microseconds: cadmpeg_ir::scalar::FiniteReal::new(3.0).unwrap(),
            },
        ],
        sketch_region_bodies_omitted: crate::loss::named_records::NamedRecords::default(),
        ordinal_blobs: std::collections::BTreeSet::new(),
        contested_selectors: crate::loss::named_records::NamedRecords::default(),
        framing_losses: Vec::new(),
    };

    let past = with_context(|ctx| {
        brep.retain_current_bodies(ctx, &HashSet::from([10]), &[10, 20].into(), false)
    })
    .expect("retain body graph");

    assert_eq!(brep.sketch_curve_links.len(), 1);
    assert_eq!(brep.persistent_design_links.len(), 1);
    assert_eq!(brep.persistent_subentity_tags.len(), 1);
    assert_eq!(brep.creation_timestamps.len(), 1);
    assert_eq!(brep.persistent_subentity_tags[0].id, "tag-retained");
    let ids = past.iter().map(|tag| tag.id.as_str()).collect::<Vec<_>>();
    assert_eq!(ids, ["f3d:design:past-subentity-tag#3:0"]);
    assert!(past[0].is_past());

    let mut shadowed = past.clone();
    shadowed[0].design_references = vec![1];
    brep.add_past_tags(shadowed);
    assert_eq!(brep.persistent_subentity_tags.len(), 1);
    let mut partly = past;
    partly[0].design_references = vec![1, 3];
    brep.add_past_tags(partly);
    assert_eq!(brep.persistent_subentity_tags.len(), 2);
    assert_eq!(brep.persistent_subentity_tags[1].design_references, [3]);
}

#[test]
fn source_curve_keys_retain_distinct_qualifiers_in_every_payload_form() {
    for qualifier in [0u64, 165, 26302, u64::MAX] {
        let mut forms = vec![vec![
            AttributeValue::Integer(1),
            AttributeValue::Integer(1),
            AttributeValue::Integer(3),
            AttributeValue::String(format!("149 {qualifier} 1 0 2 1")),
        ]];
        if let Ok(qualifier) = i64::try_from(qualifier) {
            for form in [0, 2] {
                let mut values = vec![
                    AttributeValue::Integer(1),
                    AttributeValue::Integer(1),
                    AttributeValue::Integer(form),
                    AttributeValue::Integer(149),
                    AttributeValue::Integer(qualifier),
                    AttributeValue::Integer(1),
                    AttributeValue::Integer(2),
                    AttributeValue::Integer(1),
                ];
                if form == 2 {
                    values.push(AttributeValue::Integer(0));
                }
                forms.push(values);
            }
        }
        for values in forms {
            let values = values.into_iter().map(Some).collect::<Vec<_>>();
            let payload = super::sketch_link_payload(&values).expect("source-curve key");
            assert_eq!((payload.sketch_curve_id, payload.ref_b), (149, qualifier));
        }
    }
}

#[derive(Clone, Copy)]
struct RegionBody {
    edges: u32,
    linked_edges: u32,
    coedge_links: bool,
    face_attribute: bool,
    wire_edge: bool,
}

const SKETCH_REGION: RegionBody = RegionBody {
    edges: 4,
    linked_edges: 4,
    coedge_links: false,
    face_attribute: false,
    wire_edge: false,
};

const SOLID: RegionBody = RegionBody {
    edges: 4,
    linked_edges: 0,
    coedge_links: true,
    face_attribute: true,
    wire_edge: false,
};

fn sketch_region_brep(bodies: &[RegionBody], key: Option<u64>) -> Brep {
    let mut asm = AsmBrep::default();
    let mut links = Vec::new();
    for (ordinal, spec) in (0_u32..).zip(bodies) {
        let entity = |slot: u32, index: u32| {
            format!(
                "f3d:brep:entity#{}",
                1000 * (ordinal + 1) + 100 * slot + index
            )
        };
        let body = entity(0, 1);
        let region = entity(1, 1);
        let shell = entity(2, 1);
        let face = entity(3, 1);
        let ring = entity(4, 1);
        asm.bodies
            .push(json::from_value(cadmpeg_core::json!({"id": body, "kind": "solid"})).unwrap());
        asm.regions.push(Region::new(
            RegionId::mint(region.clone()).unwrap(),
            BodyId::mint(body.clone()).unwrap(),
            vec![cadmpeg_ir::ids::ShellId::mint(shell.clone()).unwrap()],
        ));
        asm.shells.push(cadmpeg_ir::topology::Shell::with_members(
            cadmpeg_ir::ids::ShellId::mint(shell.clone()).unwrap(),
            RegionId::mint(region).unwrap(),
            if spec.wire_edge {
                vec![cadmpeg_ir::ids::EdgeId::mint(entity(5, 90)).unwrap()]
            } else {
                Vec::new()
            },
            Vec::new(),
        ));
        asm.faces.push(
            json::from_value(cadmpeg_core::json!({
                "id": face, "shell": shell, "surface": entity(6, 1), "sense": "forward",
                "loops": {"kind": "unspecified", "loops": if spec.edges == 0 { vec![] } else { vec![ring.clone()] }},
            }))
            .unwrap(),
        );
        let coedges = (0..spec.edges)
            .map(|index| entity(7, index))
            .collect::<Vec<_>>();
        if spec.edges != 0 {
            asm.loops.push(
                json::from_value(cadmpeg_core::json!({
                    "id": ring, "face": face, "boundary": {"kind": "ring", "coedges": coedges, "vertex_uses": []},
                }))
                .unwrap(),
            );
        }
        for index in 0..spec.edges {
            let edge = entity(5, index);
            asm.coedges.push(
                json::from_value(cadmpeg_core::json!({
                    "id": coedges[usize::try_from(index).unwrap()], "owner_loop": ring, "edge": edge,
                    "radial_next": coedges[usize::try_from(index).unwrap()], "sense": "forward", "pcurves": [],
                }))
                .unwrap(),
            );
            let link_target = if index < spec.linked_edges {
                Some(AttributeTarget::Edge(
                    cadmpeg_ir::ids::EdgeId::mint(edge).unwrap(),
                ))
            } else if spec.coedge_links {
                Some(AttributeTarget::Coedge(
                    cadmpeg_ir::ids::CoedgeId::mint(
                        coedges[usize::try_from(index).unwrap()].clone(),
                    )
                    .unwrap(),
                ))
            } else {
                None
            };
            if let Some(target) = link_target {
                links.push(SketchCurveLink {
                    id: format!("link-{ordinal}-{index}"),
                    target,
                    sketch_curve_id: 1,
                    ref_b: 0,
                    sense: None,
                    role: 0,
                    closure: 0,
                });
            }
        }
        if spec.face_attribute {
            asm.attributes.push(
                json::from_value(cadmpeg_core::json!({
                    "id": entity(8, 1), "target": {"entity": {"kind": "face", "value": face}},
                    "name": "generic_tag_attrib_def", "values": [],
                }))
                .unwrap(),
            );
        }
        asm.body_native_keys.push(BodyNativeKey {
            source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
                cadmpeg_f3d_native::ids::ID_FORMAT,
            ),
            body: BodyId::mint(body).unwrap(),
            record_index: ordinal + 1,
            body_ordinal: ordinal,
            source_brep: Some("BREP.source.smb".into()),
            asm_body_key: key,
        });
    }
    Brep {
        asm,
        sketch_curve_links: links,
        ..Brep::default()
    }
}

#[test]
fn a_body_with_an_ordinary_lump_beside_a_sketch_region_is_a_model_body() {
    const SPHERE: RegionBody = RegionBody {
        edges: 0,
        linked_edges: 0,
        ..SKETCH_REGION
    };
    for lumps in [
        [SOLID, SKETCH_REGION],
        [SKETCH_REGION, SOLID],
        [SPHERE, SKETCH_REGION],
        [SKETCH_REGION, SPHERE],
    ] {
        let mut brep = sketch_region_brep(&lumps, None);
        let body = brep.asm.bodies[0].id.clone();
        brep.asm.bodies.truncate(1);
        brep.asm.body_native_keys.truncate(1);
        for region in &mut brep.asm.regions {
            region.body = body.clone();
        }
        assert!(with_context(|ctx| brep.omit_sketch_region_bodies(ctx, 0))
            .unwrap()
            .is_empty());
        assert_eq!(brep.asm.bodies.len(), 1);
    }
}

#[test]
fn generic_tag_payload_retains_token_integer() {
    for version in [2, 3] {
        for token_integer in [0u32, 4012, u32::MAX] {
            let mut groups = vec![
                AttributeValue::Integer(7),
                AttributeValue::String("97".into()),
                AttributeValue::Integer(i64::from(token_integer)),
                AttributeValue::Integer(1),
                AttributeValue::Integer(-302),
            ];
            if version == 3 {
                groups.push(AttributeValue::Integer(0));
            }
            let attribute = generic_tag_attribute(
                AttributeTarget::Face(FaceId::mint("f3d:test:face#1").unwrap()),
                (version, version),
                1,
                groups,
            );
            let tags = persistent_subentity_tags(&attribute).unwrap();
            assert_eq!(tags.len(), 1);
            assert_eq!(tags[0].token_integer, token_integer);
            assert_eq!(tags[0].design_references, [-302]);
        }
    }
}

#[test]
fn groups_with_an_empty_token_leave_the_other_groups_and_one_counted_loss() {
    let tag_group = |length: i64, token: &str, reference: i64| {
        [
            AttributeValue::Integer(length),
            AttributeValue::String(token.into()),
            AttributeValue::Integer(0),
            AttributeValue::Integer(1),
            AttributeValue::Integer(reference),
            AttributeValue::Integer(0),
        ]
    };
    let attribute = |face: &str, groups: [[AttributeValue; 6]; 2]| {
        generic_tag_attribute(
            AttributeTarget::Face(FaceId::mint(face).unwrap()),
            (3, 3),
            2,
            groups.concat(),
        )
    };
    let brep = Brep::from_asm(AsmBrep {
        attributes: vec![
            attribute(
                "f3d:test:face#1",
                [tag_group(0, "", 302), tag_group(2, "97", 303)],
            ),
            attribute(
                "f3d:test:face#2",
                [tag_group(0, "", 302), tag_group(0, "", 304)],
            ),
            attribute(
                "f3d:test:face#3",
                [tag_group(1, " ", 302), tag_group(2, "97", 303)],
            ),
        ],
        ..AsmBrep::default()
    })
    .unwrap();
    let tags = brep.persistent_subentity_tags.iter();
    assert_eq!(
        tags.map(|tag| (tag.token.as_str(), tag.ordinal))
            .collect::<Vec<_>>(),
        [("97", 0)]
    );
    let losses = brep.framing_losses.iter();
    assert_eq!(
        losses
            .map(|loss| (loss.code.clone(), loss.count))
            .collect::<Vec<_>>(),
        [
            (
                crate::loss::F3dLossCode::PersistentSubentityTagUnreadable.kind(),
                Some(1)
            ),
            (
                crate::loss::F3dLossCode::PersistentSubentityTagUnnamed.kind(),
                Some(3)
            ),
        ]
    );
}

#[test]
fn malformed_generic_tag_group_records_framing_loss() {
    let malformed = generic_tag_attribute(
        AttributeTarget::Face(FaceId::mint("f3d:test:face#1").unwrap()),
        (3, 3),
        1,
        vec![
            AttributeValue::Integer(7),
            AttributeValue::String("97".into()),
            AttributeValue::Integer(1),
            AttributeValue::Integer(1),
            AttributeValue::Integer(-302),
            AttributeValue::Integer(0),
            // Trailing extra integer invalidates the group payload.
            AttributeValue::Integer(99),
        ],
    );
    let brep = Brep::from_asm(AsmBrep {
        attributes: vec![malformed.clone()],
        ..AsmBrep::default()
    })
    .unwrap();
    assert!(brep.persistent_subentity_tags.is_empty());
    assert!(
        brep.framing_losses
            .iter()
            .any(|loss| loss.code
                == crate::loss::F3dLossCode::PersistentSubentityTagUnreadable.kind()),
        "expected PersistentSubentityTagUnreadable loss, got {:?}",
        brep.framing_losses
    );

    // Negative group_count must also be flagged as malformed, not dropped silently.
    let negative = generic_tag_attribute(
        AttributeTarget::Face(FaceId::mint("f3d:test:face#2").unwrap()),
        (3, 3),
        -1,
        Vec::new(),
    );
    let brep = Brep::from_asm(AsmBrep {
        attributes: vec![negative],
        ..AsmBrep::default()
    })
    .unwrap();
    assert!(
        brep.framing_losses
            .iter()
            .any(|loss| loss.code
                == crate::loss::F3dLossCode::PersistentSubentityTagUnreadable.kind()),
        "negative group_count should emit PersistentSubentityTagUnreadable, got {:?}",
        brep.framing_losses
    );

    // model_graph with ModelingHistory (without native f3d) also collects the loss.
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let graph = super::model_graph(
        &ctx,
        AsmBrep {
            attributes: vec![malformed],
            ..AsmBrep::default()
        },
    )
    .unwrap();
    assert!(
        graph
            .framing_losses
            .iter()
            .any(|loss| loss.code
                == crate::loss::F3dLossCode::PersistentSubentityTagUnreadable.kind()),
        "model_graph with ModelingHistory should emit PersistentSubentityTagUnreadable, got {:?}",
        graph.framing_losses
    );

    // body_link_groups reports negative group_count as malformed.
    let negative_body = generic_tag_attribute(
        AttributeTarget::Body(BodyId::mint("f3d:test:body#1").unwrap()),
        (3, 3),
        -1,
        Vec::new(),
    );
    let (groups, malformed) = body_link_groups(&negative_body).unwrap();
    assert!(groups.is_empty() && malformed);
    let brep = Brep::from_asm(AsmBrep {
        attributes: vec![negative_body.clone()],
        ..AsmBrep::default()
    })
    .unwrap();
    assert!(
        brep.framing_losses
            .iter()
            .any(|loss| loss.code
                == crate::loss::F3dLossCode::PersistentSubentityTagUnreadable.kind()),
        "Brep::from_asm should collect negative body group_count loss, got {:?}",
        brep.framing_losses
    );
}
