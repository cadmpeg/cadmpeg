// SPDX-License-Identifier: Apache-2.0
//! A document written without its decode sidecar gives the same file and the
//! same losses from the decode and from its CADIR JSON, and each design
//! record that the file does not hold is named once.

use std::io::{Cursor, Write};

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::CadIr;

use crate::test_support::configuration_table::{
    property_target, root_record, string_cell, table_document, with_root_segment, ROOT_RECORD,
};
use crate::test_support::native_fixture::{add_empty_f3d_native, f3d_native};
use crate::F3dCodec;

/// A native design with a feature scope and a sketch.
const SKETCHED: &[u8] = include_bytes!("../../tests/golden/fixtures/design_sketch_constraints.f3d");

fn decode(archive: &[u8]) -> CadIr {
    F3dCodec
        .decode(
            &mut Cursor::new(archive.to_vec()),
            &DecodeOptions::default(),
        )
        .expect("F3D decode")
        .ir()
        .clone()
}

fn write(ir: &CadIr) -> (ExportReport, Vec<u8>) {
    let mut bytes = Vec::new();
    let report = F3dCodec
        .plan(EncodeInput::new(ir, None))
        .expect("F3D plan")
        .write_to(&mut bytes)
        .expect("F3D write");
    (report, bytes)
}

/// Writes `ir` directly and through CADIR JSON, and returns the report and
/// the file that both give.
fn written(ir: &CadIr) -> (ExportReport, Vec<u8>) {
    let json = ir.to_canonical_json().expect("CADIR serializes");
    let read = CadIr::from_json(&json).expect("CADIR deserializes");
    let (report, bytes) = write(ir);
    let (read_report, read_bytes) = write(&read);
    assert!(bytes == read_bytes, "direct and CADIR JSON output differ");
    assert_eq!(report.losses, read_report.losses);
    assert_eq!(report.notes, read_report.notes);
    (report, bytes)
}

/// The `arena.omitted` losses of `report` that name the arena `label`.
fn omissions<'a>(report: &'a ExportReport, label: &str) -> Vec<&'a str> {
    report
        .losses
        .iter()
        .filter(|loss| {
            loss.code.local_code() == "arena.omitted"
                && loss.message.contains(&format!("`{label}`"))
        })
        .map(|loss| loss.message.as_str())
        .collect()
}

/// The copied Design stream holds no feature scope and no sketch placement,
/// so it reads back no sketch: the write names each record of it, once.
fn assert_the_unheld_design_is_named_once(ir: &CadIr) {
    assert!(!ir.design.sketches.is_empty());
    let (report, bytes) = written(ir);
    let design = decode(&bytes).design;
    assert!(design.features.is_empty() && design.sketches.is_empty());
    let sketches = &ir.design.sketches;
    let entities = &ir.design.sketch_entities;
    let constraints = &ir.design.sketch_constraints;
    for (label, ids) in [
        (
            "design.scopes",
            ir.design
                .scopes
                .iter()
                .map(|scope| scope.definition.to_string())
                .collect::<Vec<_>>(),
        ),
        (
            "design.containers",
            ir.design
                .containers
                .iter()
                .map(|container| container.id().to_string())
                .collect(),
        ),
        (
            "design.features",
            ir.design
                .features
                .iter()
                .map(|feature| feature.id.to_string())
                .collect(),
        ),
        (
            "design.sketches",
            sketches
                .iter()
                .map(|sketch| sketch.id.to_string())
                .collect(),
        ),
        (
            "design.sketch_entities",
            entities
                .iter()
                .map(|entity| entity.id.to_string())
                .collect(),
        ),
        (
            "design.sketch_constraints",
            constraints
                .iter()
                .map(|constraint| constraint.id.to_string())
                .collect(),
        ),
    ] {
        let named = omissions(&report, label);
        assert_eq!(named.len(), 1, "{label}: {:#?}", report.losses);
        let (_, listed) = named[0].split_once("omitted: ").expect("the ids");
        let mut listed = listed.split(", ").collect::<Vec<_>>();
        let mut ids = ids.iter().map(String::as_str).collect::<Vec<_>>();
        listed.sort_unstable();
        ids.sort_unstable();
        assert_eq!(listed, ids, "{label}");
    }
}

#[test]
fn a_native_sketch_is_named_once_on_both_routes() {
    assert_the_unheld_design_is_named_once(&decode(SKETCHED));
}

#[test]
fn an_edited_native_sketch_is_named_once_on_both_routes() {
    let mut ir = decode(SKETCHED);
    let radius = ir
        .design
        .sketch_entities
        .iter_mut()
        .find_map(|entity| match &mut entity.definition {
            EntityDefinition::Free(PlanarCurve::Arc { radius, .. }) => Some(radius),
            _ => None,
        })
        .expect("an arc");
    *radius = cadmpeg_ir::scalar::PositiveLength::new(radius.get() + 5.0).expect("a radius");
    assert_the_unheld_design_is_named_once(&ir);
}

/// The table documents hold the rows, so no omission names them. The written
/// file holds no scope for a row to belong to, and the read back of the rows
/// names that once.
#[test]
fn a_native_table_is_written_and_not_omitted_on_both_routes() {
    let document = table_document(
        "1",
        &[("P", property_target("Part Number"))],
        &[
            ("a", "A", vec![("P", string_cell("A-1"))]),
            ("b", "B", vec![("P", string_cell("B-1"))]),
        ],
        &["a", "b"],
    );
    let mut zip = zip::ZipWriter::new_append(Cursor::new(SKETCHED.to_vec())).expect("an archive");
    zip.start_file(
        "FusionAssetName[Active]/DesignConfigurationTable.123.dsgcfg",
        crate::zip_write::file_options(zip::CompressionMethod::Stored),
    )
    .expect("a member");
    zip.write_all(&serde_json::to_vec(&document).expect("a document"))
        .expect("a member");
    let ir = decode(&with_root_segment(
        zip.finish().expect("an archive").into_inner(),
        root_record(*b"256", ROOT_RECORD, "1", "a"),
    ));
    let rows = &ir.design.configurations;
    assert_eq!(rows.len(), 2);
    let (report, bytes) = written(&ir);
    assert!(
        omissions(&report, "design.configurations").is_empty(),
        "{:#?}",
        report.losses
    );
    for row in rows {
        let named = report
            .losses
            .iter()
            .filter(|loss| loss.message.contains(row.id.as_str()))
            .collect::<Vec<_>>();
        assert!(
            matches!(named.as_slice(), [loss] if loss.message.contains("reads these configuration values differently")),
            "{named:#?}"
        );
    }
    let stored = |ir: &CadIr| {
        f3d_native(ir)
            .design_configurations
            .iter()
            .flat_map(crate::records::configuration::DesignConfiguration::tables)
            .flat_map(|table| table.rows.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(stored(&decode(&bytes)), stored(&ir));
}

/// A number has one zero (cadir-v11.md §2.5), and CADIR JSON writes it.
#[test]
fn a_negative_zero_is_written_as_the_zero_cadir_json_holds() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the unit cube");
    let point = ir
        .geometry
        .points
        .iter_mut()
        .find(|point| point.position().get().x == 0.0)
        .expect("a point on the plane x = 0");
    let at = point.position().get();
    point.set_position(FinitePoint3::new(Point3::new(-0.0, at.y, at.z)).expect("finite"));
    written(&ir);
}

/// The written Design stream holds the user parameters of the root scope,
/// also where it copies no native parameter record.
#[test]
fn a_parameter_outside_the_root_scope_is_named_beside_a_native_design_with_no_parameter() {
    let mut ir = decode(SKETCHED);
    ir.native = CadIr::empty().native;
    add_empty_f3d_native(&mut ir);
    let parameter = ir.design.parameters.remove(0);
    ir.design = CadIr::empty().design;
    ir.design
        .parameters
        .push(cadmpeg_ir::design::parameter::DesignParameter {
            scope: ProductDefinitionId::mint("test:model:product-definition#other").expect("an id"),
            owner: None,
            position: None,
            native_ref: None,
            ..parameter
        });
    let (report, _) = written(&ir);
    let named = report
        .losses
        .iter()
        .filter(|loss| loss.message.contains(ir.design.parameters[0].id.as_str()))
        .count();
    assert_eq!(named, 1, "{:#?}", report.losses);
}
