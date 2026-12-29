// SPDX-License-Identifier: Apache-2.0

use super::{
    positive, read_definition, BaseVersion, DataType, SchemaBase, SchemaField, SchemaPlan,
};
use crate::test_support::with_decode_context;
use cadmpeg_core::decode::View;
use cadmpeg_core::serde_erase::json;

pub(super) fn read(
    bytes: &[u8],
    offset: usize,
) -> Result<Option<(SchemaPlan, usize)>, cadmpeg_core::CodecError> {
    let mut view = View::over_retained(bytes);
    let Some((kind, count)) = (|| {
        view.seek(offset)?;
        Some((view.u16_be()?, view.u8()?))
    })() else {
        return Ok(None);
    };
    let Some(plan) = read_definition(&mut view, BaseVersion::V13006, kind, count)? else {
        return Ok(None);
    };
    Ok(Some((plan, view.position())))
}

fn descriptor(bytes: &mut Vec<u8>, op: u8, name: &str, class: u16, scalar: u8) {
    bytes.push(op);
    bytes.push(u8::try_from(name.len()).unwrap());
    bytes.extend_from_slice(name.as_bytes());
    bytes.extend_from_slice(&class.to_be_bytes());
    bytes.extend_from_slice(&[0, 1]);
    if class == 0 {
        bytes.extend_from_slice(&[1, scalar]);
    }
}

fn world(mesh: bool, lattice: bool) -> Vec<u8> {
    assert!(!lattice || mesh);
    let mut bytes = vec![
        0,
        101,
        if lattice {
            19
        } else if mesh {
            18
        } else {
            15
        },
    ];
    bytes.extend_from_slice(b"CCCCCCC");
    if mesh {
        descriptor(&mut bytes, b'I', "mesh", 1006, 0);
        descriptor(&mut bytes, b'I', "polyline", 1008, 0);
    }
    if lattice {
        descriptor(&mut bytes, b'I', "lattice", 222, 0);
    }
    bytes.extend_from_slice(b"CC");
    descriptor(&mut bytes, b'I', "attdef_list", 74, 0);
    bytes.extend_from_slice(b"CC");
    descriptor(&mut bytes, b'A', "index_map_offset", 0, b'd');
    descriptor(&mut bytes, b'A', "index_map", 82, 0);
    descriptor(&mut bytes, b'A', "schema_embedding_map", 82, 0);
    if mesh {
        descriptor(&mut bytes, b'A', "mesh_offset_data", 206, 0);
    }
    bytes.push(b'Z');
    bytes
}

#[test]
fn world_variants_come_from_edit_fields_and_end_before_the_instance() {
    with_decode_context(|_ctx| {
        for (mesh, lattice, count) in [(false, false, 15), (true, false, 18), (true, true, 19)] {
            let mut bytes = world(mesh, lattice);
            let end = bytes.len();
            bytes.extend_from_slice(&[0, 2, 0, 1, 1]);
            let (schema, actual_end) = read(&bytes, 0).unwrap().unwrap();
            assert_eq!(actual_end, end);
            assert_eq!(schema.kind, 101);
            assert_eq!(schema.fields.len(), count);
            let mut names = vec![
                "assembly",
                "attribute",
                "body",
                "transform",
                "surface",
                "curve",
                "point",
            ];
            if mesh {
                names.extend(["mesh", "polyline"]);
            }
            if lattice {
                names.push("lattice");
            }
            names.extend([
                "alive",
                "attrib_def",
                "attdef_list",
                "highest_id",
                "current_id",
                "index_map_offset",
                "index_map",
                "schema_embedding_map",
            ]);
            if mesh {
                names.push("mesh_offset_data");
            }
            assert_eq!(
                schema
                    .fields
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>(),
                names
            );
            for len in 0..end {
                assert!(read(&bytes[..len], 0).unwrap().is_none());
            }
            for changed in [count - 1, count + 1] {
                let mut invalid = bytes.clone();
                invalid[2] = u8::try_from(changed).unwrap();
                assert!(read(&invalid, 0).unwrap().is_none());
            }
            let mut invalid = bytes.clone();
            invalid[end - 1] = b'X';
            assert!(read(&invalid, 0).unwrap().is_none());
        }
    });
}

#[test]
fn region_insert_and_append_preserve_class_constraints() {
    with_decode_context(|_ctx| {
        for (frame, owner_class) in [(false, 12), (true, 65_000)] {
            let mut bytes = vec![0, 19, if frame { 9 } else { 8 }];
            bytes.extend_from_slice(b"CCCCCC");
            if frame {
                descriptor(&mut bytes, b'I', "frame", 230, 0);
            }
            bytes.push(b'C');
            descriptor(&mut bytes, b'A', "owner", owner_class, 0);
            bytes.push(b'Z');
            let (schema, end) = read(&bytes, 0).unwrap().unwrap();
            assert_eq!(end, bytes.len());
            assert_eq!(schema.fields.last().unwrap().pointer_class, owner_class);
            assert_eq!(
                schema.fields.iter().any(|f| f.name.as_str() == "frame"),
                frame
            );
            let wire = json::to_value(&schema).unwrap();
            assert_eq!(
                wire["fields"][schema.fields.len() - 1]["pointer_class"],
                owner_class
            );
        }
    });
}

#[test]
fn first_use_match_and_zero_field_definition_are_distinct_from_a_missing_edit() {
    with_decode_context(|_ctx| {
        let (schema, end) = read(&[0, 101, 255, 0, 2], 0).unwrap().unwrap();
        assert_eq!(end, 3);
        assert_eq!(schema.fields.len(), 11);
        let (empty, end) = read(&[0, 101, 0, b'Z'], 0).unwrap().unwrap();
        assert!(empty.fields.is_empty());
        assert_eq!(end, 4);
        for bytes in [&[0, 101, 1, b'A', b'Z'][..], &[0, 250, 255]] {
            assert!(read(bytes, 0).unwrap().is_none());
        }
    });
}

#[test]
fn descriptor_positive_integer_and_wire_invariants_are_checked() {
    for (bytes, expected) in [
        (&[0, 1][..], 0),
        (&[127, 255], 32766),
        (&[255, 255, 0, 1], 32767),
    ] {
        assert_eq!(positive(&mut View::over_retained(bytes)), Some(expected));
    }
    for bytes in [&[0, 0][..], &[255, 255, 0, 0]] {
        assert_eq!(positive(&mut View::over_retained(bytes)), None);
    }
    let field = cadmpeg_core::json!({"name":"child", "data_type":"p", "pointer_class":12, "n_elements":0, "transmit":true});
    let valid: SchemaField = json::from_value(field.clone()).unwrap();
    assert_eq!(valid.data_type, DataType::Pointer);
    for (name, value) in [
        ("name", cadmpeg_core::json!("")),
        ("data_type", cadmpeg_core::json!("d")),
        ("transmit", cadmpeg_core::json!(false)),
    ] {
        let mut invalid = field.clone();
        invalid[name] = value;
        assert!(json::from_value::<SchemaField>(invalid).is_err());
    }
}

#[test]
fn unestablished_primary_scalar_codes_cannot_enter_status_metadata() {
    with_decode_context(|_ctx| {
        for scalar in *b"qt" {
            let mut bytes = vec![0, 41, 1, b'D', b'D'];
            descriptor(&mut bytes, b'A', "opaque", 0, scalar);
            bytes.push(b'Z');
            let mut stream = crate::test_support::test_pmarks::prefix(1);
            let start = stream.len();
            stream.extend(bytes);
            stream.extend([0, 2]);
            let owner = super::DeltasRecords::read(&stream).unwrap();
            assert_eq!(owner.suffix().start, start);
            assert_eq!(owner.census().instance_count(), 0);
        }
    });
}

#[test]
fn base_11000_lists_follow_the_embedded_carrier_form() {
    let body: Vec<_> = super::base::fields(BaseVersion::V11000, 12)
        .unwrap()
        .iter()
        .map(|field| (field.name, field.data_type, field.pointer_class))
        .collect();
    assert_eq!(body.len(), 27);
    assert_eq!(body[0], ("highest_node_id", DataType::Integer, 0));
    assert_eq!(body[22], ("vertex", DataType::Pointer, 18));
    assert_eq!(body[23], ("index_map_offset", DataType::Pointer, 82));
    assert_eq!(body[26], ("schema_embedding_map", DataType::Pointer, 82));

    let face: Vec<_> = super::base::fields(BaseVersion::V11000, 14)
        .unwrap()
        .iter()
        .map(|field| (field.name, field.data_type))
        .collect();
    assert_eq!(face.len(), 9);
    assert_eq!(face[2], ("tolerance", DataType::Real));
    assert_eq!(face[8], ("sense", DataType::Char));

    let projected = |version, kind| {
        super::base::fields(version, kind)
            .unwrap()
            .iter()
            .map(|field| {
                (
                    field.name,
                    field.data_type,
                    field.pointer_class,
                    field.n_elements,
                    field.transmit,
                )
            })
            .collect::<Vec<_>>()
    };
    for (kind, list) in [(13, 9), (19, 7), (29, 6), (30, 9), (134, 9)] {
        assert_eq!(projected(BaseVersion::V11000, kind).len(), list);
        assert_eq!(
            projected(BaseVersion::V11000, kind),
            projected(BaseVersion::V11004, kind)
        );
    }
    assert_eq!(
        super::base::maximum(BaseVersion::V11000),
        super::base::maximum(BaseVersion::V11004)
    );
    assert!(super::base::fields(BaseVersion::V11000, 184).is_none());
}

#[test]
fn a_schema_token_names_an_established_or_unestablished_base() {
    for (token, expected) in [
        ("SCH_999_999_13006", SchemaBase::Known(BaseVersion::V13006)),
        ("SCH_SW_33103_11000", SchemaBase::Known(BaseVersion::V11000)),
        ("SCH_PART_1_11004", SchemaBase::Known(BaseVersion::V11004)),
        (
            "SCH_999_999_12006",
            SchemaBase::Unestablished { base: 12006 },
        ),
        (
            "SCH_999_999_14000",
            SchemaBase::Unestablished { base: 14000 },
        ),
        (
            "SCH_999_999_99999",
            SchemaBase::Unestablished { base: 99999 },
        ),
    ] {
        assert_eq!(SchemaBase::parse(token), Some(expected), "{token}");
    }
    for token in ["SCH_999_13006x", "SCH_TEST", "SCH_999_", "SCH_999_999_"] {
        assert_eq!(SchemaBase::parse(token), None, "{token}");
    }
    assert_eq!(SchemaBase::Unestablished { base: 12006 }.number(), 12006);
    assert_eq!(SchemaBase::Known(BaseVersion::V13006).number(), 13006);
}

#[test]
fn pre11004_direct_schemas_map_to_their_field_lists_and_reject_unknown_ones() {
    use super::AssumedFieldLists;

    for (schema, expected) in [
        (1012_u32, AssumedFieldLists::V1012),
        (3000, AssumedFieldLists::V3000),
        (4035, AssumedFieldLists::V4039),
        (4039, AssumedFieldLists::V4039),
        (5054, AssumedFieldLists::V5059),
        (5059, AssumedFieldLists::V5059),
        (7007, AssumedFieldLists::V7007),
        (9003, AssumedFieldLists::V9003),
        (9008, AssumedFieldLists::V9008),
        (10004, AssumedFieldLists::V10004),
    ] {
        assert_eq!(AssumedFieldLists::for_schema(schema), Some(expected));
        assert_eq!(expected.base(), BaseVersion::V11004);
        assert_eq!(super::base::assumed_maximum(expected), 183);
        assert!(super::base::assumes_any(expected, [17_u16].into_iter()));
        assert!(super::base::assumes_any(expected, [80_u16].into_iter()));
        let assumes_face = matches!(
            expected,
            AssumedFieldLists::V1012
                | AssumedFieldLists::V3000
                | AssumedFieldLists::V4039
                | AssumedFieldLists::V5059
        );
        assert_eq!(
            super::base::assumes_any(expected, [14_u16].into_iter()),
            assumes_face
        );
    }
    for unknown in [500_u32, 2000, 6000, 9999, 18007, 19008] {
        assert_eq!(AssumedFieldLists::for_schema(unknown), None);
    }

    let names = |lists, kind| {
        super::base::assumed_fields(lists, kind)
            .expect("field list present")
            .iter()
            .map(|field| (field.name, field.n_elements))
            .collect::<Vec<_>>()
    };

    assert_eq!(names(AssumedFieldLists::V1012, 12).len(), 15);
    assert_eq!(names(AssumedFieldLists::V1012, 17).len(), 6);
    assert_eq!(names(AssumedFieldLists::V1012, 38).len(), 10);
    assert!(names(AssumedFieldLists::V1012, 80).contains(&("legal_owners", 12)));
    assert_eq!(names(AssumedFieldLists::V3000, 38).len(), 11);
    assert_eq!(names(AssumedFieldLists::V4039, 12).len(), 18);
    assert_eq!(names(AssumedFieldLists::V4039, 17).len(), 7);
    assert!(names(AssumedFieldLists::V4039, 30)
        .iter()
        .any(|(name, _)| *name == "tolerance"));
    assert_eq!(names(AssumedFieldLists::V5059, 13).len(), 7);
    assert_eq!(names(AssumedFieldLists::V5059, 14).len(), 11);
    assert_eq!(names(AssumedFieldLists::V5059, 16).len(), 9);
    assert_eq!(names(AssumedFieldLists::V5059, 18).len(), 7);
    assert!(names(AssumedFieldLists::V5059, 12)
        .iter()
        .any(|(name, _)| *name == "boundary_point"));
    let body_5059_types =
        super::base::assumed_fields(AssumedFieldLists::V5059, 12).expect("BODY field list present");
    assert!(body_5059_types
        .iter()
        .any(|field| field.name == "state" && field.data_type == DataType::Integer));
    assert!(body_5059_types
        .iter()
        .any(|field| field.name == "body_type" && field.data_type == DataType::Integer));

    let fin_10004 = names(AssumedFieldLists::V10004, 17);
    assert_eq!(fin_10004.len(), 9);
    assert!(!fin_10004
        .iter()
        .any(|(name, _)| *name == "attributes_features"));
    assert_eq!(fin_10004[0].0, "loop");
    assert_eq!(fin_10004[8].0, "sense");

    let attrib_10004 = names(AssumedFieldLists::V10004, 80);
    assert!(attrib_10004.contains(&("legal_owners", 13)));

    let body_9008 = names(AssumedFieldLists::V9008, 12);
    assert_eq!(body_9008.len(), 22);
    assert!(body_9008.iter().any(|(name, _)| *name == "owner"));
    assert!(!body_9008.iter().any(|(name, _)| *name == "nom_geom_state"));

    let body_7007 = names(AssumedFieldLists::V7007, 12);
    assert_eq!(body_7007.len(), 21);
    assert!(!body_7007.iter().any(|(name, _)| *name == "owner"));
    assert!(!body_7007.iter().any(|(name, _)| *name == "nom_geom_state"));

    let list_9003 = names(AssumedFieldLists::V9003, 70);
    assert_eq!(list_9003.len(), 11);
    assert!(!list_9003.iter().any(|(name, _)| *name == "notransmit"));
    assert!(super::base::assumes_any(
        AssumedFieldLists::V9003,
        [70_u16].into_iter()
    ));
    assert!(!super::base::assumes_any(
        AssumedFieldLists::V9008,
        [70_u16].into_iter()
    ));
}

#[test]
fn schema_30000_is_the_30100_prefix_and_26105_reorders_that_list() {
    use super::AssumedFieldLists;

    let names = |lists, kind| {
        super::base::assumed_fields(lists, kind)
            .unwrap()
            .iter()
            .map(|field| field.name)
            .collect::<Vec<_>>()
    };
    for kind in [10_u16, 12, 101] {
        let newer = names(AssumedFieldLists::V30100, kind);
        let older = names(AssumedFieldLists::V30000, kind);
        assert_eq!(older.as_slice(), &newer[..newer.len() - 1]);
        assert_eq!(*newer.last().unwrap(), "mesh_offset_data");
    }

    let body = names(AssumedFieldLists::V26105, 12);
    assert_eq!(body.len(), 30);
    assert_eq!(body[5], "point");
    assert_eq!(body[6], "key");
    assert_eq!(body[22], "vertex");
    assert_eq!(body[23], "boundary_mesh");
    assert_eq!(body[29], "lowest_node_id");
    assert!(!body.contains(&"polyline"));
    assert!(!body.contains(&"mesh_offset_data"));

    let world = names(AssumedFieldLists::V26105, 101);
    assert_eq!(world.len(), 16);
    assert_eq!(world[6], "point");
    assert_eq!(world[7], "alive");
    assert_eq!(world[11], "current_id");
    assert_eq!(world[12], "mesh");
    assert_eq!(world[15], "schema_embedding_map");
    assert!(!world.contains(&"polyline"));
}
