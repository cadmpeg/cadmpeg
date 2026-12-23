// SPDX-License-Identifier: Apache-2.0
//! Fixtures that more than one unit-test module builds.

use std::path::Path;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{ExternalDocument, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::decode::DecodeReport;
use cadmpeg_ir::{CadIr, DecodeSidecar, SourceFidelity};

/// A root definition that places a part stored in a file of its own.
pub(crate) fn two_file_assembly() -> CadIr {
    let id =
        |key: &str| ProductDefinitionId::try_from(format!("test:model:definition#{key}")).unwrap();
    let mut ir = CadIr::empty();
    let mut root = ProductDefinition::root(id("root"), ExternalDocument::default());
    let occurrence = OccurrenceId::try_from("test:model:occurrence#part".to_owned()).unwrap();
    root.occurrences.push(occurrence.clone());
    let part = ProductDefinition::new(
        id("part"),
        Storage::File {
            document: ExternalDocument::path("part.source"),
            source: json::from_value(cadmpeg_core::json!({
                "identity": {"kind": "unclassified", "format": "step"},
                "attributes": {},
            }))
            .unwrap(),
        },
    );
    ir.model.product_definitions = vec![root, part];
    ir.model
        .occurrences
        .push(Occurrence::new(occurrence, id("part"), None));
    ir
}

/// The text of a unit cube document whose first point does not read, then the
/// id of that point and the id of the next one.
pub(crate) fn cube_with_unreadable_point() -> (String, String, String) {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let given_up = ir.geometry.points[0].id.as_str().to_owned();
    let kept = ir.geometry.points[1].id.as_str().to_owned();
    let mut value = json::to_value(&ir).unwrap();
    value["geometry"]["points"][0]["position"] = cadmpeg_core::json!("not a point");
    (value.to_string(), given_up, kept)
}

/// The fidelity of a source with one annotation for each of `noted`.
pub(crate) fn source_fidelity(noted: &[&str]) -> SourceFidelity {
    let stream =
        cadmpeg_ir::annotations::StreamHandle::new(cadmpeg_ir::stream_name!("test:source"));
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    for &id in noted {
        annotations.note(
            cadmpeg_ir::ids::Identity::new(id).expect("identity grammar"),
            &stream,
            0,
            None,
        );
    }
    let mut fidelity = SourceFidelity::new(Sha256Digest::digest(b"source"));
    fidelity.annotations = annotations.build();
    fidelity
}

/// Writes the decode sidecar of the CADIR `text` at `path`, with an empty
/// design report and `fidelity`.
pub(crate) fn write_sidecar(path: &Path, text: &str, fidelity: SourceFidelity) {
    let report: DecodeReport = json::from_value(cadmpeg_core::json!({
        "identity": {"kind": "unclassified", "format": "test"},
        "transfer": {"kind": "design", "geometry_transferred": false},
        "coverage": {},
        "losses": [],
        "notes": [],
        "transfer_ledger": {"entries": []},
    }))
    .unwrap();
    let sidecar =
        DecodeSidecar::bind_sha256(Sha256Digest::digest(text.as_bytes()), report, fidelity);
    std::fs::write(
        cadmpeg_ir::decode_sidecar_path(path).unwrap(),
        sidecar.to_canonical_json().unwrap(),
    )
    .unwrap();
}
