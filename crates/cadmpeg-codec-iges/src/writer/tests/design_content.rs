// SPDX-License-Identifier: Apache-2.0
//! Design content IGES has no place for is left out and reported; the shape
//! beside it is written (§3.4, Content the target cannot hold).

use super::partial::tetrahedron;
use crate::test_support::decode;
use crate::test_support::write_at;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::design::with_design_content;

use crate::IgesVersion;

fn tetrahedron_without_design_content() -> CadIr {
    let mut ir = tetrahedron();
    ir.model.attributes.clear();
    ir.model.presentation_layers.clear();
    ir
}

#[test]
fn a_solid_with_design_content_is_written_and_the_content_reported() {
    let mut ir = tetrahedron_without_design_content();
    with_design_content(&mut ir);

    let (report, bytes) = write_at(&ir, IgesVersion::V5_3);
    let omitted = report
        .losses
        .iter()
        .filter(|loss| loss.code.namespace() == "export")
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        omitted,
        [
            "the iges write does not represent model arena `attributes`: 1 record(s) omitted",
            "the iges write does not represent model arena `design.parameters`: 1 record(s) omitted",
        ]
    );
    let decoded = decode(bytes);
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 4);
}

#[test]
fn inactive_definition_is_not_double_reported_as_unwritable_deactivation() {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::model::product::{
        ExternalDocument, Occurrence, ProductDefinition, ProductDefinitionKind,
    };

    let mut ir = tetrahedron_without_design_content();
    let body_id = ir.geometry.bodies[0].id.clone();
    let root_id: ProductDefinitionId = "test:model:product#root".try_into().unwrap();
    let child_id: ProductDefinitionId = "test:model:product#inactive".try_into().unwrap();
    let occ_id: OccurrenceId = "test:model:occurrence#inactive".try_into().unwrap();
    let mut inactive = ProductDefinition::root(child_id.clone(), ExternalDocument::default());
    inactive.kind = Some(ProductDefinitionKind::Part);
    inactive.source_name = Some("InactivePart".to_owned());
    inactive.active = Some(false);
    inactive.bodies = vec![body_id];
    let mut root = ProductDefinition::root(root_id, ExternalDocument::default());
    root.occurrences = vec![occ_id.clone()];
    let occurrence = Occurrence::new(occ_id, child_id, None);
    ir.model.product_definitions = vec![inactive, root];
    ir.model.occurrences = vec![occurrence];
    ir.finalize();
    let (report, _) = write_at(&ir, IgesVersion::V5_3);
    let unwritable = cadmpeg_ir::codec::write::ListedExportLoss::ValueUnwritable
        .note("iges", "", ["x"])
        .expect("loss note")
        .code;
    assert!(
        !report.losses.iter().any(|loss| loss.code == unwritable),
        "unexpected duplicate unwritable-value loss ({unwritable:?}): {:#?}",
        report.losses
    );
}
