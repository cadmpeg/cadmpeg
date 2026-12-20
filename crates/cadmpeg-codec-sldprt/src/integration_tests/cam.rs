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

#[test]
fn a_member_that_states_no_setup_keeps_its_workpiece_box_native() {
    let mut payload = Vec::new();
    for (name, schema, body) in [
        ("MWBoundingBoxGeometry", 1_u16, {
            let bounds = [0.0_f64, 0.4, 0.0, 0.004, -0.35, 0.0];
            let body: Vec<u8> = bounds.into_iter().flat_map(f64::to_le_bytes).collect();
            body
        }),
        ("CToolCribStruct", 3, {
            let mut body = 6_u32.to_le_bytes().to_vec();
            body.extend([0xff, 0xfe, 0xff, 3]);
            for unit in "Box".encode_utf16() {
                body.extend(unit.to_le_bytes());
            }
            body
        }),
        ("MWTool", 12, {
            let mut body = [0; 6].to_vec();
            body.extend([0xff, 0xfe, 0xff, 3]);
            for unit in "T01".encode_utf16() {
                body.extend(unit.to_le_bytes());
            }
            body
        }),
        ("MWPost", 5, {
            let mut body = [0; 6].to_vec();
            body.extend([0xff, 0xfe, 0xff, 9]);
            for unit in "PostM.CTL".encode_utf16() {
                body.extend(unit.to_le_bytes());
            }
            body
        }),
    ] {
        payload.extend(u16::MAX.to_le_bytes());
        payload.extend(schema.to_le_bytes());
        payload.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        payload.extend(name.as_bytes());
        payload.extend(body);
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
    assert!(decoded.ir().process.setups.is_empty());
    assert!(decoded.ir().process.machines.is_empty());
    let codes: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect();
    let code = |code: crate::loss::SldprtLossCode| code.note("").code;
    for expected in [
        crate::loss::SldprtLossCode::CamMemberUnsupported,
        crate::loss::SldprtLossCode::CamPostNative,
        crate::loss::SldprtLossCode::CamToolsNative,
        crate::loss::SldprtLossCode::CamCribNative,
    ] {
        assert!(codes.contains(&code(expected)), "{expected:?}");
    }
    assert!(!codes.contains(&code(crate::loss::SldprtLossCode::CamClassAnchorAssumed)));
    let member = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == code(crate::loss::SldprtLossCode::CamMemberUnsupported))
        .expect("member note");
    assert!(member.message.contains("no setup record"));
    assert!(member.message.contains("0.4"));
}
