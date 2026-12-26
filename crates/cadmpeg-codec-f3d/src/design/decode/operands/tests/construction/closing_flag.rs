// SPDX-License-Identifier: Apache-2.0

use super::parse_construction_operand_group;
use crate::design::decode::operands::construction_groups::RecordFrame;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const GROUP: u32 = 355;
const SCOPE: u32 = 354;

fn reference(bytes: &mut Vec<u8>, record_index: u32) {
    bytes.push(1);
    bytes.extend_from_slice(&u64::from(record_index).to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
}

fn body_group(flags: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"325");
    bytes.extend_from_slice(&GROUP.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    reference(&mut bytes, GROUP + 3);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    reference(&mut bytes, 575);
    bytes.extend_from_slice(&DesignOperandRole::BODIES_B.raw().to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&155u32.to_le_bytes());
    bytes.extend_from_slice(&0.25f64.to_le_bytes());
    bytes.extend_from_slice(&155u32.to_le_bytes());
    reference(&mut bytes, GROUP + 2);
    bytes.extend_from_slice(flags);
    reference(&mut bytes, GROUP + 1);
    bytes.push(0);
    reference(&mut bytes, SCOPE);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"257");
    bytes.extend_from_slice(&GROUP.to_le_bytes());
    bytes
}

fn parse(
    flags: &[u8],
) -> Option<cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup> {
    let scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#354",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Extrude,
        SCOPE,
    )
    .unwrap();
    let header = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:group#355".into(),
        byte_offset: 0,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "325".to_owned(),
        )
        .unwrap(),
        record_index: GROUP,
    };
    parse_construction_operand_group(&body_group(flags), &scope, 0, &RecordFrame::from(&header))
        .complete()
}

#[test]
fn group_tail_keeps_its_closing_flag() {
    for (flags, closing_flag) in [
        (&[1, 0][..], false),
        (&[1, 1][..], true),
        (&[1, 1, 0][..], false),
        (&[1, 1, 1][..], true),
    ] {
        let group = parse(flags).expect("the group closes");
        assert_eq!(group.role(), DesignOperandRole::BODIES_B);
        assert!(group.frame.variant);
        assert_eq!(group.frame.closing_flag, closing_flag);
        let losses =
            crate::design::decode::operands::construction_groups::construction_closing_flag_losses(
                std::slice::from_ref(&group),
            );
        if group.frame.closing_flag {
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::ConstructionClosingFlagAssumed.kind()
            );
            assert!(losses[0]
                .message
                .contains("assumes the flag does not change operation semantics"));
        } else {
            assert!(losses.is_empty());
        }
        assert_eq!(
            group
                .members()
                .iter()
                .map(|member| member.value)
                .collect::<Vec<_>>(),
            [GROUP + 3]
        );
    }
}
