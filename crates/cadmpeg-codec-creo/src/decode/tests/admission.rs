// SPDX-License-Identifier: Apache-2.0
//! Synthetic byte-literal tests for the container framing and honest decode.
//!
//! No external CAD file is used; every fixture is a hand-built PSB byte image
//! exercising the `#UGC:2` framing, the `#\n#<name>\n` section-boundary rule, the
//! persistence-layout signals, and the `srf_array`/`crv_array` count headers.
use crate::container;
use crate::test_support::allfeatur_row;
use crate::test_support::assert_annotation;
use crate::test_support::build_prt;
use crate::test_support::build_toc_section_prt;
use crate::test_support::jpeg_payload;
use crate::test_support::test_design as design;
use crate::test_support::unix_compress_literals;
use crate::test_support::visibgeom_payload;
use crate::CreoCodec;
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::Exactness;
use cadmpeg_test_support::wire;
use cadmpeg_test_support::EditableDecodeResult;
use std::io::Cursor;

#[test]
fn decode_keeps_section_and_model_entity_admission_additive() {
    use cadmpeg_core::decode::ResourceDimension;

    let fixture = include_bytes!("../../../tests/golden/fixtures/named_cylinder_prototype.prt");
    let decoded = CreoCodec
        .decode(&mut Cursor::new(fixture), &DecodeOptions::default())
        .expect("decode named cylinder prototype");
    assert_eq!(
        container::scan_bytes_ok(fixture.as_slice())
            .framing
            .sections
            .len(),
        1
    );
    let design = &decoded.ir().design;
    let design_records = design.scopes.len()
        + design.containers.len()
        + design.features.len()
        + design.parameters.len();
    let name_entries = design.names.entries().len();
    assert_eq!(decoded.ir().model.product_definitions.len(), 1);
    assert_eq!(decoded.ir().entity_count() - design_records, 2);

    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 2;
    let error = CreoCodec
        .decode(&mut Cursor::new(fixture), &options)
        .expect_err("one section plus three model entities require an entity limit of four");
    assert!(
        matches!(
            error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "admit Creo model features"
        ),
        "{error:?}"
    );

    options.policy.limits.max_entities = 3;
    let error = CreoCodec
        .decode(&mut Cursor::new(fixture), &options)
        .expect_err("the root definition the header names no model for takes a slot");
    assert!(
        matches!(
            &error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.operation == "root product definition"
        ),
        "{error:?}"
    );

    options.policy.limits.max_entities = 4;
    let error = CreoCodec
        .decode(&mut Cursor::new(fixture), &options)
        .expect_err("the design records take entity slots of their own");
    assert!(
        matches!(
            &error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
                if limit.operation.starts_with("project Creo v11")
        ),
        "{error:?}"
    );

    options.policy.limits.max_entities = 4 + u64::try_from(design_records + name_entries).unwrap();
    CreoCodec
        .decode(&mut Cursor::new(fixture), &options)
        .expect("the exact additive entity limit must admit the fixture");
}

#[test]
fn part_product_definition_refuses_before_model_insertion() {
    use cadmpeg_core::decode::ResourceDimension;

    let data = include_bytes!("../../../tests/golden/fixtures/native_model_name.prt");
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 0;
    let error = CreoCodec
        .decode(&mut Cursor::new(data), &options)
        .expect_err("the root product definition requires one entity slot");
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
                && limit.operation == "admit Creo model product_definitions"
    ));

    // §8.1: the part is the root definition, which no occurrence places. Its
    // feature list is not read, so it states no design records.
    options.policy.limits.max_entities = 1;
    let decoded = CreoCodec
        .decode(&mut Cursor::new(data), &options)
        .expect("the exact model entity limit admits the part product");
    assert_eq!(decoded.ir().model.product_definitions.len(), 1);
    assert!(decoded.ir().model.occurrences.is_empty());
    assert!(decoded.ir().design.scopes.is_empty());
}

fn sketch_admission_prt() -> Vec<u8> {
    let mut definition =
        b"feat_defs_40\0segtab_ptr\0\xf8\x02\xf7\x01\xfb\xe2schema\xf2\xf7\x01\xe2".to_vec();
    definition.extend_from_slice(&[2, 0, 0, 0, 7, 8, 0xf6, 0, 0, 0xf6, 0xf6, 42, 0xe2, 0xe3]);
    definition.extend_from_slice(&[25, 0, 0, 0, 8, 9, 0xf6, 0, 0, 0xf6, 0xf6, 42, 0xe2, 0xe3]);
    definition.extend_from_slice(
        b"dimtab_ptr\0\xf8\x01\xf7\x58\xfb\xe2\
          \xe0\x01type\0\x02\xe0\x01value\0\xe4\
          \xe0\x01direct\0\x00\xe0\x01aux_value\0\x0f\
          \xe0\x01ext_id\0\x2a\xe0\x00relat_ptr\0",
    );
    build_prt("c", &[("FeatDefs", definition)])
}

#[test]
fn sketch_entity_refuses_before_model_insertion() {
    use cadmpeg_core::decode::ResourceDimension;

    let data = sketch_admission_prt();
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 1;
    let error = CreoCodec
        .decode(&mut Cursor::new(data.clone()), &options)
        .expect_err("one section exhausts the entity limit before sketch entities");
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
                && limit.operation == "admit Creo model sketch_entities"
    ));

    let decoded = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode the fixture");
    assert_eq!(decoded.ir().design.sketches.len(), 1);
}

#[test]
fn sketch_constraint_refuses_before_model_insertion() {
    use cadmpeg_core::decode::ResourceDimension;

    let data = sketch_admission_prt();
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = 3;
    let error = CreoCodec
        .decode(&mut Cursor::new(data.clone()), &options)
        .expect_err("the section and two sketch entities exhaust the entity limit");
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
                && limit.operation == "admit Creo model sketch_constraints"
    ));

    let decoded = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode the fixture");
    assert_eq!(decoded.ir().design.sketches.len(), 1);

    let mut exact = DecodeOptions::default();
    exact.policy.limits.max_entities =
        u64::try_from(1 + 6 + decoded.ir().entity_count()).expect("fixture count fits u64");
    CreoCodec
        .decode(&mut Cursor::new(sketch_admission_prt()), &exact)
        .expect("section and each model identity are charged once");
}

#[test]
fn decode_expands_and_retains_compressed_jpeg_thumbnail() {
    let jpeg = jpeg_payload();
    let compressed = unix_compress_literals(&jpeg);
    let data = build_toc_section_prt("THMB_IMG_MAIN", &compressed, jpeg.len());
    let scan = container::scan_bytes_ok(data.clone());

    assert_eq!(scan.framing.expanded_sections.len(), 1);
    assert_eq!(scan.framing.expanded_sections[0].data, jpeg);
    assert!(container::has_thumbnail(&scan));
    let classification = crate::dialect::classify(&scan).expect("dialect classification admitted");
    assert!(crate::summary::summarize(&scan, classification)
        .notes
        .iter()
        .any(|note| note.contains("THMB_IMG_MAIN carries a JPEG preview")));

    let source_offset = scan.framing.expanded_sections[0].source_offset;
    let result = EditableDecodeResult::from(
        CreoCodec
            .decode(
                &mut Cursor::new(data),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                    ..DecodeOptions::default()
                },
            )
            .expect("decode compressed thumbnail"),
    );
    let unknowns = result.ir().native_unknowns("creo").unwrap();
    assert_eq!(unknowns.len(), 1);
    let retained = result
        .source_fidelity()
        .retained_record(unknowns[0].id.as_str())
        .expect("retained expanded thumbnail");
    assert_eq!(retained.data(), Some(jpeg.as_slice()));
    assert_annotation(
        &result.source_fidelity().annotations,
        unknowns[0].id.as_str(),
        "creo:THMB_IMG_MAIN",
        cadmpeg_core::decode::u64_from_index(source_offset),
        "jpeg_thumbnail",
        Exactness::Derived,
    );
}

#[test]
fn decode_binds_ordered_visible_surfaces_to_matching_replay_runs() {
    let mut visible = b"srf_array\0\xf8\x02".to_vec();
    visible.extend_from_slice(&[7, 0x24, 4, 0x01, 0, 8, 0xe3]);
    visible.extend_from_slice(&[8, 0x26, 4, 0x01, 0, 0, 0xe3]);
    visible.extend_from_slice(b"crv_array\0\xf3\xf8\0");
    let mut nonvisible = b"srf_array\0\xf8\x05".to_vec();
    for (id, kind) in [(9, 0x24), (10, 0x26), (11, 0x22), (12, 0x24), (13, 0x26)] {
        nonvisible.extend_from_slice(&[id, kind, 4, 0x01, 0, 0, 0xe3]);
    }
    nonvisible.extend_from_slice(b"crv_array\0\xf3\xf8\0");
    let mut allfeatur = allfeatur_row(4, [0xeb, 0x04], 913, &[0xf8, 7, 0xf7, 79, 0xfb, 0xe3]);
    for (id, class_id) in [
        (7, 254),
        (8, 254),
        (9, 214),
        (10, 214),
        (11, 215),
        (12, 214),
        (13, 214),
    ] {
        allfeatur.extend_from_slice(&[id, 0x80, class_id, 0, 0, 0xe3]);
    }
    let result = CreoCodec
        .decode(
            &mut Cursor::new(build_prt(
                "c",
                &[
                    ("VisibGeom", visible),
                    ("NovisGeom", nonvisible),
                    ("AllFeatur", allfeatur),
                    ("MdlStatus", b"Round id 4\0".to_vec()),
                ],
            )),
            &DecodeOptions::default(),
        )
        .expect("decode ordered surface replay");

    let associations =
        &result.ir().native.namespace_any("creo").unwrap().arenas()["feature_surface_replays"];
    assert_eq!(associations.len(), 4);
    for (association, visible_id, replay_id, ordinal) in [
        (&associations[0], 7, 9, 0),
        (&associations[1], 8, 10, 0),
        (&associations[2], 7, 12, 1),
        (&associations[3], 8, 13, 1),
    ] {
        assert_eq!(association.fields().unwrap()["owner_feature_id"], 4);
        assert_eq!(
            association.fields().unwrap()["visible_surface_id"],
            visible_id
        );
        assert_eq!(
            association.fields().unwrap()["replay_surface_id"],
            replay_id
        );
        assert_eq!(association.fields().unwrap()["replay_ordinal"], ordinal);
    }
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::DECODED_FEATURE_SURFACE_REPLAY_ASSOCIATION_COUNT.as_str()
        ),
        4
    );
}

#[test]
fn decode_annotations_cover_every_emitted_entity() {
    let datum = crate::test_support::complete_datum_plane_payload();
    let data = build_prt(
        "c",
        &[
            ("VisibGeom", visibgeom_payload(1, 0)),
            ("NovisGeom", vec![0xaa, 0xbb]),
            ("ActDatums", datum),
        ],
    );
    let datum_offset = cadmpeg_core::decode::u64_from_index(
        container::scan_bytes_ok(data.clone()).planes.datums[0].offset_in_payload,
    );
    let mut reader = Cursor::new(data);
    let result = EditableDecodeResult::from(
        CreoCodec
            .decode(&mut reader, &DecodeOptions::default())
            .expect("decode"),
    );

    let unknowns = result.ir().native_unknowns("creo").unwrap();
    assert_eq!(unknowns.len(), 3);
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    for unknown in &unknowns {
        let section_name = unknown
            .id
            .as_str()
            .strip_prefix("creo:")
            .and_then(|suffix| suffix.split_once(":section#"))
            .map(|(name, _)| name)
            .expect("unknown id contains its source section");
        let retained = result
            .source_fidelity()
            .retained_record(unknown.id.as_str())
            .expect("unknown source record");
        assert_annotation(
            &result.source_fidelity().annotations,
            unknown.id.as_str(),
            &format!("creo:{section_name}"),
            retained.offset(),
            "psb_geometry_section",
            Exactness::Unknown,
        );
    }
    for surface in &result.ir().geometry.surfaces {
        assert_annotation(
            &result.source_fidelity().annotations,
            surface.id.as_str(),
            "creo:ActDatums",
            datum_offset,
            "datum_plane_outline",
            Exactness::Derived,
        );
    }
    let emitted_entity_count =
        unknowns.len() + result.ir().geometry.surfaces.len() + result.ir().design.features.len();
    assert_eq!(
        result.source_fidelity().annotations.provenance.len(),
        emitted_entity_count
    );
    assert_eq!(
        result.source_fidelity().annotations.exactness().len(),
        emitted_entity_count
    );
}

#[test]
fn disagreeing_operation_states_do_not_fall_back_to_schema_operations() {
    let data = build_prt(
        "c",
        &[
            ("MdlStatus", b"\xe3Extrude id 4\0\xe3Hole id 4\0".to_vec()),
            ("AllFeatur", allfeatur_row(4, [0xeb, 0x04], 913, &[])),
        ],
    );
    let result = crate::test_support::decode_prt(&data);
    assert!(design::find_feature(result.ir(), 4).is_none());
    let code = crate::loss::CreoLossCode::FeatureStateSelectionUnresolved.kind();
    let named = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code && loss.message.ends_with(": 4"));
    assert_eq!(named.count(), 1);
}

/// A round with the stated radius 3 owns a cylinder row with the radius 2.
fn round_of_another_radius(states: &[u8]) -> Vec<u8> {
    use crate::test_support::{dim_array, DimSlot};
    let mut visible = b"srf_array\0\xf8\x01".to_vec();
    visible.extend([9, 0x24, 0x59, 0x01, 0, 0]);
    for value in [0.0_f64, 1.0, 1.5, 4.0, 5.0, 16.6, 27.8, 15.0, 26.4, 36.2] {
        visible.push(0xed);
        visible.extend(value.to_be_bytes());
    }
    visible.extend([0x8b, 0, 0, 0, 0, 0, 0, 0xe3]);
    visible.extend(b"crv_array\0\xf3\xf8\0");
    let dimension = DimSlot::Prototype(
        b"\xe3\xe0\x00dtl_named_item\x00\xe2\xe0\x00dtl_item\x00\xe2\xe0\x0aname\x00\xf1\xe1\
\xe0\x01type\x00\xf1\x08\xe0\x01dim_type\x00\x03\xe0\x01feat_id\x00\x59\
\xe0\x01attr_arr\x00\xf8\x03\xf5\xeb\x7f\xff\xfe\xdf\xeb\x40\x00\x00\x20\x02\
\xe0\x00dim_dat_ptr\x00\xe3\xe0\x02value\x00\x2f\x08\x00\xe0\x02bck_value\x00\x2f\x08\x00",
    );
    build_prt(
        "c",
        &[
            ("MdlStatus", states.to_vec()),
            ("AllFeatur", allfeatur_row(0x59, [0xeb, 0x04], 913, &[])),
            ("FullMData", dim_array(b"", &[dimension]).0),
            ("VisibGeom", visible),
        ],
    )
}

#[test]
fn a_loss_names_a_feature_only_if_the_document_holds_it() {
    for (states, held) in [
        (b"\xe3Round id 89\0".as_slice(), true),
        (b"\xe3Extrude id 89\0\xe3Hole id 89\0", false),
    ] {
        let result = crate::test_support::decode_prt(&round_of_another_radius(states));
        assert_eq!(design::find_feature(result.ir(), 89).is_some(), held);
        let code = crate::loss::CreoLossCode::FeatureRoundRadiusAssumed.kind();
        let named = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code)
            .map(|loss| loss.entity.as_deref())
            .collect::<Vec<_>>();
        assert_eq!(named, [held.then_some("creo:model:feature#89")]);
    }
}

#[test]
fn decode_admits_binary_inch_principal_unit() {
    let mut visible = visibgeom_payload(0, 0);
    visible.extend_from_slice(b"_principal_sys_units_id\0\x36");
    let data = build_prt("c", &[("VisibGeom", visible)]);
    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode binary inch unit selector");

    let source = result.ir().source.as_ref().expect("source metadata");
    assert_eq!(
        source.attributes.get("principal_unit").map(String::as_str),
        Some("inLbmS")
    );
    assert_eq!(
        source
            .attributes
            .get("source_length_scale_mm")
            .map(String::as_str),
        Some("25.4")
    );
}

#[test]
fn container_only_preserves_sections_without_transferring_entities() {
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let data = build_prt(
        "c",
        &[
            ("VisibGeom", geometry),
            ("MdlStatus", b"Datum Plane id 4\0".to_vec()),
        ],
    );
    let result = CreoCodec
        .decode(
            &mut Cursor::new(data),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("container decode");

    assert!(result.report().container_only());
    assert!(!result.report().geometry_transferred());
    assert!(result.ir().geometry.surfaces.is_empty());
    assert!(result.ir().design.features.is_empty());
    assert_eq!(result.ir().native_unknowns("creo").unwrap().len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !loss.message.starts_with("Transferred ")));
}

#[test]
fn saved_display_metadata_is_retained_without_appearance_guesses() {
    for payload in [
        Vec::new(),
        b"\xe0\x00color_tab\0\xf8\x01\x0a\0\x0c\x9a\xf7\xe3\xe0\0element_colors\0".to_vec(),
    ] {
        let data = build_prt("c", &[("NeuPrtSld", payload)]);
        let scan = container::scan_bytes_ok(data.clone());
        let section = scan
            .framing
            .sections
            .iter()
            .find(|section| section.name() == "NeuPrtSld")
            .expect("physical display owner");
        let expected = container::section_region(&scan.framing.data, section)
            .expect("complete physical section");
        let result = EditableDecodeResult::from(
            CreoCodec
                .decode(&mut Cursor::new(data), &DecodeOptions::default())
                .expect("opaque display retention"),
        );
        assert!(result.ir().model.appearances.is_empty());
        assert!(result.ir().model.appearance_bindings.is_empty());
        let unknowns = result
            .ir()
            .native_unknowns("creo")
            .expect("retained metadata");
        assert_eq!(unknowns.len(), 1);
        assert_eq!(
            result
                .source_fidelity()
                .retained_record(unknowns[0].id.as_str())
                .expect("physical bytes")
                .data(),
            Some(expected)
        );
        assert_annotation(
            &result.source_fidelity().annotations,
            unknowns[0].id.as_str(),
            "creo:NeuPrtSld",
            u64::try_from(section.offset()).expect("small fixture"),
            "opaque_metadata_section",
            Exactness::ByteExact,
        );
    }
}
