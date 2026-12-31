// SPDX-License-Identifier: Apache-2.0
//! Synthetic byte-literal tests for the container framing and honest decode.
//!
//! No external CAD file is used; every fixture is a hand-built PSB byte image
//! exercising the `#UGC:2` framing, the `#\n#<name>\n` section-boundary rule, the
//! persistence-layout signals, and the `srf_array`/`crv_array` count headers.

use crate::loss::CreoLossCode;
use crate::test_support::build_prt;
use crate::CreoCodec;
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::design::ops::sketch::SketchRelation;
use cadmpeg_ir::design::parameter::ParameterOwner;
use cadmpeg_test_support::wire;
use std::collections::BTreeSet;
use std::io::Cursor;

#[test]
fn decode_retains_repeated_sketch_snapshots_with_offset_identities() {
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
    let mut payload = definition.clone();
    payload.extend_from_slice(&definition);
    let result = crate::test_support::decode_section("FeatDefs", payload);
    let design = &result.ir().design;
    assert_eq!(design.sketches.len(), 2);
    assert_eq!(design.features.len(), 2);
    for sketch in &design.sketches {
        let scope = sketch
            .id
            .as_str()
            .strip_prefix("creo:model:sketch#")
            .expect("Creo sketch identity");
        assert!(scope.starts_with("offset:"));
        assert_eq!(
            sketch.native_ref,
            cadmpeg_ir::native::native_record_id(format!("creo:featdefs:sketch#{scope}"))
        );
        let curves = format!("creo:featdefs:sketch_entity#{scope}:");
        let points = format!("creo:model:sketch_point#{scope}/");
        assert!(design
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id)
            .all(|entity| entity.id.as_str().starts_with(&curves)
                || entity.id.as_str().starts_with(&points)));
        let [parameter] = design
            .parameters
            .iter()
            .filter(|parameter| parameter.native_ref == sketch.native_ref)
            .collect::<Vec<_>>()[..]
        else {
            panic!("one parameter: {:#?}", design.parameters);
        };
        assert_eq!(
            parameter.owner,
            Some(ParameterOwner::Feature(sketch.owner.clone()))
        );
        assert!(parameter.id.as_str().contains(&format!("#{scope}:")));
        let verhor =
            format!("creo:featdefs:sketch_constraint#{scope}:verhor:reference_line:offset:");
        assert!(design
            .sketch_constraints
            .iter()
            .filter(|constraint| constraint.sketch == sketch.id)
            .any(|constraint| constraint.id.as_str().starts_with(&verhor)
                && matches!(constraint.relation, SketchRelation::Native { .. })));
    }
    assert_eq!(
        design
            .sketch_entities
            .iter()
            .map(|entity| &entity.id)
            .collect::<BTreeSet<_>>()
            .len(),
        design.sketch_entities.len()
    );
    let coverage = result.report();
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_SEGMENT_ROW_COUNT.as_str()
        ),
        4
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::RESOLVED_FEATURE_SEGMENT_GEOMETRY_COUNT.as_str()
        ),
        0
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::UNRESOLVED_FEATURE_SEGMENT_GEOMETRY_COUNT.as_str()
        ),
        4
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::MISSING_FEATURE_SEGMENT_ROW_COUNT.as_str()
        ),
        0
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == CreoLossCode::SectionSegmentGeometryUnresolved.kind()
            && loss.code.category() == cadmpeg_ir::report::loss::LossCategory::Geometry
            && loss.severity == cadmpeg_ir::report::Severity::Warning
            && design
                .sketches
                .iter()
                .all(|sketch| loss.message.contains(&format!("{} (2)", sketch.id)))
    }));
    let validation = cadmpeg_check::validate::validate_neutral_with_source_fidelity(
        result.ir(),
        result.source_fidelity(),
    )
    .expect("validate the model and fidelity");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn missing_section_segment_rows_are_given_up_as_undecoded_and_a_pinned_decode_keeps_them() {
    let mut payload =
        b"feat_defs_40\0segtab_ptr\0\xf8\x02\xf7\x01\xfb\xe2schema\xf2\xf7\x01\xe2".to_vec();
    payload.extend_from_slice(&[2, 0, 0, 0, 7, 8, 0xf6, 0, 0, 0xf6, 0xf6, 42, 0xe2, 0xe3]);
    payload.extend_from_slice(b"dimtab_ptr\0");
    let data = build_prt("c", &[("FeatDefs", payload)]);
    let dimensions = data
        .windows(b"dimtab_ptr\0".len())
        .position(|window| window == b"dimtab_ptr\0")
        .expect("the dimension table label");
    let (start, end) = (dimensions - 1, dimensions + b"dimtab_ptr\0".len());

    let result = CreoCodec
        .decode(&mut Cursor::new(data.clone()), &DecodeOptions::default())
        .expect("a permissive decode reports the missing rows");
    let charges: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
        .map(|loss| loss.message.clone())
        .collect();
    let [charge] = charges.as_slice() else {
        panic!("one charge: {charges:?}");
    };
    assert!(
        charge.starts_with(&format!(
            "part feature-table-rows stream=\"\" offset={start} length={} record=",
            end - start
        )),
        "{charge}"
    );
    assert!(
        charge.ends_with(&format!(
            ": {}: 1 of the 2 row(s) the table declares did not decode; dropped=[]",
            CreoLossCode::SectionSegmentMissing.kind()
        )),
        "{charge}"
    );
    let stub = result
        .ir()
        .native_unknowns("creo")
        .expect("native unknowns")
        .into_iter()
        .find(|record| charge.contains(&format!(" record={}: ", record.id)))
        .expect("the charge names its part stub");
    assert_eq!(
        result
            .source_fidelity()
            .retained_record(stub.id.as_str())
            .and_then(|record| record.data()),
        Some(&data[start..end])
    );

    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let pinned = CreoCodec
        .decode(&mut Cursor::new(data), &options)
        .expect("a pinned decode keeps the rows it does not decode");
    assert!(pinned
        .report()
        .losses
        .iter()
        .any(|loss| loss.message == charges[0]));
}

#[test]
fn decode_reports_missing_declared_solver_variable_rows() {
    let payload = b"feat_defs_40\0var_arr\0\xf8\x02\xf7\x01\xfb\xe2\
        \xe0\x05type\0\x01\xe0\x08key\0\x07\xe0\x02value\0\xe4\
        \xe0\x02guess\0\x0f\xe0\x06known\0\x01\
        \xe0\x0chomogeneity\0\x02\xe0\x08uvar_id\0\x03\xf1\xf7\x01\xe2"
        .to_vec();
    let data = build_prt("c", &[("FeatDefs", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode incomplete variable table");
    let coverage = result.report();

    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::DECODED_FEATURE_SOLVER_VARIABLE_COUNT.as_str()
        ),
        1
    );
    assert_eq!(
        wire::coverage_count(
            &(coverage),
            crate::coverage::MISSING_FEATURE_SOLVER_VARIABLE_COUNT.as_str()
        ),
        1
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == CreoLossCode::SectionSolverVariableMissing.kind()
            && loss.code.category() == cadmpeg_ir::report::loss::LossCategory::DesignIntent
            && loss.severity == cadmpeg_ir::report::Severity::Warning
            && loss.message.ends_with(" (1 of 2)")
    }));
}

#[test]
fn decode_handles_solver_variable_rows_exceeding_declared_count() {
    let payload = b"feat_defs_40\0var_arr\0\xf8\x00\xf7\x01\xfb\xe2\
        \xe0\x05type\0\x01\xe0\x08key\0\x07\xe0\x02value\0\xe4\
        \xe0\x02guess\0\x0f\xe0\x06known\0\x01\
        \xe0\x0chomogeneity\0\x02\xe0\x08uvar_id\0\x03\xf1\xf7\x01\xe2"
        .to_vec();
    let data = build_prt("c", &[("FeatDefs", payload)]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode variable table whose prototype exceeds declared count 0");
    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::DECODED_FEATURE_SOLVER_VARIABLE_COUNT.as_str()
        ),
        1
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::CreoLossCode::SectionSolverVariableCountExceeded.kind()
    }));
}

#[test]
fn decode_keeps_a_segment_table_that_holds_more_rows_than_it_declares() {
    let payload = b"feat_defs_40\0segtab_ptr\0\xf8\x00\xf7\x01\xfb\xe2type\0\x02\
        dir\0\xf8\x03\x00\xe5pointid\0\xf8\x02\x00\x01cntrid\0\x02arcorient\0\x00\
        verhor\0\x00radius\0\x00radius2\0\xf6ext_id\0\x04\xf2\xf7\x01\xe2"
        .to_vec();
    let data = build_prt("c", &[("FeatDefs", payload)]);

    CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("a table with more rows than it declares does not refuse the file");
}
