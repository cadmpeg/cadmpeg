// SPDX-License-Identifier: Apache-2.0
//! Parameters and formulas of a product graph.

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{Expression, Neutral, Node};
use cadmpeg_ir::design::parameter::ParameterDefinition;

use crate::decode::ModelingGraphScope;
use crate::formula::{transfer_parameters, FormulaTransfer};
use crate::native::CatiaNative;
use crate::test_support::test_product::{
    definition, entity, length, linked_identity, plain, stream, tag, with_list, with_text,
    ProductRecord, DOCUMENT,
};

/// A formula that reads the entity token `input` and drives the length 5.
fn relation(input: &[u8]) -> ProductRecord {
    let (mut record, head) = plain(3, "RelationExpFct", "RelationExpFct");
    record.payload = vec![
        tag("expression"),
        entity(4),
        tag("paramin"),
        0x82,
        0x81,
        0x05,
    ];
    record.payload.extend(input);
    record
        .payload
        .extend([0x81, tag("paramout"), 0x82, 0x81, 0x05]);
    record.payload.extend([entity(5), 0x81, 0xfe]);
    (record, head)
}

fn transfer(input: &[u8]) -> FormulaTransfer {
    let formula = with_text(
        plain(4, "Formula", "Formula"),
        "param",
        "(#1_ : #In LENGTH) : LENGTH",
    );
    let data = stream(vec![
        with_list(definition(2, "Frame", &[]), "_AttrForLiterals", &[7]),
        relation(input),
        with_text(formula, "body", "#1_"),
        length(5, "Hinge", 8.0),
        length(6, "Pin", 8.0),
        with_list(plain(7, "ParameterSet", "ParameterSet"), "Components", &[6]),
    ]);
    let native = CatiaNative::decode(&data);
    crate::test_support::with_service_context(|ctx| {
        let named = crate::native::named_records::NamedRecords::new(&data, &native);
        let kind = crate::V5DocumentKind::CatProduct;
        let product = crate::product::read(ctx, kind, &data, &named, &[])?;
        transfer_parameters(
            ctx,
            &named,
            &native,
            &ModelingGraphScope::Unresolved,
            product.as_ref(),
        )
    })
    .expect("transfer the parameters")
}

fn names(transfer: &FormulaTransfer) -> Vec<&str> {
    transfer
        .parameters
        .iter()
        .map(|parameter| parameter.name.as_str())
        .collect()
}

#[test]
fn a_formula_of_the_product_graph_transfers() {
    let transfer = transfer(&[entity(6)]);
    assert_eq!(names(&transfer), ["Hinge", "Pin"]);
    assert_eq!(transfer.untransferred_formula_count, 0);
    assert_eq!(transfer.unchecked_formula_count, 0);
    let [output, input] = transfer.parameters.as_slice() else {
        panic!("two parameters");
    };
    let reference = ParameterRef {
        target: RefTarget::Parameter(input.id.clone()),
        through: None,
    };
    assert_eq!(
        output.definition,
        ParameterDefinition::Expression(Expression::Neutral(Neutral(Node::Reference(reference))))
    );
}

/// The input has a descriptor. The number after it is zero, or equal to the
/// identity of the user's value 6, which transfers without a formula that reads
/// it.
#[test]
fn a_formula_that_reads_a_parameter_of_another_document_is_counted() {
    for number in [0, 6] {
        let mut input = linked_identity(DOCUMENT, 13, 9);
        input.pop();
        input.push(entity(number));
        let transfer = transfer(&input);
        assert_eq!(names(&transfer), ["Hinge", "Pin"]);
        assert_eq!(transfer.external_formula_count, 1);
        assert_eq!(transfer.untransferred_formula_count, 0);
    }
}
