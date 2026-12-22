// SPDX-License-Identifier: Apache-2.0
//! Preserve the document uncertainty independently of topological tolerances.

use cadmpeg_ir::examples::unit_cube;

use crate::test_support::exchange::{decode_source, written_step};
use crate::StepSchema;

#[test]
fn context_keeps_document_accuracy_when_entity_tolerances_differ() {
    for document_tolerance in [1.0e-6, 0.025, 0.1] {
        let mut ir = unit_cube().expect("cube");
        ir.tolerances.linear = cadmpeg_ir::scalar::PositiveLength::new(document_tolerance)
            .expect("document tolerance");
        ir.geometry.edges[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.025);
        ir.geometry.vertices[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.04);
        ir.geometry.faces[0].tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.06);
        let bytes = written_step(&ir, StepSchema::Ap214).0;
        let decoded = decode_source(bytes);
        assert!((decoded.ir().tolerances.linear.get() - document_tolerance).abs() <= 1.0e-12);
    }
}
