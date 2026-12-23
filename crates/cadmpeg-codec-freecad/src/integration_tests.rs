// SPDX-License-Identifier: Apache-2.0
//! Integration contracts over synthesized `FCStd` archives and application graphs.

mod authored_assembly;
mod authored_binary_shape;
mod authored_constraints;
mod authored_drawing;
mod authored_gui;
mod authored_history;
mod authored_operations;
mod body_ownership;
mod brep_counts;
mod component_copies;
mod design_v11;
mod distance_joints;
mod free_vertex_incidence;
mod geometry_depth;
mod geometry_topology;
mod gui_expand;
mod measured_geometry;
mod mesh_placement;
mod metadata_recovery;
mod missing_shapes;
mod named_bindings;
mod native_demand;
mod non_boundary_edges;
mod placed_pcurve_trims;
mod primitive_placement;
mod revolve_direction;
mod ring_traversal;
mod shape_placement;
mod sketch_arc_normal;
mod sketch_bspline;
mod text_outlines;
mod unknown_key_sweep;
mod unreadable_shapes;
mod visibility;
mod visibility_paths;
mod zero_area_void;

use super::FcstdCodec;
use crate::test_support::test_archive::{
    archive, archive_entries, assert_valid_document, rewrite_schema_version, streaming_archive,
    streaming_archive_with_options, CORE_OPERATIONS,
};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use std::io::Cursor;
use zip::write::SimpleFileOptions;

use crate::container::tests::rejects_unsafe_names;
use crate::persistence::tests::{
    legacy_schema_dispatch_rejects_wrong_envelopes_and_unmatched_objectdata,
    schema_three_uses_the_object_envelope_and_defaults_file_version,
    schema_two_uses_the_feature_envelope_and_common_property_grammar,
};
use crate::writer::tests::patching::writes_around_declaration_edits_and_unreadable_entries;
use crate::writer::tests::targets::write_target_and_source_requirements_are_explicit;

fn decode(bytes: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("synthesized FCStd archive should decode")
}

fn assert_decode_refusal_at(
    bytes: &[u8],
    dimension: cadmpeg_core::decode::ResourceDimension,
    operation: &str,
) {
    cadmpeg_test_support::decode::resource_refusal_at(
        &FcstdCodec,
        bytes,
        &mut DecodeOptions::default(),
        dimension,
        operation,
        0,
    );
}

#[test]
fn thumbnail_copy_refuses_at_matching_retained_limit() {
    let document = br#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="0"/><ObjectData Count="0"/></Document>"#;
    let bytes = archive_entries(&[
        ("Document.xml", document),
        ("thumbnails/Thumbnail.png", b"PNG"),
    ]);
    assert_decode_refusal_at(
        &bytes,
        cadmpeg_core::decode::ResourceDimension::RetainedBytes,
        "retain FCStd thumbnail",
    );
}

#[test]
fn topology_loss_output_reports_unconvertible_pcurves() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 2
1 0 0 0 0
1 6.283185307179586 0 0 1
Curves 1
1 1 0 0 0 0 1
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
2 0 0 0 0 0 1 1 0 0 0 1 0 1
Triangulations 0
TShapes 8
Ve 0.001 1 0 0 0 0 1001000 *
Ve 0.001 1 0 1 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 3 1 2 C0 1 0 0 1 0 1001000 +8 0 -7 0 *
Wi 1001000 +6 0 -6 0 *
Fa 0 0.001 1 0 1001000 +5 0 *
Sh 1001000 +4 0 *
So 1001000 +3 0 *
Co 1001000 +2 0 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("invalid pcurve can be retained as a loss");
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("curve2ds")));
}

fn assert_valid(result: &cadmpeg_ir::codec::DecodeResult) {
    assert_valid_document(result.ir());
    let findings = crate::test_support::validate_native(result.ir());
    assert!(findings.is_empty(), "{findings:#?}");
}

#[test]
fn container_pipeline_handles_stored_deflated_streaming_and_zip64_layouts() {
    let document = "<Document SchemaVersion=\"4\" FileVersion=\"1\" ProgramVersion=\"1.0\"><Objects Count=\"0\"></Objects><ObjectData Count=\"0\"></ObjectData></Document>";
    let fixtures = [
        archive(document),
        streaming_archive(document),
        streaming_archive_with_options(document, SimpleFileOptions::default().large_file(true)),
    ];
    for bytes in fixtures {
        assert_eq!(
            cadmpeg_test_support::detection::confidence(&FcstdCodec, &bytes),
            Confidence::High
        );
        let summary = FcstdCodec
            .inspect(
                &mut Cursor::new(&bytes),
                &cadmpeg_core::decode::InspectOptions::default(),
            )
            .expect("FCStd inspection");
        assert_eq!(summary.format(), "fcstd");
        assert!(summary.notes.iter().any(|note| note == "SchemaVersion=4"));
        let result = decode(bytes);
        assert_valid(&result);
    }
}

#[test]
fn typed_graph_pipeline_builds_mutates_writes_and_reloads_side_entries() {
    let mut builder = crate::FcstdDocumentBuilder::new("generated integration document");
    builder
        .add_object("Box", "Part::Box")
        .unwrap()
        .add_property(
            "Box",
            "Label",
            "App::PropertyString",
            vec![crate::FcstdPropertyValue::attribute(
                "String", "value", "Original",
            )],
        )
        .unwrap()
        .add_property(
            "Box",
            "Length",
            "App::PropertyLength",
            vec![crate::FcstdPropertyValue::attribute(
                "Float", "value", "12.5",
            )],
        )
        .unwrap()
        .add_object("Part", "App::Part")
        .unwrap();
    crate::builder::test_support::attach_part_fixture(&mut builder, b"first payload");
    let mut ir = builder.build().unwrap();
    FcstdCodec
        .set_property_value_attribute(
            &mut ir,
            crate::FcstdPropertyOwner::Object("Box"),
            "Label",
            0,
            "value",
            "Edited & encoded",
        )
        .unwrap();
    crate::mutation::replace_entry(&mut ir, "Payload.bin", b"second payload".to_vec()).unwrap();

    let mut bytes = Vec::new();
    FcstdCodec
        .plan(EncodeInput::new(&ir, None))
        .and_then(|plan| plan.write_to(&mut bytes))
        .unwrap();
    let round_trip = decode(bytes);
    let namespace = round_trip.ir().native.namespace_any("fcstd").unwrap();
    let entries = namespace
        .arena_as::<crate::native::EntryRecord>("entries")
        .unwrap();
    assert_eq!(
        entries
            .iter()
            .find(|entry| entry.name() == "Payload.bin")
            .map(crate::native::EntryRecord::data),
        Some(b"second payload".as_slice())
    );
    assert_valid(&round_trip);
}

#[test]
fn compatibility_and_refusal_pipeline_keeps_states_atomic() {
    rejects_unsafe_names();
    schema_three_uses_the_object_envelope_and_defaults_file_version();
    schema_two_uses_the_feature_envelope_and_common_property_grammar();
    legacy_schema_dispatch_rejects_wrong_envelopes_and_unmatched_objectdata();
    write_target_and_source_requirements_are_explicit();
    writes_around_declaration_edits_and_unreadable_entries();

    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(
                "<Document SchemaVersion=\"4\" FileVersion=\"1\"><Objects Count=\"0\"/></Document>",
            )),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("container-only FCStd decode");
    assert!(result.report().container_only());
    assert!(result.ir().design.features.is_empty());
    assert!(result
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arenas()
        .contains_key("physical_ledger"));
    assert_valid(&result);
}

#[test]
fn public_cc0_fixtures_decode_deterministically_without_blocking_loss() {
    let fixtures: [(&str, &[u8]); 12] = [
        (
            "external_component.FCStd",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../corpus/freecad_fcstd/fixtures/external_component.FCStd"
            )),
        ),
        (
            "product_assembly.FCStd",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../corpus/freecad_fcstd/fixtures/product_assembly.FCStd"
            )),
        ),
        (
            "core_operations.FCStd",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../corpus/freecad_fcstd/fixtures/core_operations.FCStd"
            )),
        ),
        (
            "sketch_constraints.FCStd",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../corpus/freecad_fcstd/fixtures/sketch_constraints.FCStd"
            )),
        ),
        (
            "sketch_conics.FCStd",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../corpus/freecad_fcstd/fixtures/sketch_conics.FCStd"
            )),
        ),
        (
            "gui_appearance.FCStd",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../corpus/freecad_fcstd/fixtures/gui_appearance.FCStd"
            )),
        ),
        (
            "design_history.FCStd",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../corpus/freecad_fcstd/fixtures/design_history.FCStd"
            )),
        ),
        (
            "binary_exact_shape.FCStd",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../corpus/freecad_fcstd/fixtures/binary_exact_shape.FCStd"
            )),
        ),
        (
            "application_payloads.FCStd",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../corpus/freecad_fcstd/fixtures/application_payloads.FCStd"
            )),
        ),
        (
            "geometry_topology.FCStd",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../corpus/freecad_fcstd/fixtures/geometry_topology.FCStd"
            )),
        ),
        (
            "core_design_product.FCStd",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../corpus/freecad_fcstd/fixtures/core_design_product.FCStd"
            )),
        ),
        (
            "techdraw_annotations.FCStd",
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../corpus/freecad_fcstd/fixtures/techdraw_annotations.FCStd"
            )),
        ),
    ];
    for (name, bytes) in fixtures {
        let first = crate::test_support::cached_full_decode(bytes)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let second = FcstdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(
            first.ir().to_canonical_json().expect("canonical fixture"),
            second.ir().to_canonical_json().expect("canonical fixture"),
            "{name} is nondeterministic"
        );
        assert!(
            first
                .report()
                .losses
                .iter()
                .all(|loss| loss.severity < cadmpeg_ir::report::Severity::Blocking),
            "{name}: {:#?}",
            first.report().losses
        );
        let native_findings = crate::test_support::validate_native(first.ir());
        assert!(native_findings.is_empty(), "{name}: {native_findings:#?}");
        assert_valid_document(first.ir());
    }
}

/// Every reported dialect path, end to end through the public codec surface.
///
/// The unit tests in `dialect/tests.rs` pin `classify` against the registry.
/// This one pins what a caller sees: the match on the container summary, the
/// match and the loss on the decode report, and the `SourceMeta` mirror, for a
/// declared schema and for one outside the declared rows.
#[test]
fn dialect_pipeline_reports_identity_admission_and_the_unverified_loss() {
    let unverified = crate::loss::FreecadLossCode::SourceDialectUnverified
        .note(String::new())
        .code;
    let body = "<Objects Count=\"0\"></Objects><ObjectData Count=\"0\"></ObjectData>";

    // A declared schema: its own row, admitted, no dialect loss.
    let bytes = archive(&format!(
        "<Document SchemaVersion=\"4\" FileVersion=\"1\" ProgramVersion=\"1.0\">{body}</Document>"
    ));
    let summary = FcstdCodec
        .inspect(
            &mut Cursor::new(&bytes),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .expect("FCStd inspection");
    let matched = summary
        .dialects()
        .as_ref()
        .expect("FCStd inspection reports dialect layers")
        .primary();
    assert_eq!(matched.format(), "fcstd");
    assert_eq!(matched.dialect().as_str(), "fcstd:schema-4");
    assert_eq!(
        matched.admission().clone(),
        cadmpeg_core::dialect::Admission::Admitted
    );

    let result = decode(bytes);
    assert_eq!(result.report().dialects(), summary.dialects());
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != unverified));
    let source = result.ir().source.as_ref().expect("source metadata");
    assert_eq!(source.dialect(), Some(matched));
    assert_eq!(source.dialect().unwrap().declared()["schema_version"], "4");
    assert_eq!(source.dialect().unwrap().declared()["file_version"], "1");
    assert_eq!(
        source.dialect().unwrap().declared()["program_version"],
        "1.0"
    );
    assert!(!source.attributes.contains_key("schema_version"));
    assert!(!source.attributes.contains_key("file_version"));

    // A schema outside the declared rows: the totality row, admitted with the
    // schema-4 vocabulary substituted, and the loss naming the substitution.
    let bytes = archive(&format!(
        "<Document SchemaVersion=\"5\" FileVersion=\"1\">{body}</Document>"
    ));
    let summary = FcstdCodec
        .inspect(
            &mut Cursor::new(&bytes),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .expect("FCStd inspection of an undeclared schema");
    assert_eq!(
        summary
            .dialects()
            .as_ref()
            .expect("FCStd inspection reports dialect layers")
            .primary()
            .dialect()
            .as_str(),
        "fcstd:unknown"
    );
    assert_eq!(
        summary
            .dialects()
            .as_ref()
            .expect("FCStd inspection reports dialect layers")
            .primary()
            .admission()
            .clone(),
        cadmpeg_core::dialect::Admission::Unverified {
            using: cadmpeg_core::dialect::Grammar::of(&crate::dialect::FcstdDialect::Schema4.id(),),
        }
    );

    let result = FcstdCodec
        .decode(
            &mut Cursor::new(bytes.clone()),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("container-only decode of an undeclared schema");
    assert_eq!(result.report().dialects(), summary.dialects());
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == unverified)
            .count(),
        1
    );
    let source = result.ir().source.as_ref().expect("source metadata");
    assert_eq!(source.dialect().unwrap().declared()["schema_version"], "5");
    assert!(!source
        .dialect()
        .unwrap()
        .declared()
        .contains_key("program_version"));

    // A full decode attempts the nearest declared strategy rather than
    // refusing on the discriminant, and reports the same match and loss.
    let result = decode(bytes);
    assert_eq!(result.report().dialects(), summary.dialects());
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == unverified)
            .count(),
        1
    );
    let source = result.ir().source.as_ref().expect("source metadata");
    assert_eq!(source.dialect().unwrap().declared()["schema_version"], "5");
}

/// A document that differs from a schema-4 document only in its declared
/// version decodes to the same model.
///
/// This is what separates an attempt from a label: the undeclared version runs
/// the schema-4 parse path, so the recovered content is byte-identical to the
/// schema-4 baseline while the identity, admission, and charged loss differ.
#[test]
fn an_undeclared_schema_version_alone_recovers_the_schema_four_content() {
    let baseline = decode(CORE_OPERATIONS.to_vec());
    let drifted = decode(rewrite_schema_version(CORE_OPERATIONS, "5"));

    let model = |result: &cadmpeg_ir::codec::DecodeResult| {
        json::to_string(&(&result.ir().geometry, &result.ir().model)).expect("serialize model")
    };
    assert_eq!(model(&drifted), model(&baseline));
    assert!(!drifted.ir().geometry.bodies.is_empty());

    assert_eq!(
        baseline
            .report()
            .dialects()
            .as_ref()
            .expect("FCStd decode reports dialect layers")
            .primary()
            .admission()
            .clone(),
        cadmpeg_core::dialect::Admission::Admitted
    );
    assert_eq!(
        drifted
            .report()
            .dialects()
            .as_ref()
            .expect("FCStd decode reports dialect layers")
            .primary()
            .admission()
            .clone(),
        cadmpeg_core::dialect::Admission::Unverified {
            using: cadmpeg_core::dialect::Grammar::of(&crate::dialect::FcstdDialect::Schema4.id(),),
        }
    );

    let unverified = crate::loss::FreecadLossCode::SourceDialectUnverified
        .note(String::new())
        .code;
    let charged = |result: &cadmpeg_ir::codec::DecodeResult| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == unverified)
            .count()
    };
    // The declared versions carry no dialect loss; only the drifted one does.
    assert_eq!(charged(&baseline), 0);
    assert_eq!(charged(&drifted), 1);
    // Schema 2 is excluded: it selects the `Features` vocabulary, which this
    // `Objects` document does not carry, so the version cannot be varied alone.
    // `schema_two_uses_the_feature_envelope_and_common_property_grammar` covers
    // that row on a document of its own.
    for version in ["3", "4"] {
        let declared = decode(rewrite_schema_version(CORE_OPERATIONS, version));
        assert_eq!(charged(&declared), 0, "schema {version} charged a loss");
        assert_eq!(
            declared
                .report()
                .dialects()
                .as_ref()
                .expect("FCStd decode reports dialect layers")
                .primary()
                .admission()
                .clone(),
            cadmpeg_core::dialect::Admission::Admitted
        );
    }
}

/// The attempt is self-limiting: an element vocabulary that does not fit still
/// fails, under an undeclared version exactly as under schema 4.
#[test]
fn a_structurally_alien_document_under_a_foreign_version_still_fails() {
    // The schema-2 `Features` vocabulary is alien to the `Objects` strategy the
    // undeclared version attempts, so the parse fails on the missing section.
    let alien = "<Features Count=\"0\"></Features><FeatureData Count=\"0\"></FeatureData>";
    for version in ["5", "4"] {
        let bytes = archive(&format!(
            "<Document SchemaVersion=\"{version}\" FileVersion=\"1\">{alien}</Document>"
        ));
        FcstdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect_err("alien element vocabulary must fail");
    }
}

mod techdraw;

mod topology_export;
