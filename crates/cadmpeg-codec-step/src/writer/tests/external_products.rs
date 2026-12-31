// SPDX-License-Identifier: Apache-2.0
//! Product definitions whose shape is in another file.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use crate::loss::StepLossCode;
use crate::test_support::exchange::{decode_source, written_step};
use crate::test_support::{assert_valid, root_definition};
use crate::StepSchema;

const LINKING: [StepSchema; 5] = [
    StepSchema::Ap203Edition2,
    StepSchema::Ap214,
    StepSchema::Ap242Edition1,
    StepSchema::Ap242Edition2,
    StepSchema::Ap242Edition3,
];
const PART: &str = "test:model:product-definition#external";
const OCCURRENCES: [&str; 2] = [
    "test:model:occurrence#first",
    "test:model:occurrence#second",
];

fn placements() -> [Transform; 2] {
    [
        [
            [1.0, 0.0, 0.0, 10.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ],
        [
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 30.0],
        ],
    ]
    .map(|rows| Transform::affine(rows).expect("a rigid placement"))
}

fn assembly(document: ExternalDocument) -> CadIr {
    let mut ir = CadIr::empty();
    let id = ProductDefinitionId::mint(PART).expect("identity");
    let mut part = ProductDefinition::new(id.clone(), Storage::External(document));
    part.label = Some("Bolt".into());
    ir.model.product_definitions = vec![
        root_definition("test:model:product-definition#model", &OCCURRENCES),
        part,
    ];
    ir.model.occurrences = OCCURRENCES
        .into_iter()
        .zip(placements())
        .map(|(occurrence, placement)| {
            Occurrence::new(
                OccurrenceId::mint(occurrence).expect("identity"),
                id.clone(),
                Some(placement),
            )
        })
        .collect();
    ir
}

/// The storage of the part, and the placements of its occurrences by their
/// distance from the assembly origin.
fn decoded_part(step: String) -> (Storage, Vec<Transform>) {
    let decoded = decode_source(step);
    let ir = decoded.ir();
    assert_valid(ir);
    let part = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.label.as_deref() == Some("Bolt"))
        .expect("the part");
    assert!(ir.model.attributes.is_empty(), "{:#?}", ir.model.attributes);
    let mut placements = ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.prototype == part.id)
        .map(|occurrence| occurrence.transform.expect("a placement"))
        .collect::<Vec<_>>();
    placements.sort_by(|left, right| left.rows()[1][3].total_cmp(&right.rows()[1][3]));
    (part.storage.clone(), placements)
}

fn messages(report: &ExportReport, code: StepLossCode) -> Vec<&str> {
    report
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn an_external_part_keeps_its_file_and_its_placements() {
    let documents = [
        ExternalDocument::path("child.stp"),
        ExternalDocument {
            document_id: NonBlankString::new("4711"),
            version: NonBlankString::new("B.2"),
            ..ExternalDocument::path("../parts/child.stp")
        },
        ExternalDocument {
            version: NonBlankString::new("7"),
            ..ExternalDocument::path("C:\\parts\\é's part.prt")
        },
        ExternalDocument::path("https://example.invalid/parts/child.stp"),
    ];
    for schema in LINKING {
        for document in &documents {
            let (step, report) = written_step(&assembly(document.clone()), schema);
            for code in [
                StepLossCode::OccurrenceExternalProduct,
                StepLossCode::ExternalDocumentReduced,
                StepLossCode::OccurrenceNoWritableProduct,
            ] {
                assert!(messages(&report, code).is_empty(), "{schema:?} {code:?}");
            }
            let (storage, placed) = decoded_part(step);
            assert_eq!(storage, Storage::External(document.clone()), "{schema:?}");
            assert_eq!(placed, placements(), "{schema:?}");
        }
    }
}

#[test]
fn a_schema_without_external_files_keeps_the_placements_and_reports_the_link() {
    let ir = assembly(ExternalDocument::path("child.stp"));
    let (step, report) = written_step(&ir, StepSchema::Ap203Edition1);
    assert!(!step.contains("DOCUMENT_FILE"));
    let [loss] = messages(&report, StepLossCode::OccurrenceExternalProduct)[..] else {
        panic!("one loss: {:#?}", report.losses);
    };
    assert!(loss.contains("child.stp"));
    let (storage, placed) = decoded_part(step);
    assert_eq!(storage, Storage::Embedded);
    assert_eq!(placed, placements());
}

#[test]
fn the_facts_that_a_file_link_cannot_state_are_reported() {
    let object = ExternalDocument::path("other.FCStd").with_object("Box");
    let identity = ExternalDocument::document_id("urn:4711");
    for (document, path, code, named) in [
        (
            object,
            Some("other.FCStd"),
            StepLossCode::ExternalDocumentReduced,
            "Box",
        ),
        (
            identity,
            Some("urn:4711"),
            StepLossCode::ExternalDocumentReduced,
            "urn:4711",
        ),
        (
            ExternalDocument::default().with_object("BOLT"),
            None,
            StepLossCode::OccurrenceExternalProduct,
            "BOLT",
        ),
    ] {
        let (step, report) = written_step(&assembly(document), StepSchema::Ap214);
        let [loss] = messages(&report, code)[..] else {
            panic!("one loss: {:#?}", report.losses);
        };
        assert!(loss.contains(named), "{loss}");
        let (storage, placed) = decoded_part(step);
        let expected = path.map_or(Storage::Embedded, |path| {
            Storage::External(ExternalDocument::path(path))
        });
        assert_eq!(storage, expected);
        assert_eq!(placed, placements());
    }
}

#[test]
fn an_external_part_with_no_identity_is_not_written() {
    let mut ir = assembly(ExternalDocument::default());
    let (step, report) = written_step(&ir, StepSchema::Ap214);
    assert!(!step.contains("NEXT_ASSEMBLY_USAGE_OCCURRENCE"));
    assert_eq!(
        messages(&report, StepLossCode::OccurrenceNoWritableProduct).len(),
        1
    );

    for occurrence in &mut ir.model.occurrences {
        occurrence.suppressed = Some(true);
    }
    let report = written_step(&ir, StepSchema::Ap214).1;
    assert!(messages(&report, StepLossCode::OccurrenceNoWritableProduct).is_empty());
    assert_eq!(
        messages(&report, StepLossCode::OccurrenceSuppressedOmitted).len(),
        2
    );
}
