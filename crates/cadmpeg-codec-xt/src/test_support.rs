// SPDX-License-Identifier: Apache-2.0
//! Code-built transmit files for the codec tests.

use cadmpeg_parasolid::test_support::mesh::profile;
use cadmpeg_parasolid::test_support::transmit::{
    finish_transmit_stream, push_assembly, push_instance, push_transform, transferable_wire_stream,
    transmit_file_preamble, wrap_text_lines, InstanceNode, TRANSFERABLE_WIRE_TEXT,
};
use cadmpeg_parasolid::xt::encode::write_transmit_stream;

pub(crate) fn cube_stream() -> Vec<u8> {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    write_transmit_stream(&ir, &profile()).unwrap()
}

pub(crate) fn transmit_file(format: &str, newline: &str, stream: &[u8]) -> Vec<u8> {
    let mut bytes = transmit_file_preamble(format, newline);
    bytes.extend_from_slice(stream);
    bytes
}

pub(crate) fn cube_file() -> Vec<u8> {
    transmit_file("binary", "\n", &cube_stream())
}

pub(crate) fn text_file() -> Vec<u8> {
    transmit_file(
        "text",
        "\r\n",
        &wrap_text_lines(TRANSFERABLE_WIRE_TEXT, 80, "\r\n"),
    )
}

pub(crate) fn wire_file() -> Vec<u8> {
    transmit_file(
        "binary",
        "\n",
        &finish_transmit_stream(transferable_wire_stream()),
    )
}

pub(crate) fn assembly_file() -> Vec<u8> {
    let mut stream = transferable_wire_stream();
    push_assembly(&mut stream, true, 20, 21);
    push_instance(
        &mut stream,
        true,
        InstanceNode {
            xmt: 21,
            kind: 1,
            part: 2,
            transform: 22,
            assembly: 20,
            next_in_part: 23,
        },
    );
    push_transform(
        &mut stream,
        true,
        22,
        [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        [0.5, 0.0, -0.25],
        1.0,
        None,
    );
    push_instance(
        &mut stream,
        false,
        InstanceNode {
            xmt: 23,
            kind: 1,
            part: 2,
            transform: 1,
            assembly: 20,
            next_in_part: 1,
        },
    );
    transmit_file("binary", "\n", &finish_transmit_stream(stream))
}

pub(crate) fn place(
    ir: &mut cadmpeg_ir::document::CadIr,
    owner: Option<&cadmpeg_ir::ids::ProductDefinitionId>,
    occurrence: cadmpeg_ir::products::Occurrence,
) {
    let definitions = &mut ir.model.product_definitions;
    let index = match owner {
        Some(owner) => definitions
            .iter()
            .position(|definition| &definition.id == owner)
            .unwrap(),
        None => match definitions
            .iter()
            .position(cadmpeg_ir::products::ProductDefinition::is_root)
        {
            Some(index) => index,
            None => {
                definitions.push(cadmpeg_ir::products::ProductDefinition::root(
                    cadmpeg_ir::ids::ProductDefinitionId::mint("test:model:product#file").unwrap(),
                    cadmpeg_ir::products::ExternalDocument::default(),
                ));
                definitions.len() - 1
            }
        },
    };
    definitions[index].occurrences.push(occurrence.id.clone());
    ir.model.occurrences.push(occurrence);
}

pub(crate) fn owner<'a>(
    ir: &'a cadmpeg_ir::document::CadIr,
    occurrence: &cadmpeg_ir::ids::OccurrenceId,
) -> (&'a cadmpeg_ir::products::ProductDefinition, usize) {
    ir.model
        .product_definitions
        .iter()
        .find_map(|definition| {
            definition
                .occurrences
                .iter()
                .position(|id| id == occurrence)
                .map(|position| (definition, position))
        })
        .unwrap()
}

pub(crate) fn depth(
    ir: &cadmpeg_ir::document::CadIr,
    occurrence: &cadmpeg_ir::ids::OccurrenceId,
) -> usize {
    let mut depth = 0;
    let mut current = occurrence.clone();
    loop {
        let (definition, _) = owner(ir, &current);
        if definition.is_root() {
            return depth;
        }
        current = ir
            .model
            .occurrences
            .iter()
            .find(|row| row.prototype == definition.id)
            .unwrap()
            .id
            .clone();
        depth += 1;
    }
}
