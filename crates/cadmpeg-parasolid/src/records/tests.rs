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
    for unknown in [500_u32, 2000, 6000, 9999, 18007] {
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
    let attrib_5059 = names(AssumedFieldLists::V5059, 80);
    assert_eq!(attrib_5059[1].0, "type_id");
    assert_eq!(attrib_5059[2].0, "identifier");
    assert!(attrib_5059.contains(&("legal_owners", 12)));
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

#[test]
fn schema_35001_adds_body_lattice_pointers_region_slot_and_16_owner_flags() {
    use super::{node_type, AssumedFieldLists, PrimaryRead, PrimaryRecords, NULL_XMT};
    use crate::pointer;

    assert_eq!(
        AssumedFieldLists::for_schema(34001),
        Some(AssumedFieldLists::V35001)
    );
    assert_eq!(
        AssumedFieldLists::for_schema(35001),
        Some(AssumedFieldLists::V35001)
    );
    assert_eq!(AssumedFieldLists::V35001.base(), BaseVersion::V13006);
    let body = super::base::assumed_fields(AssumedFieldLists::V35001, 12).unwrap();
    assert_eq!(body.len(), 36);
    assert_eq!(body[3].name, "lattice");
    assert_eq!(body[20].name, "boundary_lattice");
    let region = super::base::assumed_fields(AssumedFieldLists::V35001, 19).unwrap();
    assert_eq!(region.len(), 9);
    assert_eq!(region[7].name, "type");
    assert_eq!(region[8].name, "owner");
    let attrib_def = super::base::assumed_fields(AssumedFieldLists::V35001, 80).unwrap();
    assert_eq!(attrib_def[5].name, "legal_owners");
    assert_eq!(attrib_def[5].n_elements, 16);

    // Frame a minimal direct schema-35001 stream carrying REGION (9 fields)
    // and ATTRIB_DEF (16 legal_owners flags).
    let push_ptr = |buf: &mut Vec<u8>, idx: u32| {
        pointer::write(buf, idx).expect("pointer");
    };
    let mut raw = Vec::new();
    let desc = b": TRANSMIT FILE v35";
    let schema = b"SCH_3500000_35001";
    raw.extend_from_slice(b"PS");
    raw.extend_from_slice(&u32::try_from(desc.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(desc);
    raw.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(schema);
    raw.extend_from_slice(&0_u32.to_be_bytes());

    // REGION xmt=2 (node_id=1, 5 pointers, extra pointer, type='V', owner=null)
    raw.extend_from_slice(&node_type::REGION.to_be_bytes());
    push_ptr(&mut raw, 2);
    raw.extend_from_slice(&1_u32.to_be_bytes());
    for _ in 0..6 {
        push_ptr(&mut raw, NULL_XMT);
    }
    raw.push(b'V');
    push_ptr(&mut raw, NULL_XMT);

    // ATTRIB_DEF xmt=3 (1 field, 16 legal_owners flags)
    raw.extend_from_slice(&node_type::ATTRIB_DEF.to_be_bytes());
    raw.extend_from_slice(&1_u32.to_be_bytes());
    push_ptr(&mut raw, 3);
    push_ptr(&mut raw, NULL_XMT); // next
    push_ptr(&mut raw, NULL_XMT); // identifier
    raw.extend_from_slice(&8001_u32.to_be_bytes());
    raw.extend_from_slice(&[0; 8]); // actions
    push_ptr(&mut raw, NULL_XMT); // field_names
    raw.extend_from_slice(&[0; 16]); // legal_owners
    raw.push(2); // fields[0]

    raw.extend_from_slice(&node_type::TERMINATOR.to_be_bytes());
    push_ptr(&mut raw, NULL_XMT);

    let PrimaryRead::Framed(parsed) = PrimaryRecords::read_source(&raw).unwrap() else {
        panic!("schema 35001 stream frames");
    };
    assert!(parsed.is_terminated());
    assert_eq!(parsed.records().len(), 2);
    let region_node = parsed
        .nodes()
        .find(|node| node.kind() == node_type::REGION)
        .unwrap();
    assert_eq!(region_node.char("type"), Some(b'V'));
    let def_node = parsed
        .nodes()
        .find(|node| node.kind() == node_type::ATTRIB_DEF)
        .unwrap();
    assert_eq!(def_node.logicals("legal_owners").unwrap().len(), 16);
}

#[test]
fn schema_12006_and_19008_frame_their_differing_records() {
    use super::{node_type, AssumedFieldLists, PrimaryRead, PrimaryRecords, NULL_XMT};
    use crate::pointer;

    assert_eq!(
        AssumedFieldLists::for_schema(12006),
        Some(AssumedFieldLists::V12006)
    );
    assert_eq!(AssumedFieldLists::V12006.base(), BaseVersion::V11004);
    assert!(super::base::assumes_any(
        AssumedFieldLists::V12006,
        [node_type::CURVE_DATA].into_iter()
    ));
    let curve_data_12006 = super::base::assumed_fields(AssumedFieldLists::V12006, 135).unwrap();
    assert_eq!(curve_data_12006.len(), 2);
    assert_eq!(curve_data_12006[0].name, "self_int");
    assert_eq!(curve_data_12006[1].name, "analytic_form");
    let attrib_12006 = super::base::assumed_fields(AssumedFieldLists::V12006, 80).unwrap();
    assert_eq!(attrib_12006[4].name, "legal_owners");
    assert_eq!(attrib_12006[4].n_elements, 14);

    assert_eq!(
        AssumedFieldLists::for_schema(19008),
        Some(AssumedFieldLists::V19008)
    );
    assert_eq!(AssumedFieldLists::V19008.base(), BaseVersion::V13006);
    assert!(super::base::assumes_any(
        AssumedFieldLists::V19008,
        [node_type::BODY].into_iter()
    ));
    let body_19008 = super::base::assumed_fields(AssumedFieldLists::V19008, 12).unwrap();
    assert_eq!(body_19008.len(), 27);
    assert_eq!(body_19008[23].name, "index_map_offset");
    assert_eq!(body_19008[23].data_type, DataType::Integer);
    assert_eq!(body_19008[26].name, "schema_embedding_map");
    let list_19008 = super::base::assumed_fields(AssumedFieldLists::V19008, 70).unwrap();
    assert_eq!(list_19008[1].name, "list_type");
    assert_eq!(list_19008[2].name, "notransmit");

    // Frame a minimal direct schema-12006 stream carrying CURVE_DATA (135)
    // with the trailing analytic_form pointer.
    let mut raw = Vec::new();
    let desc = b": TRANSMIT FILE v12";
    let schema = b"SCH_1200000_12006";
    raw.extend_from_slice(b"PS");
    raw.extend_from_slice(&u32::try_from(desc.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(desc);
    raw.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(schema);
    raw.extend_from_slice(&0_u32.to_be_bytes());

    raw.extend_from_slice(&node_type::CURVE_DATA.to_be_bytes());
    pointer::write(&mut raw, 2).expect("pointer");
    raw.push(1); // self_int
    pointer::write(&mut raw, NULL_XMT).expect("analytic_form");
    raw.extend_from_slice(&node_type::TERMINATOR.to_be_bytes());
    pointer::write(&mut raw, NULL_XMT).expect("terminator");

    let PrimaryRead::Framed(parsed) = PrimaryRecords::read_source(&raw).unwrap() else {
        panic!("schema 12006 stream frames");
    };
    assert!(parsed.is_terminated());
    let data_node = parsed
        .nodes()
        .find(|node| node.kind() == node_type::CURVE_DATA)
        .unwrap();
    assert_eq!(data_node.byte("self_int"), Some(1));
    assert_eq!(data_node.pointer("analytic_form"), Some(NULL_XMT));

    // Frame a minimal direct schema-19008 stream carrying BODY (27 fields).
    let mut raw = Vec::new();
    let desc = b": TRANSMIT FILE v19";
    let schema = b"SCH_1900000_19008";
    raw.extend_from_slice(b"PS");
    raw.extend_from_slice(&u32::try_from(desc.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(desc);
    raw.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(schema);
    raw.extend_from_slice(&0_u32.to_be_bytes());

    raw.extend_from_slice(&node_type::BODY.to_be_bytes());
    pointer::write(&mut raw, 2).expect("pointer");
    raw.extend_from_slice(&10_u32.to_be_bytes()); // highest_node_id
    for _ in 0..6 {
        pointer::write(&mut raw, NULL_XMT).expect("pointer");
    }
    raw.extend_from_slice(&1000.0_f64.to_be_bytes()); // res_size
    raw.extend_from_slice(&1e-8_f64.to_be_bytes()); // res_linear
    for _ in 0..3 {
        pointer::write(&mut raw, NULL_XMT).expect("pointer");
    }
    raw.push(1); // state
    pointer::write(&mut raw, NULL_XMT).expect("owner");
    raw.push(1); // body_type
    raw.push(1); // nom_geom_state
    for _ in 0..7 {
        pointer::write(&mut raw, NULL_XMT).expect("pointer");
    }
    raw.extend_from_slice(&0_u32.to_be_bytes()); // index_map_offset
    for _ in 0..3 {
        pointer::write(&mut raw, NULL_XMT).expect("pointer");
    }
    raw.extend_from_slice(&node_type::TERMINATOR.to_be_bytes());
    pointer::write(&mut raw, NULL_XMT).expect("terminator");

    let PrimaryRead::Framed(parsed) = PrimaryRecords::read_source(&raw).unwrap() else {
        panic!("schema 19008 stream frames");
    };
    assert!(parsed.is_terminated());
    let body_node = parsed
        .nodes()
        .find(|node| node.kind() == node_type::BODY)
        .unwrap();
    assert_eq!(body_node.integer("index_map_offset"), Some(0));
    assert_eq!(body_node.real("res_linear"), Some(1e-8));
}

#[test]
fn normalize_pre11004_rewrites_schema_1012_line_fin_and_plane_to_base_11004() {
    use super::normalize::normalize_pre11004;
    use super::{node_type, PrimaryRead, PrimaryRecords, NULL_XMT};
    use crate::pointer;

    let mut raw = Vec::new();
    let desc = b": TRANSMIT FILE test";
    let schema = b"SCH_210_1012";
    raw.extend_from_slice(b"PS");
    raw.extend_from_slice(&u32::try_from(desc.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(desc);
    raw.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(schema);
    raw.extend_from_slice(&0_u32.to_be_bytes());

    let push_ptr = |buf: &mut Vec<u8>, idx: u32| {
        pointer::write(buf, idx).expect("pointer");
    };
    let push_vec = |buf: &mut Vec<u8>, v: [f64; 3]| {
        for c in v {
            buf.extend_from_slice(&c.to_be_bytes());
        }
    };

    // POINT xmt=2 (0, 0, 0)
    raw.extend_from_slice(&node_type::POINT.to_be_bytes());
    push_ptr(&mut raw, 2);
    raw.extend_from_slice(&1_u32.to_be_bytes());
    for _ in 0..4 {
        push_ptr(&mut raw, NULL_XMT);
    }
    push_vec(&mut raw, [0.0, 0.0, 0.0]);

    // POINT xmt=3 (1, 0, 0)
    raw.extend_from_slice(&node_type::POINT.to_be_bytes());
    push_ptr(&mut raw, 3);
    raw.extend_from_slice(&2_u32.to_be_bytes());
    for _ in 0..4 {
        push_ptr(&mut raw, NULL_XMT);
    }
    push_vec(&mut raw, [1.0, 0.0, 0.0]);

    // VERTEX xmt=4 -> point 2
    raw.extend_from_slice(&node_type::VERTEX.to_be_bytes());
    push_ptr(&mut raw, 4);
    raw.extend_from_slice(&3_u32.to_be_bytes());
    for _ in 0..4 {
        push_ptr(&mut raw, NULL_XMT);
    }
    push_ptr(&mut raw, 2);

    // VERTEX xmt=5 -> point 3
    raw.extend_from_slice(&node_type::VERTEX.to_be_bytes());
    push_ptr(&mut raw, 5);
    raw.extend_from_slice(&4_u32.to_be_bytes());
    for _ in 0..4 {
        push_ptr(&mut raw, NULL_XMT);
    }
    push_ptr(&mut raw, 3);

    // LINE xmt=6 along +X
    raw.extend_from_slice(&node_type::LINE.to_be_bytes());
    push_ptr(&mut raw, 6);
    raw.extend_from_slice(&5_u32.to_be_bytes());
    for _ in 0..5 {
        push_ptr(&mut raw, NULL_XMT);
    }
    raw.push(b'+');
    push_vec(&mut raw, [0.0, 0.0, 0.0]);
    push_vec(&mut raw, [1.0, 0.0, 0.0]);

    // EDGE xmt=7 -> curve 6
    raw.extend_from_slice(&node_type::EDGE.to_be_bytes());
    push_ptr(&mut raw, 7);
    raw.extend_from_slice(&6_u32.to_be_bytes());
    for _ in 0..4 {
        push_ptr(&mut raw, NULL_XMT);
    }
    push_ptr(&mut raw, 6);

    // FIN xmt=8: backward=9 (vertex 4 = (0,0,0)), vertex=5 = (1,0,0), edge=7 -> '+'
    raw.extend_from_slice(&node_type::FIN.to_be_bytes());
    push_ptr(&mut raw, 8);
    push_ptr(&mut raw, NULL_XMT); // loop
    push_ptr(&mut raw, 9); // forward
    push_ptr(&mut raw, 9); // backward
    push_ptr(&mut raw, 5); // vertex (end)
    push_ptr(&mut raw, 9); // other
    push_ptr(&mut raw, 7); // edge

    // FIN xmt=9: backward=8 (vertex 5 = (1,0,0)), vertex=4 = (0,0,0), edge=7 -> '-'
    raw.extend_from_slice(&node_type::FIN.to_be_bytes());
    push_ptr(&mut raw, 9);
    push_ptr(&mut raw, NULL_XMT);
    push_ptr(&mut raw, 8);
    push_ptr(&mut raw, 8);
    push_ptr(&mut raw, 4);
    push_ptr(&mut raw, 8);
    push_ptr(&mut raw, 7);

    // PLANE xmt=10 (no x_axis in 1012)
    raw.extend_from_slice(&node_type::PLANE.to_be_bytes());
    push_ptr(&mut raw, 10);
    raw.extend_from_slice(&7_u32.to_be_bytes());
    for _ in 0..5 {
        push_ptr(&mut raw, NULL_XMT);
    }
    raw.push(b'+');
    push_vec(&mut raw, [0.0, 0.0, 0.0]);
    push_vec(&mut raw, [0.0, 0.0, 1.0]);

    // Terminator
    raw.extend_from_slice(&node_type::TERMINATOR.to_be_bytes());
    push_ptr(&mut raw, NULL_XMT);

    // Also verify a reversed LINE (`sense == '-'`) flips the derived FIN senses.
    let mut rev = raw[..raw.len() - 4].to_vec();
    // Flip LINE (xmt=6) sense byte from '+' to '-' (right before its two vectors).
    let line_pos = rev
        .windows(4)
        .position(|w| w == [0, 30, 0, 6])
        .expect("line marker");
    let sense_idx = line_pos + 4 + 4 + 5 * 2;
    assert_eq!(rev[sense_idx], b'+');
    rev[sense_idx] = b'-';
    rev.extend_from_slice(&node_type::TERMINATOR.to_be_bytes());
    push_ptr(&mut rev, NULL_XMT);

    let PrimaryRead::Framed(primary) = PrimaryRecords::read_source(&raw).unwrap() else {
        panic!("schema 1012 stream frames");
    };
    let normalized = normalize_pre11004(&primary)
        .expect("normalizes")
        .expect("needs normalization");
    assert_eq!(normalized.assumed_fin_senses, 0);

    let PrimaryRead::Framed(rev_primary) = PrimaryRecords::read_source(&rev).unwrap() else {
        panic!("reversed schema 1012 stream frames");
    };
    let rev_normalized = normalize_pre11004(&rev_primary)
        .expect("normalizes reversed")
        .expect("needs normalization");
    assert_eq!(rev_normalized.assumed_fin_senses, 0);
    let PrimaryRead::Framed(rev_reframed) =
        PrimaryRecords::read_source(&rev_normalized.binary).unwrap()
    else {
        panic!("normalized reversed stream frames");
    };
    let rev_fins: Vec<_> = rev_reframed
        .nodes()
        .filter(|node| node.kind() == node_type::FIN)
        .collect();
    assert_eq!(rev_fins[0].char("sense"), Some(b'-'));
    assert_eq!(rev_fins[1].char("sense"), Some(b'+'));

    let PrimaryRead::Framed(reframed) = PrimaryRecords::read_source(&normalized.binary).unwrap()
    else {
        panic!("normalized base-11004 stream frames");
    };
    assert!(reframed.is_terminated());
    assert_eq!(reframed.assumed_schema(), None);
    let fins: Vec<_> = reframed
        .nodes()
        .filter(|node| node.kind() == node_type::FIN)
        .collect();
    assert_eq!(fins.len(), 2);
    assert_eq!(fins[0].char("sense"), Some(b'+'));
    assert_eq!(fins[1].char("sense"), Some(b'-'));
    let plane = reframed
        .nodes()
        .find(|node| node.kind() == node_type::PLANE)
        .expect("plane present");
    let x_axis = plane.vector("x_axis").expect("synthesized x_axis");
    let normal = plane.vector("normal").expect("normal");
    let dot = x_axis[0] * normal[0] + x_axis[1] * normal[1] + x_axis[2] * normal[2];
    assert!(dot.abs() < 1.0e-12);
    let len = (x_axis[0] * x_axis[0] + x_axis[1] * x_axis[1] + x_axis[2] * x_axis[2]).sqrt();
    assert!((len - 1.0).abs() < 1.0e-12);
}

#[test]
fn normalize_pre11004_handles_5059_integer_body_reordered_edge_and_chart_pre() {
    use super::normalize::normalize_pre11004;
    use super::{node_type, PrimaryRead, PrimaryRecords, NULL_XMT};
    use crate::pointer;

    let mut raw = Vec::new();
    let desc = b": TRANSMIT FILE test5059";
    let schema = b"SCH_50000_5059";
    raw.extend_from_slice(b"PS");
    raw.extend_from_slice(&u32::try_from(desc.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(desc);
    raw.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(schema);
    raw.extend_from_slice(&0_u32.to_be_bytes());

    let push_ptr = |buf: &mut Vec<u8>, idx: u32| {
        pointer::write(buf, idx).expect("pointer");
    };

    // BODY xmt=2 (5059: integer state=1, integer body_type=2)
    raw.extend_from_slice(&node_type::BODY.to_be_bytes());
    push_ptr(&mut raw, 2);
    raw.extend_from_slice(&10_u32.to_be_bytes()); // highest_node_id
    for _ in 0..5 {
        push_ptr(&mut raw, NULL_XMT); // attributes_features..point
    }
    raw.extend_from_slice(&1000.0_f64.to_be_bytes()); // res_size
    raw.extend_from_slice(&1e-8_f64.to_be_bytes()); // res_linear
    push_ptr(&mut raw, NULL_XMT); // key
    raw.extend_from_slice(&1_u32.to_be_bytes()); // state (int)
    for _ in 0..3 {
        push_ptr(&mut raw, NULL_XMT); // ref_instance, next, previous
    }
    raw.extend_from_slice(&2_u32.to_be_bytes()); // body_type (int)
    for _ in 0..4 {
        push_ptr(&mut raw, NULL_XMT); // shell, boundary_{surface,curve,point}
    }

    // EDGE xmt=3 (5059: tolerance after curve)
    raw.extend_from_slice(&node_type::EDGE.to_be_bytes());
    push_ptr(&mut raw, 3);
    raw.extend_from_slice(&11_u32.to_be_bytes()); // node_id
    for _ in 0..5 {
        push_ptr(&mut raw, NULL_XMT); // attributes_features, halfedge, prev, next, curve
    }
    raw.extend_from_slice(&1e-6_f64.to_be_bytes()); // tolerance
    push_ptr(&mut raw, NULL_XMT); // next_on_curve
    push_ptr(&mut raw, NULL_XMT); // previous_on_curve

    // CHART xmt=4 (pre-7007: no base_scale, 1 Hvec)
    raw.extend_from_slice(&node_type::CHART.to_be_bytes());
    raw.extend_from_slice(&1_u32.to_be_bytes()); // variable count
    push_ptr(&mut raw, 4);
    raw.extend_from_slice(&0.0_f64.to_be_bytes()); // base_parameter
    raw.extend_from_slice(&1_u32.to_be_bytes()); // chart_count
    raw.extend_from_slice(&1e-5_f64.to_be_bytes()); // chordal_error
    raw.extend_from_slice(&1e-2_f64.to_be_bytes()); // angular_error
    raw.extend_from_slice(&0.0_f64.to_be_bytes()); // parameter_error[0]
    raw.extend_from_slice(&0.0_f64.to_be_bytes()); // parameter_error[1]
    for _ in 0..3 {
        raw.extend_from_slice(&0.0_f64.to_be_bytes()); // hvec[0]
    }

    // ATTRIB_DEF xmt=5 (5059: type_id before identifier, 12 legal_owners flags)
    raw.extend_from_slice(&node_type::ATTRIB_DEF.to_be_bytes());
    raw.extend_from_slice(&1_u32.to_be_bytes()); // variable count (1 field)
    push_ptr(&mut raw, 5);
    push_ptr(&mut raw, NULL_XMT); // next
    raw.extend_from_slice(&8001_u32.to_be_bytes()); // type_id
    push_ptr(&mut raw, NULL_XMT); // identifier
    raw.extend_from_slice(&[0; 8]); // actions
    raw.extend_from_slice(&[1; 12]); // legal_owners (12 flags)
    raw.push(2); // fields[0]

    // Terminator
    raw.extend_from_slice(&node_type::TERMINATOR.to_be_bytes());
    push_ptr(&mut raw, NULL_XMT);

    let PrimaryRead::Framed(primary) = PrimaryRecords::read_source(&raw).unwrap() else {
        panic!("schema 5059 stream frames");
    };
    let normalized = normalize_pre11004(&primary)
        .expect("normalizes")
        .expect("needs normalization");
    let PrimaryRead::Framed(reframed) = PrimaryRecords::read_source(&normalized.binary).unwrap()
    else {
        panic!("normalized base-11004 stream frames");
    };
    assert!(reframed.is_terminated());
    let body = reframed
        .nodes()
        .find(|node| node.kind() == node_type::BODY)
        .unwrap();
    assert_eq!(body.byte("state"), Some(1));
    assert_eq!(body.byte("body_type"), Some(2));
    assert_eq!(body.byte("nom_geom_state"), Some(0));
    let edge = reframed
        .nodes()
        .find(|node| node.kind() == node_type::EDGE)
        .unwrap();
    assert_eq!(edge.real("tolerance"), Some(1e-6));
    let chart = reframed
        .nodes()
        .find(|node| node.kind() == node_type::CHART)
        .unwrap();
    assert_eq!(chart.real("base_scale"), Some(1.0));
    let attrib_def = reframed
        .nodes()
        .find(|node| node.kind() == node_type::ATTRIB_DEF)
        .unwrap();
    assert_eq!(attrib_def.integer("type_id"), Some(8001));
    assert_eq!(attrib_def.logicals("legal_owners").unwrap().len(), 14);
}

#[test]
fn normalize_pre11004_synthesizes_regions_and_moves_face_shell_edge_vertex_to_body() {
    use super::normalize::normalize_pre11004;
    use super::{node_type, PrimaryRead, PrimaryRecords, NULL_XMT};
    use crate::pointer;

    let mut raw = Vec::new();
    let desc = b": TRANSMIT FILE test_regions";
    let schema = b"SCH_50000_5059";
    raw.extend_from_slice(b"PS");
    raw.extend_from_slice(&u32::try_from(desc.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(desc);
    raw.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(schema);
    raw.extend_from_slice(&0_u32.to_be_bytes());

    let push_ptr = |buf: &mut Vec<u8>, idx: u32| {
        pointer::write(buf, idx).expect("pointer");
    };

    // BODY xmt=2 (5059: solid body_type=1, shell=3)
    raw.extend_from_slice(&node_type::BODY.to_be_bytes());
    push_ptr(&mut raw, 2);
    raw.extend_from_slice(&10_u32.to_be_bytes()); // highest_node_id
    for _ in 0..5 {
        push_ptr(&mut raw, NULL_XMT);
    }
    raw.extend_from_slice(&1000.0_f64.to_be_bytes());
    raw.extend_from_slice(&1e-8_f64.to_be_bytes());
    push_ptr(&mut raw, NULL_XMT); // key
    raw.extend_from_slice(&1_u32.to_be_bytes()); // state (int)
    for _ in 0..3 {
        push_ptr(&mut raw, NULL_XMT);
    }
    raw.extend_from_slice(&1_u32.to_be_bytes()); // body_type (solid)
    push_ptr(&mut raw, 3); // shell
    for _ in 0..3 {
        push_ptr(&mut raw, NULL_XMT); // boundary_{surface,curve,point}
    }

    // SHELL xmt=3 (5059: body=2, face=4, edge=5, vertex=6)
    raw.extend_from_slice(&node_type::SHELL.to_be_bytes());
    push_ptr(&mut raw, 3);
    raw.extend_from_slice(&11_u32.to_be_bytes()); // node_id
    push_ptr(&mut raw, NULL_XMT); // attributes_features
    push_ptr(&mut raw, 2); // body
    push_ptr(&mut raw, NULL_XMT); // next
    push_ptr(&mut raw, 4); // face
    push_ptr(&mut raw, 5); // edge
    push_ptr(&mut raw, 6); // vertex

    // Terminator
    raw.extend_from_slice(&node_type::TERMINATOR.to_be_bytes());
    push_ptr(&mut raw, NULL_XMT);

    let PrimaryRead::Framed(primary) = PrimaryRecords::read_source(&raw).unwrap() else {
        panic!("schema 5059 stream frames");
    };
    let normalized = normalize_pre11004(&primary)
        .expect("normalizes")
        .expect("needs normalization");
    let PrimaryRead::Framed(reframed) = PrimaryRecords::read_source(&normalized.binary).unwrap()
    else {
        panic!("normalized stream frames");
    };
    assert!(reframed.is_terminated());

    let body = reframed
        .nodes()
        .find(|node| node.kind() == node_type::BODY)
        .unwrap();
    let region = reframed
        .nodes()
        .find(|node| node.kind() == node_type::REGION)
        .unwrap();
    let shell = reframed
        .nodes()
        .find(|node| node.kind() == node_type::SHELL)
        .unwrap();

    assert_eq!(body.pointer("region"), Some(region.index()));
    assert_eq!(body.pointer("edge"), Some(5));
    assert_eq!(body.pointer("vertex"), Some(6));
    assert_eq!(shell.pointer("region"), Some(region.index()));
    assert_eq!(shell.pointer("edge"), Some(NULL_XMT));
    assert_eq!(shell.pointer("vertex"), Some(NULL_XMT));
    assert_eq!(region.pointer("body"), Some(2));
    assert_eq!(region.pointer("shell"), Some(3));
    assert_eq!(region.char("type"), Some(b'S'));
}

#[test]
fn normalize_pre11004_synthesizes_att_def_id_for_system_name_type_8017_only() {
    use super::normalize::normalize_pre11004;
    use super::{node_type, DataType, PrimaryRead, PrimaryRecords, NULL_XMT};
    use crate::pointer;

    let build_stream = |type_id: u32| {
        let mut raw = Vec::new();
        let desc = b": TRANSMIT FILE test_attrib_def_1012";
        let schema = b"SCH_210_1012";
        raw.extend_from_slice(b"PS");
        raw.extend_from_slice(&u32::try_from(desc.len()).unwrap().to_be_bytes());
        raw.extend_from_slice(desc);
        raw.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
        raw.extend_from_slice(schema);
        raw.extend_from_slice(&0_u32.to_be_bytes());
        raw.extend_from_slice(&node_type::ATTRIB_DEF.to_be_bytes());
        raw.extend_from_slice(&1_u32.to_be_bytes()); // 1 field
        pointer::write(&mut raw, 6).expect("pointer");
        raw.extend_from_slice(&10_u32.to_be_bytes()); // node_id
        raw.extend_from_slice(&type_id.to_be_bytes());
        raw.extend_from_slice(&[0; 8]); // actions
        raw.extend_from_slice(&[1; 12]); // legal_owners (schema 1012)
        raw.push(3); // Character field code
        raw.extend_from_slice(&node_type::TERMINATOR.to_be_bytes());
        pointer::write(&mut raw, NULL_XMT).expect("pointer");
        raw
    };

    let raw = build_stream(8017);
    let PrimaryRead::Framed(primary) = PrimaryRecords::read_source(&raw).unwrap() else {
        panic!("schema 1012 stream frames");
    };
    let normalized = normalize_pre11004(&primary)
        .expect("normalizes")
        .expect("needs normalization");
    let PrimaryRead::Framed(reframed) = PrimaryRecords::read_source(&normalized.binary).unwrap()
    else {
        panic!("normalized stream frames");
    };
    let def = reframed
        .nodes()
        .find(|node| node.kind() == node_type::ATTRIB_DEF)
        .unwrap();
    let id = reframed
        .nodes()
        .find(|node| node.kind() == node_type::ATT_DEF_ID)
        .unwrap();
    assert_eq!(def.pointer("identifier"), Some(id.index()));
    let name_range = id.variable_range("string", DataType::Char).unwrap();
    assert_eq!(&normalized.binary[name_range], b"SDL/TYSA_NAME");

    let other = build_stream(8099);
    let PrimaryRead::Framed(primary) = PrimaryRecords::read_source(&other).unwrap() else {
        panic!("schema 1012 stream frames");
    };
    let normalized = normalize_pre11004(&primary)
        .expect("normalizes")
        .expect("needs normalization");
    let PrimaryRead::Framed(reframed) = PrimaryRecords::read_source(&normalized.binary).unwrap()
    else {
        panic!("normalized stream frames");
    };
    let def = reframed
        .nodes()
        .find(|node| node.kind() == node_type::ATTRIB_DEF)
        .unwrap();
    assert_eq!(def.pointer("identifier"), Some(NULL_XMT));
    assert!(reframed
        .nodes()
        .all(|node| node.kind() != node_type::ATT_DEF_ID));
}

#[test]
fn normalize_pre11004_rewrites_legacy_type_69_bspline_to_b_surface() {
    use super::normalize::normalize_pre11004;
    use super::{node_type, PrimaryRead, PrimaryRecords, NULL_XMT};
    use crate::pointer;

    let mut raw = Vec::new();
    let desc = b": TRANSMIT FILE test_legacy_69_bspline";
    let schema = b"SCH_401021_4039";
    raw.extend_from_slice(b"PS");
    raw.extend_from_slice(&u32::try_from(desc.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(desc);
    raw.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(schema);
    raw.extend_from_slice(&0_u32.to_be_bytes());

    // Node 69 (xmt = 2): bspline -> 3, bezier -> NULL_XMT.
    raw.extend_from_slice(&69_u16.to_be_bytes());
    pointer::write(&mut raw, 2).unwrap();
    raw.extend_from_slice(&10_u32.to_be_bytes()); // node_id
    for p in [NULL_XMT, NULL_XMT, NULL_XMT, NULL_XMT, NULL_XMT] {
        pointer::write(&mut raw, p).unwrap();
    }
    raw.push(b'-'); // sense preserved
    pointer::write(&mut raw, NULL_XMT).unwrap(); // bezier
    pointer::write(&mut raw, 3).unwrap(); // bspline -> 66

    // Node 66 (xmt = 3): col_count = 2 (u), row_count = 2 (v), u_order = 2, v_order = 2, dim = 3.
    raw.extend_from_slice(&66_u16.to_be_bytes());
    pointer::write(&mut raw, 3).unwrap();
    pointer::write(&mut raw, 4).unwrap(); // row_knots (along u, len 4)
    pointer::write(&mut raw, 5).unwrap(); // col_knots (along v, len 4)
    raw.extend_from_slice(&3_u16.to_be_bytes()); // vertex_dimension
    raw.extend_from_slice(&2_u32.to_be_bytes()); // col_count (n_u)
    raw.extend_from_slice(&2_u32.to_be_bytes()); // row_count (n_v)
    raw.extend_from_slice(&2_u16.to_be_bytes()); // u_order
    raw.extend_from_slice(&2_u16.to_be_bytes()); // v_order
    pointer::write(&mut raw, 6).unwrap(); // bspline_vertices

    // Node 44 (xmt = 4): row_knots (u) = [0, 0, 2, 2], periodic = false.
    raw.extend_from_slice(&44_u16.to_be_bytes());
    raw.extend_from_slice(&4_u32.to_be_bytes());
    pointer::write(&mut raw, 4).unwrap();
    raw.push(0); // periodic
    raw.extend_from_slice(&4_u32.to_be_bytes()); // knot_count
    for k in [0.0_f64, 0.0, 2.0, 2.0] {
        raw.extend_from_slice(&k.to_be_bytes());
    }

    // Node 44 (xmt = 5): col_knots (v) = [0, 0, 3, 3], periodic = true.
    raw.extend_from_slice(&44_u16.to_be_bytes());
    raw.extend_from_slice(&4_u32.to_be_bytes());
    pointer::write(&mut raw, 5).unwrap();
    raw.push(1); // periodic
    raw.extend_from_slice(&4_u32.to_be_bytes()); // knot_count
    for k in [0.0_f64, 0.0, 3.0, 3.0] {
        raw.extend_from_slice(&k.to_be_bytes());
    }

    // Node 45 (xmt = 6): v-major vertices: (u=0,v=0), (u=1,v=0), (u=0,v=1), (u=1,v=1).
    let v_major = [
        0.0_f64, 0.0, 0.0, // (0,0)
        1.0, 0.0, 0.0, // (1,0)
        0.0, 2.0, 0.0, // (0,1)
        1.0, 2.0, 0.0, // (1,1)
    ];
    raw.extend_from_slice(&45_u16.to_be_bytes());
    raw.extend_from_slice(&u32::try_from(v_major.len()).unwrap().to_be_bytes());
    pointer::write(&mut raw, 6).unwrap();
    for v in v_major {
        raw.extend_from_slice(&v.to_be_bytes());
    }

    raw.extend_from_slice(&node_type::TERMINATOR.to_be_bytes());
    pointer::write(&mut raw, NULL_XMT).unwrap();

    let PrimaryRead::Framed(primary) = PrimaryRecords::read_source(&raw).unwrap() else {
        panic!("schema 4039 stream frames");
    };
    let normalized = normalize_pre11004(&primary)
        .expect("normalizes")
        .expect("needs normalization");
    let PrimaryRead::Framed(reframed) = PrimaryRecords::read_source(&normalized.binary).unwrap()
    else {
        panic!("normalized stream frames");
    };
    let bsurf = reframed
        .nodes()
        .find(|n| n.kind() == node_type::B_SURFACE && n.index() == 2)
        .expect("rewritten B_SURFACE preserves xmt");
    assert_eq!(bsurf.char("sense"), Some(b'-'));
    assert_eq!(bsurf.pointer("data"), Some(NULL_XMT));
    let nurbs_xmt = bsurf.pointer("nurbs").unwrap();
    let nurbs = reframed
        .nodes()
        .find(|n| n.kind() == node_type::NURBS_SURF && n.index() == nurbs_xmt)
        .expect("synthesized NURBS_SURF");
    assert_eq!(nurbs.logical("u_periodic"), Some(false));
    assert_eq!(nurbs.logical("v_periodic"), Some(true));
    assert_eq!(nurbs.short("u_degree"), Some(1));
    assert_eq!(nurbs.short("v_degree"), Some(1));
    assert_eq!(nurbs.integer("n_u_knots"), Some(2));
    assert_eq!(nurbs.integer("n_v_knots"), Some(2));
    let verts_xmt = nurbs.pointer("bspline_vertices").unwrap();
    let verts = reframed
        .nodes()
        .find(|n| n.kind() == node_type::BSPLINE_VERTICES && n.index() == verts_xmt)
        .expect("synthesized BSPLINE_VERTICES")
        .reals("vertices")
        .unwrap();
    // u-major: (0,0), (0,1), (1,0), (1,1).
    assert_eq!(
        verts,
        vec![0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 0.0, 1.0, 2.0, 0.0]
    );
    let u_knots = reframed
        .nodes()
        .find(|n| n.kind() == node_type::KNOT_SET && n.index() == nurbs.pointer("u_knots").unwrap())
        .unwrap()
        .reals("knots")
        .unwrap();
    let v_knots = reframed
        .nodes()
        .find(|n| n.kind() == node_type::KNOT_SET && n.index() == nurbs.pointer("v_knots").unwrap())
        .unwrap()
        .reals("knots")
        .unwrap();
    assert_eq!(u_knots, vec![0.0, 2.0]);
    assert_eq!(v_knots, vec![0.0, 3.0]);
}

#[test]
fn normalize_pre11004_rewrites_legacy_type_61_bezier_and_split_patch_to_b_surface() {
    use super::normalize::normalize_pre11004;
    use super::{node_type, PrimaryRead, PrimaryRecords, NULL_XMT};
    use crate::pointer;

    let write_header_fields = |buf: &mut Vec<u8>, sense: u8| {
        buf.extend_from_slice(&0_u32.to_be_bytes());
        for p in [NULL_XMT, NULL_XMT, NULL_XMT, NULL_XMT, NULL_XMT] {
            pointer::write(buf, p).unwrap();
        }
        buf.push(sense);
    };
    let write_64 = |buf: &mut Vec<u8>, xmt: u32, verts: &[f64]| {
        buf.extend_from_slice(&64_u16.to_be_bytes());
        buf.extend_from_slice(&u32::try_from(verts.len()).unwrap().to_be_bytes());
        pointer::write(buf, xmt).unwrap();
        buf.extend_from_slice(&1.0_f64.to_be_bytes()); // u_length
        buf.extend_from_slice(&1.0_f64.to_be_bytes()); // v_length
        for &v in verts {
            buf.extend_from_slice(&v.to_be_bytes());
        }
    };

    let mut raw = Vec::new();
    let desc = b": TRANSMIT FILE test_legacy_61";
    let schema = b"SCH_301017_3000";
    raw.extend_from_slice(b"PS");
    raw.extend_from_slice(&u32::try_from(desc.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(desc);
    raw.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    raw.extend_from_slice(schema);
    raw.extend_from_slice(&0_u32.to_be_bytes());

    // Type 61 (xmt = 2): col = 0, row = 0 -> plain 64 patch (xmt = 6).
    raw.extend_from_slice(&61_u16.to_be_bytes());
    pointer::write(&mut raw, 2).unwrap();
    write_header_fields(&mut raw, b'+');
    raw.extend_from_slice(&0_u32.to_be_bytes());
    raw.extend_from_slice(&0_u32.to_be_bytes());
    pointer::write(&mut raw, 4).unwrap();

    // Type 61 (xmt = 3): col = 1, row = 0 -> split 105 patch (xmt = 7) with matching seam.
    raw.extend_from_slice(&61_u16.to_be_bytes());
    pointer::write(&mut raw, 3).unwrap();
    write_header_fields(&mut raw, b'+');
    raw.extend_from_slice(&1_u32.to_be_bytes());
    raw.extend_from_slice(&0_u32.to_be_bytes());
    pointer::write(&mut raw, 4).unwrap();

    // Type 61 (xmt = 11): col = 2, row = 0 -> split 105 patch (xmt = 10) with mismatched seam.
    raw.extend_from_slice(&61_u16.to_be_bytes());
    pointer::write(&mut raw, 11).unwrap();
    write_header_fields(&mut raw, b'+');
    raw.extend_from_slice(&2_u32.to_be_bytes());
    raw.extend_from_slice(&0_u32.to_be_bytes());
    pointer::write(&mut raw, 4).unwrap();

    // Type 69 (xmt = 4): bezier -> 104 (xmt = 5), bspline -> NULL_XMT.
    raw.extend_from_slice(&69_u16.to_be_bytes());
    pointer::write(&mut raw, 4).unwrap();
    write_header_fields(&mut raw, b'+');
    pointer::write(&mut raw, 5).unwrap();
    pointer::write(&mut raw, NULL_XMT).unwrap();

    // Type 104 (xmt = 5): 3x1 grid of (u_order=2, v_order=2, dim=3) patches [6, 7, 10].
    raw.extend_from_slice(&104_u16.to_be_bytes());
    raw.extend_from_slice(&3_u32.to_be_bytes());
    pointer::write(&mut raw, 5).unwrap();
    raw.extend_from_slice(&3_u16.to_be_bytes()); // vertex_dimension
    raw.extend_from_slice(&3_u32.to_be_bytes()); // col_count
    raw.extend_from_slice(&1_u32.to_be_bytes()); // row_count
    raw.extend_from_slice(&2_u16.to_be_bytes()); // u_order
    raw.extend_from_slice(&2_u16.to_be_bytes()); // v_order
    raw.push(b'V');
    for p in [6_u32, 7, 10] {
        pointer::write(&mut raw, p).unwrap();
    }

    // Patch 64 (xmt = 6) and halves 8, 9 for matching U-split 105 (xmt = 7).
    write_64(
        &mut raw,
        6,
        &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0],
    );
    write_64(
        &mut raw,
        8,
        &[1.0, 0.0, 0.0, 2.0, 0.0, 0.0, 1.0, 1.0, 0.0, 2.0, 1.0, 0.0],
    );
    write_64(
        &mut raw,
        9,
        &[2.0, 0.0, 0.0, 4.0, 0.0, 0.0, 2.0, 1.0, 0.0, 4.0, 1.0, 0.0],
    );
    // Mismatched half 12 for 105 (xmt = 10).
    write_64(
        &mut raw,
        12,
        &[9.0, 0.0, 0.0, 4.0, 0.0, 0.0, 9.0, 1.0, 0.0, 4.0, 1.0, 0.0],
    );

    // Matching split 105 (xmt = 7)
    raw.extend_from_slice(&105_u16.to_be_bytes());
    pointer::write(&mut raw, 7).unwrap();
    raw.extend_from_slice(&0.4_f64.to_be_bytes());
    raw.push(b'U');
    pointer::write(&mut raw, 8).unwrap();
    pointer::write(&mut raw, 9).unwrap();
    raw.extend_from_slice(&3.0_f64.to_be_bytes());
    raw.extend_from_slice(&1.0_f64.to_be_bytes());

    // Mismatched split 105 (xmt = 10)
    raw.extend_from_slice(&105_u16.to_be_bytes());
    pointer::write(&mut raw, 10).unwrap();
    raw.extend_from_slice(&0.4_f64.to_be_bytes());
    raw.push(b'U');
    pointer::write(&mut raw, 8).unwrap();
    pointer::write(&mut raw, 12).unwrap();
    raw.extend_from_slice(&3.0_f64.to_be_bytes());
    raw.extend_from_slice(&1.0_f64.to_be_bytes());

    raw.extend_from_slice(&node_type::TERMINATOR.to_be_bytes());
    pointer::write(&mut raw, NULL_XMT).unwrap();

    let PrimaryRead::Framed(primary) = PrimaryRecords::read_source(&raw).unwrap() else {
        panic!("schema 3000 stream frames");
    };
    let normalized = normalize_pre11004(&primary)
        .expect("normalizes")
        .expect("needs normalization");
    let PrimaryRead::Framed(reframed) = PrimaryRecords::read_source(&normalized.binary).unwrap()
    else {
        panic!("normalized stream frames");
    };

    // Plain patch 61 (xmt = 2) -> B_SURFACE.
    let s2 = reframed
        .nodes()
        .find(|n| n.kind() == node_type::B_SURFACE && n.index() == 2)
        .expect("plain 61 rewritten to B_SURFACE");
    let n2 = reframed
        .nodes()
        .find(|n| n.kind() == node_type::NURBS_SURF && n.index() == s2.pointer("nurbs").unwrap())
        .unwrap();
    assert_eq!(n2.integer("n_u_vertices"), Some(2));
    assert_eq!(n2.integer("n_v_vertices"), Some(2));

    // Matching split patch 61 (xmt = 3) -> B_SURFACE with knot 0.4 and 3 u-vertices.
    let s3 = reframed
        .nodes()
        .find(|n| n.kind() == node_type::B_SURFACE && n.index() == 3)
        .expect("split 61 rewritten to B_SURFACE");
    let n3 = reframed
        .nodes()
        .find(|n| n.kind() == node_type::NURBS_SURF && n.index() == s3.pointer("nurbs").unwrap())
        .unwrap();
    assert_eq!(n3.integer("n_u_vertices"), Some(3));
    assert_eq!(n3.integer("n_v_vertices"), Some(2));
    let u_knots3 = reframed
        .nodes()
        .find(|n| n.kind() == node_type::KNOT_SET && n.index() == n3.pointer("u_knots").unwrap())
        .unwrap()
        .reals("knots")
        .unwrap();
    assert_eq!(u_knots3, vec![0.0, 0.4, 1.0]);

    // Mismatched split patch 61 (xmt = 11) stays as raw 61.
    assert!(reframed.nodes().any(|n| n.kind() == 61 && n.index() == 11));
}
