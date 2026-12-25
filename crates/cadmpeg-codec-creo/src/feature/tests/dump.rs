// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::wire;

use crate::test_support::allfeatur_row;
use crate::test_support::build_prt;
use crate::test_support::push_generated_scalar;
use crate::test_support::test_design as design;
use crate::test_support::test_design::Value;
use crate::test_support::visibgeom_payload;
use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::container::{self};
use crate::loss::CreoLossCode;
use crate::CreoCodec;

#[test]
fn decode_keeps_differing_complete_round_carriers_unresolved() {
    let geometry = |type_bytes: [u8; 2]| {
        let mut geometry = b"srf_array\0\xf8\x02".to_vec();
        for ((surface_id, next_surface, diameter, extent), type_byte) in
            [(7, 8, 1.0, [1.0, 2.0, 2.0]), (8, 0, 2.0, [2.0, 1.0, 1.0])]
                .into_iter()
                .zip(type_bytes)
        {
            geometry.extend_from_slice(&[surface_id, type_byte, 4, 0x01, 0, next_surface]);
            geometry.push(0x15);
            for value in [0.0, 0.0, diameter, 0.0, 0.0, 0.0]
                .into_iter()
                .chain(extent)
            {
                push_generated_scalar(&mut geometry, value);
            }
            geometry.push(0xe3);
        }
        geometry.extend_from_slice(b"crv_array\0\xf3\xf8\0");
        geometry
    };
    let allfeatur = b"\x04\xeb\x04\x00\x10\x01\x00\xe5\xe3\xf6\x83\x91\xe1".to_vec();
    let data = build_prt(
        "c",
        &[
            ("VisibGeom", geometry([0x24, 0x24])),
            ("AllFeatur", allfeatur.clone()),
            ("MdlStatus", b"Round id 4\0".to_vec()),
        ],
    );

    let result = crate::test_support::decode_prt(&data);
    let feature = design::feature(result.ir(), 4);
    design::assert_unread_round(feature);

    let mixed = build_prt(
        "c",
        &[
            ("VisibGeom", geometry([0x24, 0x26])),
            ("AllFeatur", allfeatur),
            ("MdlStatus", b"Round id 4\0".to_vec()),
        ],
    );
    let mixed = crate::test_support::decode_prt(&mixed);
    design::assert_unread_round(&mixed.ir().design.features[0]);
}

/// A part whose protrusion 4 names datum plane 2 and feature 1 as strong parents.
fn strong_parent_part(mdl_status: &[u8]) -> Vec<u8> {
    let mut datum = b"srf_array\0\xf8\x01".to_vec();
    datum.extend([4, 0x22, 1, 1, 1, 0]);
    datum.extend([0x0f; 4]);
    datum.extend([0x46, 0, 0, 0, 0, 0, 0, 0]);
    datum.push(0x0f);
    datum.extend([0x46, 0x08, 0, 0, 0, 0, 0, 0]);
    datum.extend([0x2d, 0, 0, 0, 0, 0, 0, 0]);
    datum.push(0x0f);
    datum.extend([0x2d, 0x08, 0, 0, 0, 0, 0, 0]);
    let mut geometry = visibgeom_payload(1, 0);
    geometry.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let allfeatur = allfeatur_row(
        4,
        [0xeb, 0x04],
        917,
        b"\xe0\x01parent_table\0\xf8\x01\x01\
        \xe0\x21strong_parents\0\xf8\x02\x02\x01",
    );
    build_prt(
        "c",
        &[
            ("ActDatums", datum),
            ("VisibGeom", geometry),
            ("AllFeatur", allfeatur),
            ("MdlStatus", mdl_status.to_vec()),
        ],
    )
}

#[test]
fn decode_resolves_feature_dependencies_independently_of_storage_order() {
    let data = strong_parent_part(b"Protrusion id 4\0Datum Plane id 2\0");
    let result = crate::test_support::decode_prt(&data);
    let feature = design::feature(result.ir(), 4);
    assert_eq!(
        design::parents(feature),
        ["creo:model:feature#1", "creo:model:feature#2"]
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_classifies_full_width_coordinate_and_opaque_variable_roles() {
    let mut payload = b"feat_defs_40\0var_arr\0\xf8\x02\xf7\x01\xfb\xe2\xf1\xf7\x01\xe2".to_vec();
    payload.extend_from_slice(&[
        1, 7, 0xed, 0, 0, 0, 0, 0, 0, 0, 0, 0xed, 1, 2, 3, 4, 5, 6, 7, 8, 0, 1, 3, 0xe2,
    ]);
    payload.extend_from_slice(&[7, 8, 0xed, 0, 0, 0, 0, 0, 0, 0, 0, 0x0f, 0, 1, 4, 0xe2]);
    let result = CreoCodec
        .decode(
            &mut Cursor::new(build_prt("c", &[("FeatDefs", payload)])),
            &DecodeOptions::default(),
        )
        .expect("decode full-width variable roles");
    let report = result.report();
    assert_eq!(
        wire::coverage_count(report, "decoded_feature_solver_variable_count"),
        2
    );
    assert_eq!(
        wire::coverage_count(report, "opaque_section_variable_lane_count"),
        1
    );
    let namespace = result
        .ir()
        .native
        .namespace_any("creo")
        .expect("native Creo");
    let fields = namespace.arenas()["sketches"][0]
        .fields()
        .expect("sketch fields");
    let variables = fields["variables"].as_array().expect("variables");
    assert_eq!(variables.len(), 2);
    assert_eq!(variables[0]["value"], 0.0);
    assert_eq!(
        variables[0]["guess"].as_f64().map(f64::to_bits),
        Some(0x0102_0304_0506_0708)
    );
    assert!(variables[1]["value"].is_null());
    assert!(variables[1]["resolved_value"].is_null());
    assert_eq!(
        crate::test_support::native_bytes(&variables[1]["value_body"]),
        [0xed, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    assert!(report.losses.iter().any(|loss| {
        loss.code == CreoLossCode::SectionVariableScalarOpaque.kind()
            && loss.code.category() == cadmpeg_ir::report::loss::LossCategory::DesignIntent
            && loss.severity == cadmpeg_ir::report::Severity::Warning
            && loss.message == "1 full-width section variable lane(s) retain exact bytes without independently established numeric roles."
    }));
}

#[test]
fn decode_retains_dimensions_from_repeated_feature_definition_ids() {
    let definition = b"feat_defs_917\0\xe0\x01feat_id\0\x28\xe0\x00gsec2d_ptr\0\
        dimtab_ptr\0\xf8\x01\xf7\x58\xfb\xe2\
        \xe0\x01type\0\x02\xe0\x01value\0\xe4\
        \xe0\x01direct\0\x00\xe0\x01aux_value\0\x0f\
        \xe0\x01ext_id\0\x2a\xe0\x00relat_ptr\0";
    let mut payload = definition.to_vec();
    payload.extend_from_slice(definition);
    let data = build_prt(
        "c",
        &[
            ("FeatDefs", payload),
            ("MdlStatus", b"Extrude id 40\0".to_vec()),
        ],
    );
    let scan = container::scan_bytes_ok(data.clone());
    assert_eq!(scan.features.definitions.len(), 2);
    assert!(scan
        .features
        .definitions
        .iter()
        .all(|definition| definition.identity.id() == 917));

    let result = crate::test_support::decode_prt(&data);
    let namespace = result
        .ir()
        .native
        .namespace_any("creo")
        .expect("creo namespace");
    let definition_ids = namespace.arenas()["feature_definitions"]
        .iter()
        .map(cadmpeg_ir::NativeRecord::id)
        .collect::<BTreeSet<_>>();
    let sketch_ids = namespace.arenas()["sketches"]
        .iter()
        .map(cadmpeg_ir::NativeRecord::id)
        .collect::<BTreeSet<_>>();
    assert_eq!(definition_ids.len(), 2);
    assert_eq!(sketch_ids.len(), 2);
    assert!(definition_ids
        .iter()
        .all(|id| id.starts_with("creo:featdefs:feature_definition#offset:")));
    assert!(sketch_ids
        .iter()
        .all(|id| id.starts_with("creo:featdefs:sketch#offset:")));

    assert_eq!(result.ir().design.parameters.len(), 2);
    assert_ne!(
        result.ir().design.parameters[0].id,
        result.ir().design.parameters[1].id
    );
    assert_ne!(
        result.ir().design.parameters[0].native_ref,
        result.ir().design.parameters[1].native_ref
    );
    assert!(result
        .ir()
        .design
        .parameters
        .iter()
        .all(|parameter| { design::value(parameter) == Some(Value::Length(1.0)) }));
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn decode_reports_missing_declared_constraint_table_rows() {
    let mut payload = b"feat_defs_40\0relat_ptr\0\xf4\x04\xf8\x05\xf7\x6a\xfb\xe2\
        \xe0\x01id\0\xe0\x01used\0\xe0\x01type\0\xf1\xf7\x6a\xe2\
        \x34\x00\x05\x01\xf6\xe4\x00\xe6\x0f\x10\x0f\xe4\x00\x00\x00\xe2\
        \x35\x01\x07\x29\x32\xf6\x00\xe6\x0f\x10\x0f\xe4\x01\x2a\x03\xe2"
        .to_vec();
    payload.extend_from_slice(
        b"skamp_ptr\0\xf3\xf8\x02\xf7\x6b\xfb\xe2\
          \xe0\x01id\0\x05\xe0\x01type\0\x02\xe0\x01flags\0\x03\
          \xe0\x01status\0\x04\xe0\x00items\0\xf8\x01\xf7\x6c\xfb\xe2\
          \xe0\x01ent_id\0\x2a\xe0\x01sense\0\x01\xf1\xf7\x6c\xe2\
          \xf3\xf7\x6b\xe2\
          triples_ptr\0\xf4\x04\xf8\x03\xf7\x6d\xfb\xe2\
          \xe0\x01rel_id\0\x07\xe0\x01eqn_id\0\x08\xe0\x01skamp_id\0\x05\
          \xf1\xf7\x6d\xe2\xf6\x09\x05\xe2",
    );
    let data = build_prt("c", &[("FeatDefs", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode incomplete constraint tables");
    let coverage = result.report();

    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_RELATION_COUNT.as_str()
        ),
        2
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::MISSING_FEATURE_RELATION_ROW_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_SKAMP_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::MISSING_FEATURE_SKAMP_ROW_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_RELATION_TRIPLE_COUNT.as_str()
        ),
        2
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::MISSING_FEATURE_RELATION_TRIPLE_ROW_COUNT.as_str()
        ),
        1
    );
    for (code, message) in [
        (
            CreoLossCode::SectionRelationMissing,
            "1 declared section relation row(s) did not decode",
        ),
        (
            CreoLossCode::SectionIncidenceMissing,
            "1 declared section incidence row(s) did not decode",
        ),
        (
            CreoLossCode::SectionRelationJoinMissing,
            "1 declared section relation-incidence join row(s) did not decode",
        ),
    ] {
        assert!(result.report().losses.iter().any(|loss| {
            loss.code == code.kind()
                && loss.code.category() == cadmpeg_ir::report::loss::LossCategory::DesignIntent
                && loss.severity == cadmpeg_ir::report::Severity::Warning
                && loss.message.contains(message)
        }));
    }
}

#[test]
fn decode_reports_malformed_relation_table_allocation_count() {
    let payload =
        b"feat_defs_40\0relat_ptr\0\xf4\x04\xf8\x00\xf7\x6a\xfb\xe2schema\xf1\xf7\x6a\xe2".to_vec();
    let data = build_prt("c", &[("FeatDefs", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode malformed relation table");

    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::MALFORMED_FEATURE_RELATION_TABLE_COUNT.as_str()
        ),
        1
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == CreoLossCode::SectionRelationTableMalformed.kind()
            && loss.code.category() == cadmpeg_ir::report::loss::LossCategory::DesignIntent
            && loss.severity == cadmpeg_ir::report::Severity::Warning
            && loss
                .message
                .contains("use the invalid zero allocation count")
    }));
}
