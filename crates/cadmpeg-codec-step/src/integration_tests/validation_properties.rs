// SPDX-License-Identifier: Apache-2.0
//! Declared measures written as geometric validation properties and read
//! back: the NIST MBE PMI STEP specimens in `corpus/nist-pmi/step`, and
//! synthetic measures without a validation property form.

use std::io::Cursor;
use std::path::Path;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::declared_measures::{
    DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{BodyId, DeclaredMeasureId, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::transform::Transform;
use cadmpeg_test_support::polyhedron::{box_faces, polyhedron};

use crate::export::write_step;
use crate::loss::StepLossCode;
use crate::{StepCodec, StepSchema, StepWriteOptions};

const SPECIMENS: [&str; 8] = [
    "nist_ctc_01_asme1_ap242-e1.stp",
    "nist_ctc_02_asme1_ap242-e2.stp",
    "nist_ctc_03_asme1_ap242-e2.stp",
    "nist_ctc_04_asme1_ap242-e1.stp",
    "nist_ctc_05_asme1_ap242-e1.stp",
    "nist_ftc_06_asme1_ap242-e2.stp",
    "nist_ftc_07_asme1_ap242-e2.stp",
    "nist_ftc_10_asme1_ap242-e2.stp",
];

/// Two coordinates or values agree within this fraction of their size. A
/// Part 21 real keeps the f64 to its last digits; the bound covers the
/// rounding of the text form.
const RELATIVE_TOLERANCE: f64 = 1.0e-12;

fn read(bytes: Vec<u8>) -> CadIr {
    StepCodec::default()
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
        .ir()
        .clone()
}

fn write(ir: &CadIr) -> (Vec<u8>, Vec<LossNote>) {
    write_in(ir, StepSchema::Ap242Edition3)
}

fn write_in(ir: &CadIr, schema: StepSchema) -> (Vec<u8>, Vec<LossNote>) {
    let mut output = Vec::new();
    let report = write_step(ir, &mut output, schema, &StepWriteOptions::default()).expect("write");
    (output, report.losses)
}

fn named(losses: &[LossNote], code: StepLossCode) -> Vec<&str> {
    let mut named: Vec<&str> = losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    named.sort_unstable();
    named
}

fn agree(left: f64, right: f64) -> bool {
    (left - right).abs() <= RELATIVE_TOLERANCE * left.abs().max(right.abs()).max(1.0)
}

fn same_quantity(left: &DeclaredQuantity, right: &DeclaredQuantity) -> bool {
    use DeclaredQuantity::{
        SheetArea, SheetCentroid, SolidArea, SolidCentroid, Volume, WettedArea,
    };
    match (left, right) {
        (Volume { value: a }, Volume { value: b })
        | (SolidArea { value: a }, SolidArea { value: b })
        | (WettedArea { value: a }, WettedArea { value: b })
        | (SheetArea { value: a }, SheetArea { value: b }) => agree(a.get(), b.get()),
        (SolidCentroid { value: a }, SolidCentroid { value: b })
        | (SheetCentroid { value: a }, SheetCentroid { value: b }) => {
            let (a, b) = (a.get(), b.get());
            agree(a.x, b.x) && agree(a.y, b.y) && agree(a.z, b.z)
        }
        _ => false,
    }
}

/// The names of the bodies that `measure` targets in `ir`, sorted.
fn target_names<'a>(ir: &'a CadIr, measure: &DeclaredMeasure) -> Vec<Option<&'a str>> {
    let DeclaredTarget::Bodies { bodies } = &measure.target else {
        return Vec::new();
    };
    let mut names: Vec<Option<&str>> = bodies
        .iter()
        .map(|body| {
            ir.geometry
                .bodies
                .iter()
                .find(|candidate| candidate.id == *body)
                .and_then(|candidate| candidate.name.as_deref())
        })
        .collect();
    names.sort_unstable();
    names
}

/// Whether `read` of `reread` reads back as `written` of `source`: the same
/// quantity, label and basis, and a target of the same kind over as many
/// bodies with the same names.
fn same_measure(
    source: &CadIr,
    written: &DeclaredMeasure,
    reread: &CadIr,
    read: &DeclaredMeasure,
) -> bool {
    let target = match (&written.target, &read.target) {
        (DeclaredTarget::Definition { .. }, DeclaredTarget::Definition { .. }) => true,
        (DeclaredTarget::Bodies { bodies: a }, DeclaredTarget::Bodies { bodies: b }) => {
            a.len() == b.len() && target_names(source, written) == target_names(reread, read)
        }
        _ => false,
    };
    target
        && same_quantity(&written.quantity, &read.quantity)
        && written.label == read.label
        && written.basis == read.basis
}

/// Every declared measure of a specimen is either written and read back as
/// the same measure, or named in one `validation.declared-measure-not-written`
/// loss.
#[test]
fn the_validation_properties_of_each_specimen_read_back() {
    let mut written_bodies = 0;
    for name in SPECIMENS {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/nist-pmi/step")
            .join(name);
        let source = read(std::fs::read(&path).expect("read specimen"));
        let (bytes, losses) = write(&source);
        let not_written: Vec<&LossNote> = losses
            .iter()
            .filter(|loss| loss.code == StepLossCode::DeclaredMeasureNotWritten.kind())
            .collect();
        assert!(
            !losses
                .iter()
                .any(|loss| loss.message.contains("`declared_measures`")),
            "{name}: {losses:?}"
        );
        let reread_ir = read(bytes);
        let mut reread = reread_ir.model.declared_measures.clone();
        let mut written = 0;
        for measure in &source.model.declared_measures {
            if not_written
                .iter()
                .any(|loss| loss.message.contains(measure.id.as_str()))
            {
                assert!(
                    !matches!(measure.target, DeclaredTarget::Definition { .. }),
                    "{name}: {} of a written product definition is not written",
                    measure.id
                );
                continue;
            }
            written += 1;
            if matches!(measure.target, DeclaredTarget::Bodies { .. }) {
                written_bodies += 1;
            }
            let found = reread
                .iter()
                .position(|candidate| same_measure(&source, measure, &reread_ir, candidate))
                .unwrap_or_else(|| panic!("{name}: {} is not read back", measure.id));
            reread.remove(found);
        }
        assert!(reread.is_empty(), "{name}: extra measures {reread:?}");
        assert_eq!(
            written + not_written.len(),
            source.model.declared_measures.len(),
            "{name}"
        );
    }
    assert!(written_bodies > 0);
}

fn measure(id: &str, target: DeclaredTarget, basis: Option<MeasureBasis>) -> DeclaredMeasure {
    let measure = DeclaredMeasure::new(
        DeclaredMeasureId::mint(id).expect("identity"),
        target,
        DeclaredQuantity::Volume {
            value: FiniteReal::new(1.0).expect("finite"),
        },
    );
    match basis {
        Some(basis) => measure.with_basis(basis),
        None => measure,
    }
}

/// A measure whose basis or target has no validation property form stays
/// out of the file and is named.
#[test]
fn a_measure_without_a_validation_property_form_is_named() {
    let mut ir = unit_cube().expect("unit cube");
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.declared_measures = vec![
        measure(
            "synthetic:test:declared_measure#cache",
            DeclaredTarget::Bodies {
                bodies: vec![body.clone()],
            },
            Some(MeasureBasis::Cache),
        ),
        measure(
            "synthetic:test:declared_measure#none",
            DeclaredTarget::Bodies { bodies: vec![body] },
            None,
        ),
        measure(
            "synthetic:test:declared_measure#unresolved",
            DeclaredTarget::Unresolved,
            Some(MeasureBasis::Validation),
        ),
    ];
    let (bytes, losses) = write(&ir);
    let mut named: Vec<&str> = losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::DeclaredMeasureNotWritten.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    named.sort_unstable();
    assert_eq!(
        named,
        [
            "declared measure 'synthetic:test:declared_measure#cache' is not written as a \
             geometric validation property: its basis is not a validation value",
            "declared measure 'synthetic:test:declared_measure#none' is not written as a \
             geometric validation property: its basis is not a validation value",
            "declared measure 'synthetic:test:declared_measure#unresolved' is not written as \
             a geometric validation property: its target does not resolve to bodies",
        ]
    );
    let text = String::from_utf8(bytes).expect("UTF-8");
    assert!(!text.contains("geometric validation property"));
}

/// A measure of the bodies of a document without product structure is
/// written on the document's product definition and reads back, also
/// without a label.
#[test]
fn a_measure_of_the_bodies_of_a_document_reads_back() {
    let mut ir = unit_cube().expect("unit cube");
    let body = ir.geometry.bodies[0].id.clone();
    let written = measure(
        "synthetic:test:declared_measure#volume",
        DeclaredTarget::Bodies { bodies: vec![body] },
        Some(MeasureBasis::Validation),
    );
    ir.model.declared_measures = vec![written.clone()];
    let (bytes, losses) = write(&ir);
    assert!(
        named(&losses, StepLossCode::DeclaredMeasureNotWritten).is_empty(),
        "{losses:?}"
    );
    let reread = read(bytes);
    let [read_back] = reread.model.declared_measures.as_slice() else {
        panic!("one measure: {:?}", reread.model.declared_measures);
    };
    assert!(
        same_measure(&ir, &written, &reread, read_back),
        "{read_back:?}"
    );
    assert_eq!(read_back.label, None);
}

#[test]
fn a_placed_body_or_an_ap203_edition_1_file_takes_no_measure() {
    let mut ir = unit_cube().expect("unit cube");
    let body = ir.geometry.bodies[0].id.clone();
    ir.model.declared_measures = vec![measure(
        "synthetic:test:declared_measure#volume",
        DeclaredTarget::Bodies { bodies: vec![body] },
        Some(MeasureBasis::Validation),
    )];
    let (_, losses) = write_in(&ir, StepSchema::Ap203Edition1);
    assert_eq!(
        named(&losses, StepLossCode::DeclaredMeasureNotWritten),
        ["declared measure 'synthetic:test:declared_measure#volume' is not written as a geometric validation property: AP203 edition 1 has no geometric validation property"]
    );
    ir.geometry.bodies[0].transform = Some(
        Transform::affine([
            [1.0, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("rigid translation"),
    );
    let (_, losses) = write(&ir);
    assert_eq!(
        named(&losses, StepLossCode::DeclaredMeasureNotWritten),
        ["declared measure 'synthetic:test:declared_measure#volume' is not written as a geometric validation property: a target body is written in a placement"]
    );
}

#[test]
fn a_state_or_an_unwritten_definition_takes_no_measure() {
    let mut ir = unit_cube().expect("unit cube");
    ir.model.declared_measures = vec![measure(
        "synthetic:test:declared_measure#definition",
        DeclaredTarget::Definition {
            definition: ProductDefinitionId::mint("synthetic:test:product_definition#absent")
                .expect("identity"),
        },
        Some(MeasureBasis::Validation),
    )];
    let (_, losses) = write(&ir);
    assert_eq!(
        named(&losses, StepLossCode::DeclaredMeasureNotWritten),
        ["declared measure 'synthetic:test:declared_measure#definition' is not written as a geometric validation property: its product definition is not written"]
    );
}

#[test]
fn the_precision_of_a_written_measure_is_named() {
    let mut ir = unit_cube().expect("unit cube");
    let body = ir.geometry.bodies[0].id.clone();
    let mut written = measure(
        "synthetic:test:declared_measure#volume",
        DeclaredTarget::Bodies { bodies: vec![body] },
        Some(MeasureBasis::Validation),
    );
    written.precision = NonNegativeReal::new(0.01);
    ir.model.declared_measures = vec![written];
    let (_, losses) = write(&ir);
    assert_eq!(
        named(&losses, StepLossCode::DeclaredMeasurePrecisionOmitted).len(),
        1,
        "{losses:?}"
    );
}

/// A unit cube named `first`, and a cube of side 3 named `second` that is a
/// sheet body, in a document that states no product structure.
fn solid_and_sheet() -> CadIr {
    let mut ir = unit_cube().expect("unit cube");
    let second = polyhedron(
        &[
            [20.0, 0.0, 0.0],
            [23.0, 0.0, 0.0],
            [23.0, 3.0, 0.0],
            [20.0, 3.0, 0.0],
            [20.0, 0.0, 3.0],
            [23.0, 0.0, 3.0],
            [23.0, 3.0, 3.0],
            [20.0, 3.0, 3.0],
        ],
        &box_faces([0, 1, 2, 3, 4, 5, 6, 7])
            .iter()
            .map(<[usize; 4]>::as_slice)
            .collect::<Vec<_>>(),
    )
    .expect("second cube");
    ir.geometry.bodies.extend(second.geometry.bodies);
    ir.geometry.regions.extend(second.geometry.regions);
    ir.geometry.shells.extend(second.geometry.shells);
    ir.geometry.faces.extend(second.geometry.faces);
    ir.geometry.loops.extend(second.geometry.loops);
    ir.geometry.coedges.extend(second.geometry.coedges);
    ir.geometry.edges.extend(second.geometry.edges);
    ir.geometry.vertices.extend(second.geometry.vertices);
    ir.geometry.points.extend(second.geometry.points);
    ir.geometry.curves.extend(second.geometry.curves);
    ir.geometry.surfaces.extend(second.geometry.surfaces);
    ir.geometry.bodies[0].name = Some("first".to_owned());
    ir.geometry.bodies[1].name = Some("second".to_owned());
    ir.geometry.bodies[1].kind = BodyKind::Sheet;
    ir
}

/// A measure of each of two bodies names its own body, also a sheet body
/// whose items a representation related to the solid's holds.
#[test]
fn a_measure_of_each_of_two_bodies_names_its_own_body() {
    let mut ir = solid_and_sheet();
    let first = ir.geometry.bodies[0].id.clone();
    let second = ir.geometry.bodies[1].id.clone();
    let mut sheet = measure(
        "synthetic:test:declared_measure#sheet",
        DeclaredTarget::Bodies {
            bodies: vec![second],
        },
        Some(MeasureBasis::Validation),
    );
    sheet.quantity = DeclaredQuantity::SheetArea {
        value: FiniteReal::new(54.0).expect("finite"),
    };
    let measures = vec![
        measure(
            "synthetic:test:declared_measure#solid",
            DeclaredTarget::Bodies {
                bodies: vec![first],
            },
            Some(MeasureBasis::Validation),
        ),
        sheet,
    ];
    ir.model.declared_measures.clone_from(&measures);
    let (bytes, losses) = write(&ir);
    assert!(
        named(&losses, StepLossCode::DeclaredMeasureNotWritten).is_empty(),
        "{losses:?}"
    );
    let reread = read(bytes);
    assert_eq!(reread.model.declared_measures.len(), 2);
    for written in &measures {
        assert!(
            reread
                .model
                .declared_measures
                .iter()
                .any(|candidate| same_measure(&ir, written, &reread, candidate)),
            "{} is not read back: {:?}",
            written.id,
            reread.model.declared_measures
        );
    }
}

/// A measure of the one product definition of a document that states no
/// product structure is written on the document's product definition.
#[test]
fn a_measure_of_the_document_definition_reads_back() {
    let mut ir = unit_cube().expect("unit cube");
    let [definition] = ir.model.product_definitions.as_slice() else {
        panic!("one document definition");
    };
    let written = measure(
        "synthetic:test:declared_measure#document",
        DeclaredTarget::Definition {
            definition: definition.id.clone(),
        },
        Some(MeasureBasis::Validation),
    );
    ir.model.declared_measures = vec![written.clone()];
    let (bytes, losses) = write(&ir);
    assert!(
        named(&losses, StepLossCode::DeclaredMeasureNotWritten).is_empty(),
        "{losses:?}"
    );
    let reread = read(bytes);
    let [read_back] = reread.model.declared_measures.as_slice() else {
        panic!("one measure: {:?}", reread.model.declared_measures);
    };
    assert!(
        same_measure(&ir, &written, &reread, read_back),
        "{read_back:?}"
    );
}

#[test]
fn bodies_of_no_one_definition_or_no_body_take_no_measure() {
    let mut ir = solid_and_sheet();
    let first = ir.geometry.bodies[0].id.clone();
    let second = ir.geometry.bodies[1].id.clone();
    let definition = |name: &str, body: &BodyId| {
        let mut product = ProductDefinition::new(
            ProductDefinitionId::mint(format!("synthetic:test:product_definition#{name}"))
                .expect("identity"),
            Storage::Embedded,
        );
        product.kind = Some(ProductDefinitionKind::Part);
        product.label = Some(name.to_owned());
        product.bodies = vec![body.clone()];
        product
    };
    ir.model.product_definitions = vec![definition("a", &first), definition("b", &second)];
    ir.model.declared_measures = vec![
        measure(
            "synthetic:test:declared_measure#both",
            DeclaredTarget::Bodies {
                bodies: vec![first, second],
            },
            Some(MeasureBasis::Validation),
        ),
        measure(
            "synthetic:test:declared_measure#empty",
            DeclaredTarget::Bodies { bodies: Vec::new() },
            Some(MeasureBasis::Validation),
        ),
    ];
    let (_, losses) = write(&ir);
    assert_eq!(
        named(&losses, StepLossCode::DeclaredMeasureNotWritten),
        [
            "declared measure 'synthetic:test:declared_measure#both' is not written as a \
             geometric validation property: its bodies are not the bodies of one product \
             definition",
            "declared measure 'synthetic:test:declared_measure#empty' is not written as a \
             geometric validation property: its target does not resolve to bodies",
        ]
    );
}

#[test]
fn an_absent_body_takes_no_measure() {
    let mut ir = unit_cube().expect("unit cube");
    ir.model.declared_measures = vec![measure(
        "synthetic:test:declared_measure#absent",
        DeclaredTarget::Bodies {
            bodies: vec![BodyId::mint("synthetic:test:body#absent").expect("identity")],
        },
        Some(MeasureBasis::Validation),
    )];
    let (_, losses) = write(&ir);
    assert_eq!(
        named(&losses, StepLossCode::DeclaredMeasureNotWritten),
        [
            "declared measure 'synthetic:test:declared_measure#absent' is not written as a \
          geometric validation property: a target body is not written"
        ]
    );
}
