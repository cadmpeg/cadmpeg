// SPDX-License-Identifier: Apache-2.0

use crate::container::{Layout, SectionRole};
use crate::test_support::{build_prt, visibgeom_payload};
use crate::{container, CreoCodec};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_test_support::EditableDecodeResult;
use std::io::Cursor;

#[test]
fn detect_matches_ugc_magic_only() {
    let codec = CreoCodec;
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, b"#UGC:2 P foo"),
        Confidence::High
    );
    // A Siemens NX `.prt` (shares the extension) must not be claimed here.
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, b"\x0e\x93\x13\x01NX"),
        Confidence::No
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, b"PK\x03\x04"),
        Confidence::No
    );
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&codec, b""),
        Confidence::No
    );
}

#[test]
fn legacy_ugc_one_uses_the_null_header_and_complete_ascii_object() {
    let bytes = b"#UGC:1 PART 1 0\nNULL\n#P_OBJECT 6\n\
        @model_name 1 10\n0 1 widget\n#END_OF_P_OBJECT\n\
        #Pro/ENGINEER Release 11.0\n#END_OF_UGC\n";
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&CreoCodec, bytes),
        Confidence::High
    );
    let scan = container::scan_bytes_ok(bytes.as_slice());
    let legacy = scan
        .framing
        .layout
        .legacy_ascii()
        .expect("complete ASCII frame");
    assert_eq!(legacy.schema, "6");
    assert_eq!(legacy.product_release.as_deref(), Some("11.0"));
    assert_eq!(
        scan.framing
            .model_name
            .as_ref()
            .map(|name| name.name.as_str()),
        Some("widget")
    );
    let decoded = CreoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("ASCII decode");
    let decoded = EditableDecodeResult::from(decoded);
    assert_eq!(decoded.ir().model.product_definitions.len(), 1);
}

#[test]
fn scan_withholds_repeated_native_model_names() {
    let data = b"#UGC:2 PART test \\\n+#- CMNM 00awidget.prt                                      \\\n+#- CMNM 00bwidget2.prt                                     \\\n+#-END_OF_UGC_HEADER\n"
        .to_vec();

    let scan = container::scan_bytes_ok(data);
    assert!(scan.framing.model_name.is_none());
}

#[test]
fn binary_model_name_precedes_the_cmnm_common_name() {
    let mut data = build_prt(
        "test",
        &[(
            "BasicData",
            b"\xe0\x0amodel_name\0\xf1WIDGET_ROOT\0\xe0\x00disp_outl_info\0".to_vec(),
        )],
    );
    let header_end = data
        .iter()
        .position(|byte| *byte == b'\n')
        .expect("header line")
        + 1;
    data.splice(
        header_end..header_end,
        b"#- CMNM 014WIDGET BRACKET 40 MM      \\\n".iter().copied(),
    );

    let scan = container::scan_bytes_ok(data.clone());
    assert_eq!(
        scan.framing
            .model_name
            .as_ref()
            .map(|model| model.name.as_str()),
        Some("WIDGET_ROOT")
    );
    assert_eq!(
        scan.framing
            .common_name
            .as_ref()
            .map(|model| model.name.as_str()),
        Some("WIDGET BRACKET 40 MM")
    );

    let result = EditableDecodeResult::from(crate::test_support::decode_prt(&data));
    let attributes = &result.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        attributes.get("model_name").map(String::as_str),
        Some("WIDGET_ROOT")
    );
    assert_eq!(
        attributes.get("common_name").map(String::as_str),
        Some("WIDGET BRACKET 40 MM")
    );
    assert_eq!(
        result.ir().model.product_definitions[0]
            .part_number
            .as_deref(),
        Some("WIDGET_ROOT")
    );
}

#[test]
fn scan_enumerates_toc_backed_compound_close_section_boundaries() {
    let mut data = b"#UGC:2 P test\n#-END_OF_UGC_HEADER\n#UGC_TOC\n\
        DEPDB_DATA 1 2 3\nVisibGeom 4 5 6\nAllFeatur 7 8 9\n\
        #END_OF_TOC_HEADER\n#DEPDB_DATA\nopaque"
        .to_vec();
    data.extend_from_slice(b"\xf1#VisibGeom\npacked\xf1#not_in_toc\ninside");
    data.extend_from_slice(b"\xf1#AllFeatur\nfeatures");

    let scan = container::scan_bytes_ok(data);

    assert_eq!(
        scan.framing
            .sections
            .iter()
            .map(super::super::Section::name)
            .collect::<Vec<_>>(),
        ["DEPDB_DATA", "VisibGeom", "AllFeatur"]
    );
    assert_eq!(scan.framing.sections[1].role(), SectionRole::PsbGeometry);
    assert_eq!(scan.framing.sections[2].role(), SectionRole::ModelData);
}

#[test]
fn scan_does_not_borrow_concatenated_physical_depdb_namespaces() {
    let mut payload = visibgeom_payload(3, 4);
    payload.extend_from_slice(&visibgeom_payload(5, 6));
    let scan = container::scan_bytes_ok(build_prt("c", &[("DEPDB_DATA", payload)]));

    assert_eq!(scan.framing.layout, Layout::Depdb);
    assert_eq!(scan.framing.census.srf_array_count, None);
    assert_eq!(scan.framing.census.crv_array_count, None);
    assert!(scan.surfaces.rows.is_empty());
}

#[test]
fn legacy_geom_depend_discriminator_withholds_distinct_values() {
    let root = crate::legacy::ObjectRecord {
        name: "Sld_GeomDepend".to_string(),
        attribute_id: 1,
        scope_offset: 0,
        parent: None,
        depth: 0,
        payload: crate::legacy::ObjectPayload::Arrow,
        offset: 0,
    };
    let persistence = crate::legacy::Persistence {
        objects: vec![root],
        integer_values: crate::legacy::TypedValues {
            rows: vec![
                crate::legacy::IntegerRecord {
                    name: "first_quilt_ptr".to_string(),
                    attribute_id: 4,
                    scope_offset: 0,
                    parent: Some(0),
                    depth: 1,
                    payload: crate::legacy::NumericPayload::Scalar { value: 0 },
                    offset: 1,
                },
                crate::legacy::IntegerRecord {
                    name: "first_quilt_ptr".to_string(),
                    attribute_id: 4,
                    scope_offset: 0,
                    parent: Some(0),
                    depth: 1,
                    payload: crate::legacy::NumericPayload::Scalar { value: 7 },
                    offset: 2,
                },
            ],
            unresolved: Vec::new(),
        },
        ..Default::default()
    };

    assert_eq!(
        super::super::legacy_geom_depend_value(&persistence, "first_quilt_ptr"),
        None
    );
}

#[test]
fn depdb_root_record_overrides_embedded_nd_decoration() {
    let data = build_prt(
        "c",
        &[
            ("DEPDB_DATA", b"\xe0\x00p_dep_db\0\xe3".to_vec()),
            ("ND:0:Model_L05P:1", Vec::new()),
        ],
    );
    let scan = container::scan_bytes_ok(data);
    assert_eq!(scan.framing.layout, Layout::Depdb);
}

#[test]
fn visible_geometry_namespace_excludes_invisible_and_depdb_rows() {
    let mut visible = visibgeom_payload(1, 0);
    visible.extend_from_slice(&[7, 0x26, 4, 0x01, 0, 0, 0xe4, 0xe3]);
    visible.extend_from_slice(b"crv_array\0crv_id\0\x07type\0\x08feat_id\0\x04");
    visible
        .extend_from_slice(b"topol_ref_data\0\x07\x08\x04\x01\xf6\x0a\x0b\x07\x07\0\0\xe3\xe1\xe3");
    let mut invisible = visibgeom_payload(1, 0);
    invisible.extend_from_slice(&[8, 0x26, 5, 0x01, 0, 0, 0xe4, 0xe3]);
    invisible.extend_from_slice(b"srf_prim_ptr(cylinder)\0\xe0\x01radius\0\xe4");
    invisible.extend_from_slice(b"crv_array\0crv_id\0\x07type\0\x09feat_id\0\x05");
    invisible
        .extend_from_slice(b"topol_ref_data\0\x07\x09\x05\x01\xf6\x0c\x0d\x07\x07\0\0\xe3\xe1\xe3");
    let mut depdb = visibgeom_payload(1, 0);
    depdb.extend_from_slice(&[9, 0x26, 6, 0x01, 0, 0, 0xe4, 0xe3]);

    let scan = container::scan_bytes_ok(build_prt(
        "c",
        &[
            ("VisibGeom", visible),
            ("NovisGeom", invisible),
            ("DEPDB_DATA", depdb),
        ],
    ));

    assert_eq!(
        scan.surfaces
            .rows
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        [7]
    );
    assert_eq!(
        scan.surfaces
            .parameters
            .iter()
            .map(|record| record.surface_id)
            .collect::<Vec<_>>(),
        [7]
    );
    assert_eq!(
        scan.surfaces
            .nonvisible_rows
            .iter()
            .map(|row| (row.id, row.feature_id))
            .collect::<Vec<_>>(),
        [(8, 5)]
    );
    assert_eq!(scan.curves.prototypes.len(), 1);
    assert_eq!(scan.surfaces.nonvisible_parameters.len(), 1);
    assert_eq!(scan.surfaces.nonvisible_parameters[0].surface_id, 8);
    assert_eq!(
        scan.surfaces.nonvisible_parameters[0].scalar_values(),
        [1.0]
    );
    assert_eq!(scan.surfaces.nonvisible_prototype_records.len(), 1);
    assert_eq!(
        scan.surfaces.nonvisible_prototype_records[0].family.name(),
        "cylinder"
    );
    assert_eq!(scan.curves.nonvisible_prototypes.len(), 1);
    assert_eq!(scan.curves.nonvisible_prototypes[0].feature_id, Some(5));
    assert_eq!(scan.curves.parameters.len(), 1);
    assert_eq!(scan.curves.nonvisible_parameters.len(), 1);
    assert_eq!(
        scan.curves.topology_rows[0].faces,
        [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)]
    );
    assert_eq!(
        scan.curves.nonvisible_topology_rows[0].faces,
        [std::num::NonZeroU32::new(12), std::num::NonZeroU32::new(13)]
    );
    assert_eq!(scan.topology.half_edges.len(), 2);

    let result = crate::test_support::decode_prt(&scan.framing.data);
    let rows =
        &result.ir().native.namespace_any("creo").unwrap().arenas()["nonvisible_surface_rows"];
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id(), "creo:novisgeom:surface_row#8");
    assert_eq!(rows[0].fields().unwrap()["source_section"], "NovisGeom");
    let namespace = result.ir().native.namespace_any("creo").unwrap();
    let surface_parameters = &namespace.arenas()["nonvisible_surface_parameters"];
    assert_eq!(
        surface_parameters[0].id(),
        "creo:novisgeom:surface_parameter#8"
    );
    assert_eq!(
        surface_parameters[0].fields().unwrap()["slots"][0]["value"],
        1.0
    );
    let surface_prototypes = &namespace.arenas()["nonvisible_surface_prototypes"];
    assert!(surface_prototypes[0]
        .id()
        .starts_with("creo:novisgeom:surface_prototype#"));
    assert_eq!(
        surface_prototypes[0].fields().unwrap()["source_section"],
        "NovisGeom"
    );
    let prototypes = &namespace.arenas()["nonvisible_curve_prototypes"];
    assert_eq!(prototypes[0].fields().unwrap()["curve_id"], 7);
    assert_eq!(
        prototypes[0].fields().unwrap()["source_section"],
        "NovisGeom"
    );
    let parameters = &namespace.arenas()["nonvisible_curve_parameters"];
    assert_eq!(parameters[0].id(), "creo:novisgeom:curve_parameter#7");
    let topology = &namespace.arenas()["nonvisible_curve_topology_rows"];
    assert_eq!(topology[0].id(), "creo:novisgeom:curve_topology#7");
    assert_eq!(topology[0].fields().unwrap()["faces"][0], 12);
}

#[test]
fn a_section_extent_the_file_does_not_hold_is_not_a_section() {
    let data = b"#Geomlists\n0123";

    // One byte past the last byte of the file.
    assert!(
        container::Section::scan("Geomlists".to_string(), 0, data.len() + 1, None, data).is_none()
    );

    // An offset and a length that state no address between them: the end is
    // before the offset, which is what an overflowing `offset + length` leaves.
    assert!(
        container::Section::scan("Geomlists".to_string(), usize::MAX - 3, 12, None, data).is_none()
    );
}

#[test]
fn direct_inspect_and_decode_reject_missing_creo_signature() {
    for bytes in [b"".as_slice(), b"PK\x03\x04", b"\x0e\x93\x13\x01NX"] {
        assert!(matches!(
            CreoCodec.inspect(
                &mut Cursor::new(bytes),
                &cadmpeg_core::decode::InspectOptions::default()
            ),
            Err(cadmpeg_core::CodecError::WrongFormat(_))
        ));
        for depth in [
            cadmpeg_core::decode::DecodeDepth::Design,
            cadmpeg_core::decode::DecodeDepth::Container,
        ] {
            let options = DecodeOptions {
                demand: depth.into(),
                ..DecodeOptions::default()
            };
            assert!(matches!(
                CreoCodec.decode(&mut Cursor::new(bytes), &options),
                Err(cadmpeg_ir::codec::DecodeFailure::Codec(
                    cadmpeg_core::CodecError::WrongFormat(_)
                ))
            ));
        }
    }
}
