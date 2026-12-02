// SPDX-License-Identifier: Apache-2.0
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

#[test]
fn unread_cam_members_keep_primary_geometry_and_report_each_member() {
    let source = sldprt_with_body(&triangle_body());
    let decode = |bytes| {
        EditableDecodeResult::from(
            SldprtCodec
                .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
                .unwrap(),
        )
    };
    let baseline = decode(native_envelope_fixture(&source));
    let mut bytes = source;
    for name in ["ThirdPty/GSSLMachineWorks", "ThirdPty/GSSLCAMWorksPDM"] {
        bytes.extend(make_block(0x43, name, &[0xff, 0xff, 1]));
    }
    let decoded = decode(native_envelope_fixture(&bytes));
    assert_eq!(decoded.ir().geometry, baseline.ir().geometry);
    assert_eq!(decoded.ir().model, baseline.ir().model);
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code
                    == crate::loss::SldprtLossCode::CamMemberUnsupported
                        .note("")
                        .code
            })
            .count(),
        2
    );
}

#[test]
fn relative_stock_keeps_each_offset_with_a_named_side_order_assumption() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::process::stock::StockRule;
    let mut payload = Vec::new();
    for (name, schema) in [("MWMachine", 5_u16), ("MWConfiguration", 3)] {
        payload.extend(u16::MAX.to_le_bytes());
        payload.extend(schema.to_le_bytes());
        payload.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        payload.extend(name.as_bytes());
    }
    payload.extend([0; 8]);
    payload.extend([0xff, 0xfe, 0xff, 4]);
    for unit in "Mill".encode_utf16() {
        payload.extend(unit.to_le_bytes());
    }
    for (name, schema) in [("MWSetup", 5_u16), ("MWWorkpieceOffset", 1)] {
        payload.extend(u16::MAX.to_le_bytes());
        payload.extend(schema.to_le_bytes());
        payload.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        payload.extend(name.as_bytes());
    }
    payload.extend(1_u16.to_le_bytes());
    for value in [0.001_f64, 0.002, 0.003, 0.004, 0.005, 0.006] {
        payload.extend(value.to_le_bytes());
    }
    let mut bytes = sldprt_with_body(&triangle_body());
    bytes.extend(make_block(0x43, "ThirdPty/GSSLMachineWorks", &payload));
    let decoded = EditableDecodeResult::from(
        SldprtCodec
            .decode(
                &mut Cursor::new(native_envelope_fixture(&bytes)),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    assert_eq!(decoded.ir().process.setups.len(), 1);
    assert_eq!(decoded.ir().process.machines.len(), 1);
    assert_eq!(
        decoded.ir().process.machines[0].name.as_deref(),
        Some("Mill")
    );
    assert_eq!(
        decoded.ir().process.setups[0].machine.as_ref(),
        Some(&decoded.ir().process.machines[0].id)
    );
    let stock = decoded.ir().process.setups[0]
        .stock
        .as_ref()
        .unwrap()
        .value
        .as_ref()
        .unwrap();
    let StockRule::Relative(offsets) = stock else {
        panic!("relative stock")
    };
    let literal =
        |value: &Option<cadmpeg_ir::process::ProcessDimension<cadmpeg_ir::scalar::Length>>| {
            let Some(Dimension::Literal(value)) = value else {
                panic!("literal offset")
            };
            value.get()
        };
    assert_eq!(offsets.low.each_ref().map(literal), [2., 4., 6.]);
    assert_eq!(offsets.high.each_ref().map(literal), [1., 3., 5.]);
    let code = crate::loss::SldprtLossCode::CamStockSideOrderAssumed
        .note("")
        .code;
    assert!(decoded.report().losses.iter().any(|loss| loss.code == code));
}
