// SPDX-License-Identifier: Apache-2.0

use crate::native::attach::offset_store_trim_body_definition;
use crate::native::operation::{BodyOperand, Definition};

#[test]
fn nx_trim_body_rejects_mixed_store_and_target_alias_tools() {
    let body = (114, "nx:om-data-blocks-2:block#114".to_string());
    let operand = crate::native::features::FeatureOperationBodyOperand {
        id: "operand#0".to_string(),
        operation_label: "operation#0".to_string(),
        body_object_index: 114,
        body_reference_ordinal: 0,
        ordinal: 0,
        operand: crate::om::compact::LocatedCompactIndex {
            atom: crate::om::compact::CompactIndexAtom::from_wire(113, &[113]).unwrap(),
            offset: 0,
        },
        operand_data_block: Some("nx:om-data-blocks-2:block#113".to_string()),
        segment_body_bindings: Vec::new(),
    };
    let with_native_tools = |tools: &str| {
        Some(Definition::TrimBody {
            target: BodyOperand::local(vec![body.1.clone()], "nx:om-object-index#114".to_string()),
            tools: BodyOperand::Native(tools.to_string()),
        })
    };

    let mut mixed_store_operand = operand.clone();
    mixed_store_operand.operand_data_block = Some("nx:om-data-blocks-3:block#113".to_string());
    assert_eq!(
        offset_store_trim_body_definition(std::slice::from_ref(&body), &[&mixed_store_operand],),
        with_native_tools("nx:om-object-indices#113")
    );

    let mut duplicate_block_operand = operand.clone();
    duplicate_block_operand.operand.atom =
        crate::om::compact::CompactIndexAtom::read(&[112]).unwrap();
    assert_eq!(
        offset_store_trim_body_definition(
            std::slice::from_ref(&body),
            &[&operand, &duplicate_block_operand],
        ),
        with_native_tools("nx:om-object-indices#113,112")
    );

    let mut target_alias_operand = operand;
    target_alias_operand.operand.atom = crate::om::compact::CompactIndexAtom::read(&[115]).unwrap();
    target_alias_operand.operand_data_block = Some(body.1.clone());
    assert_eq!(
        offset_store_trim_body_definition(std::slice::from_ref(&body), &[&target_alias_operand],),
        with_native_tools("nx:om-object-indices#115")
    );
}

#[test]
fn nx_trim_body_checks_many_tools_for_distinct_indices_and_blocks() {
    let body = (114, "nx:om-data-blocks-2:block#114".to_string());
    let operand = |index: u32, block: u32| {
        let raw = [
            0x80 + u8::try_from(index >> 8).unwrap(),
            u8::try_from(index & 0xff).unwrap(),
        ];
        crate::native::features::FeatureOperationBodyOperand {
            id: format!("operand#{index}"),
            operation_label: "operation#0".to_string(),
            body_object_index: 114,
            body_reference_ordinal: 0,
            ordinal: 0,
            operand: crate::om::compact::LocatedCompactIndex {
                atom: crate::om::compact::CompactIndexAtom::read(&raw).unwrap(),
                offset: 0,
            },
            operand_data_block: Some(format!("nx:om-data-blocks-2:block#{block}")),
            segment_body_bindings: Vec::new(),
        }
    };
    let distinct = (200..200 + 4096)
        .map(|index| operand(index, index))
        .collect::<Vec<_>>();
    let tools = |operands: &[crate::native::features::FeatureOperationBodyOperand]| {
        let operands = operands.iter().collect::<Vec<_>>();
        match offset_store_trim_body_definition(std::slice::from_ref(&body), &operands) {
            Some(Definition::TrimBody { tools, .. }) => tools,
            other => panic!("unexpected trim definition {other:?}"),
        }
    };

    assert!(matches!(tools(&distinct), BodyOperand::Local { .. }));

    let mut repeated_index = distinct.clone();
    repeated_index.push(operand(200, 9000));
    assert!(matches!(tools(&repeated_index), BodyOperand::Native(_)));

    let mut repeated_block = distinct;
    repeated_block.push(operand(9000, 4295));
    assert!(matches!(tools(&repeated_block), BodyOperand::Native(_)));
}
