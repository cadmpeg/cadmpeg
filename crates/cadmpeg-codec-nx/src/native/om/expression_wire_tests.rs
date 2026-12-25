// SPDX-License-Identifier: Apache-2.0
//! Byte identity for borrowed expression wires.

use super::{ExpressionDeclaration, ExpressionDeclarationWire, ExpressionWire, ParameterFormula};
use crate::test_support::test_wire::assert_borrowed_wire;

#[test]
fn expression_declaration_borrowed_wire_preserves_bytes() {
    let json = r#"{"id":"nx:om:expression-declaration#test","object_id":4,"record":"record","name":"p12_angle","parameter_index":12,"qualifier":"angle","literal":"literal","source_entry":"entry","source_offset":10}"#;
    assert_borrowed_wire::<ExpressionDeclaration, ExpressionDeclarationWire>(json);
}

#[test]
fn expression_borrowed_wire_preserves_bytes() {
    let json = r#"{"id":"nx:om:expression#test","object_id":4,"record":"record","declaration":"declaration","name":"p12_angle","parameter_index":12,"qualifier":"angle","unit":"millimeter","expression":"3.25","value":3.25,"source_entry":"entry","source_table":"table","source_offset":10}"#;
    assert_borrowed_wire::<ParameterFormula, ExpressionWire>(json);
}
