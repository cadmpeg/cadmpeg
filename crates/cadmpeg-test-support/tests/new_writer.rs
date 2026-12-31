// SPDX-License-Identifier: Apache-2.0
//! What a writer shows whose author knows nothing about configurations: the
//! documents and files that it gets wrong.

#![cfg(test)]

use std::collections::BTreeMap;
use std::sync::Mutex;

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth};
use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::target::DialectFree;
use cadmpeg_ir::codec::write::{
    ArenaCoverage, EditSupport, EncodeInput, Encoder, EncoderBackend, ExportBody,
    NativeDispositions, OutputNames, Outputs,
};
use cadmpeg_ir::ids::{BodyId, FormatId, ProductDefinitionId};
use cadmpeg_ir::products::Storage;

use cadmpeg_ir::queries::placed::placed_instances;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{CadIr, ExternalDocument, SourceMeta};
use cadmpeg_test_support::product_state::{
    definition, documents, occurrence, occurrence_path, ordered, shown,
};

type Placed = Vec<(BodyId, Transform)>;

/// A writer that gives `read` the document that the encode gives it.
struct NewWriter<const PER_FILE: bool> {
    read: fn(&CadIr) -> Placed,
    written: Mutex<Placed>,
}

impl<const PER_FILE: bool> EncoderBackend for NewWriter<PER_FILE> {
    const FORMAT: FormatId = cadmpeg_ir::format_id!("step");
    const NAME: &'static str = "new";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    const DEFINITION_PER_FILE: bool = PER_FILE;
    type Target = DialectFree;
    const TARGET: DialectFree = DialectFree;

    fn plan_resolved(
        &self,
        _: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        input: EncodeInput<'_>,
        (): (),
    ) -> Result<ExportBody, CodecError> {
        *self.written.lock().expect("one writer") = (self.read)(input.ir);
        Ok(ExportBody::synthesized(
            Vec::new(),
            input.ir,
            ArenaCoverage::Complete,
            NativeDispositions::written(),
        ))
    }
}

/// Reads the occurrences as the records state them.
fn records(ir: &CadIr) -> Placed {
    let definition = |id: &ProductDefinitionId| {
        (ir.model.product_definitions.iter())
            .find(|held| &held.id == id)
            .expect("a definition")
    };
    let root = (ir.model.product_definitions.iter())
        .find(|held| held.is_root())
        .expect("a root");
    let mut pending = vec![(root, Transform::identity())];
    let mut placed = Vec::new();
    while let Some((held, place)) = pending.pop() {
        placed.extend(held.bodies.iter().map(|body| (body.clone(), place)));
        for id in &held.occurrences {
            let occurrence = (ir.model.occurrences.iter())
                .find(|occurrence| &occurrence.id == id)
                .expect("an occurrence");
            if occurrence.suppressed == Some(true) {
                continue;
            }
            let step = occurrence.transform.unwrap_or_default();
            pending.push((
                definition(&occurrence.prototype),
                place.compose(step).expect("a finite placement"),
            ));
        }
    }
    placed
}

/// Reads the instances that the shared walk gives.
fn shared(ir: &CadIr) -> Placed {
    placed_instances(ir, &mut |_| {})
        .expect("places")
        .into_iter()
        .map(|instance| (instance.body.clone(), instance.placement))
        .collect()
}

/// The documents whose current product the writer does not show.
fn wrong(read: fn(&CadIr) -> Placed) -> Vec<&'static str> {
    documents()
        .into_iter()
        .filter(|stated| {
            let writer = NewWriter::<false> {
                read,
                written: Mutex::default(),
            };
            writer
                .plan(EncodeInput::new(&stated.ir, None))
                .expect("plans");
            let written = writer.written.into_inner().expect("one writer");
            ordered(written) != shown(&stated.current)
        })
        .map(|stated| stated.name)
        .collect()
}

#[test]
fn a_writer_that_reads_the_records() {
    assert_eq!(wrong(records), RECORDS);
}

#[test]
fn a_writer_that_reads_the_shared_walk() {
    assert_eq!(wrong(shared), SHARED);
}

/// The instance that a replaced sub-assembly held, by its path from the root.
const REPLACED: [&str; 3] = ["rig-1", "arm-1", "arm.tall"];

#[test]
fn a_path_into_a_replaced_sub_assembly_reaches_nothing() {
    let stated = documents()
        .into_iter()
        .find(|stated| stated.name == "a swapped sub-assembly")
        .expect("the document");
    let products = stated.ir.current_products();
    let old = REPLACED.map(occurrence);
    assert_eq!(products.at(&old.each_ref()), None);
    let new = ["rig-1", "arm-1", "alt.short"].map(occurrence);
    assert_eq!(
        products.at(&new.each_ref()).map(|held| held.prototype),
        Some(&definition("short"))
    );
}

/// The document of the encode states neither the instance nor an override of it.
#[test]
fn the_document_of_a_writer_holds_nothing_of_a_replaced_sub_assembly() {
    let stated = documents()
        .into_iter()
        .find(|stated| stated.name == "a swapped sub-assembly")
        .expect("the document");
    let writer = NewWriter::<false> {
        read: |ir| {
            let held = &ir.model.occurrences;
            assert!(held.iter().all(|held| held.overrides.is_empty()));
            assert!(held.iter().all(|held| held.id != occurrence(REPLACED[2])));
            let path = occurrence_path(&REPLACED);
            assert_eq!(ir.resolved_occurrences(&path, None), Ok(None));
            Vec::new()
        },
        written: Mutex::default(),
    };
    writer
        .plan(EncodeInput::new(&stated.ir, None))
        .expect("plans");
}

/// Each part of `ir` as a file of its own.
fn in_files(mut ir: CadIr) -> CadIr {
    for held in &mut ir.model.product_definitions {
        if held.storage == Storage::Embedded && !held.bodies.is_empty() {
            held.storage = Storage::File {
                document: ExternalDocument::default(),
                source: Some(SourceMeta::classified(
                    DialectLayers::of(DialectMatch::admitted(cadmpeg_core::dialect_id!(
                        "rhino:archive-80"
                    ))),
                    BTreeMap::new(),
                )),
            };
        }
    }
    ir
}

/// The files of a product with a swapped part: the root and the parts that the
/// current state shows.
#[test]
fn the_files_of_a_writer_with_one_definition_per_file() {
    let stated = documents()
        .into_iter()
        .find(|stated| stated.name == "swapped by the active configuration")
        .expect("the document");
    let ir = in_files(stated.ir);
    let writer = NewWriter::<true> {
        read: |_| Vec::new(),
        written: Mutex::default(),
    };
    let mut files: Vec<_> = writer
        .output_definitions(&ir)
        .into_iter()
        .flatten()
        .collect();
    let names = files
        .iter()
        .map(|id| {
            let name = NonBlankString::new(id.as_str().replace(['#', ':'], "-")).expect("a name");
            (id.clone(), name)
        })
        .collect::<OutputNames>();
    let plan = writer
        .plan(EncodeInput::new(&ir, None).with_outputs(Outputs::Named(&names)))
        .expect("plans");
    files.sort();
    let mut planned: Vec<_> = (plan.outputs().iter())
        .filter_map(|output| output.definition.clone())
        .collect();
    planned.sort();
    assert_eq!(planned, files);
    assert_eq!(files, FILES.map(definition));
}

const RECORDS: &[&str] = &["an unstated placement"];
const SHARED: &[&str] = &["an unstated placement"];
const FILES: [&str; 3] = ["long", "root", "short"];
