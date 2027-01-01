// SPDX-License-Identifier: Apache-2.0
//! A generated design whose one timeline item is an `EdgeFlange` before
//! version 4, with the wrapper of its edge.

use super::operand_records::{append_group, append_parameter, Parameter};
use super::push_reference_u64;
use super::record_archive::RecordArchive;

const OPERATION_GUID: &str = "7AFA0A65-B53C-472C-ACA4-5C7C0A65001C";
const WRAPPER_GUID: &str = "4A557CE2-375C-4F69-AA76-2403109F1491";
const EDGE_GUID: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";
const NESTED_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
const EDGE_ROLE: u32 = 0x08;
const SCOPE: u32 = 1500;
const WRAPPER: u32 = 1510;
const EDGE_GROUP: u32 = 1520;
/// The member of the edge group.
pub(crate) const EDGE_MEMBER: u32 = EDGE_GROUP + 3;
const HEIGHT_OWNER: u32 = 1530;
const FIRST_WIDTH_OWNER: u32 = 1540;
const SECOND_WIDTH_OWNER: u32 = 1550;

/// The distances in millimetres that the wrapper names.
#[derive(Clone, Copy)]
pub(crate) enum Width {
    FullEdge,
    Symmetric(f64),
    TwoSides([f64; 2]),
}

fn length(source_kind: &'static str, millimetres: f64) -> Parameter {
    Parameter {
        source_kind,
        unit: "mm",
        stated: millimetres,
        evaluated: millimetres / 10.0,
    }
}

fn operation() -> Vec<u8> {
    let mut body = vec![0; 9];
    body.push(1);
    body.extend_from_slice(&[0; 64]);
    body.extend_from_slice(&3_u32.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut body, u64::from(WRAPPER));
    body.push(0);
    body.extend_from_slice(&2_u32.to_le_bytes());
    body.push(0);
    push_reference_u64(&mut body, u64::from(HEIGHT_OWNER));
    body.extend_from_slice(&4_u32.to_le_bytes());
    body.extend_from_slice(&[0; 2]);
    body.extend_from_slice(&0.2_f64.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.push(0);
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.push(0);
    body.extend_from_slice(&[0; 8]);
    body.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut body, u64::from(EDGE_GROUP));
    body
}

fn wrapper(width: Width) -> Vec<u8> {
    let (owners, members, control) = match width {
        Width::FullEdge => ([None; 3], 1_u32, 0_u32),
        Width::Symmetric(_) => ([Some(FIRST_WIDTH_OWNER), None, None], 2, 1),
        Width::TwoSides(_) => (
            [None, Some(FIRST_WIDTH_OWNER), Some(SECOND_WIDTH_OWNER)],
            3,
            1,
        ),
    };
    let mut body = vec![0; 10];
    for owner in owners {
        match owner {
            Some(owner) => push_reference_u64(&mut body, u64::from(owner)),
            None => body.push(0),
        }
    }
    body.extend_from_slice(&members.to_le_bytes());
    body.extend_from_slice(&control.to_le_bytes());
    push_reference_u64(&mut body, u64::from(EDGE_GROUP));
    body.extend_from_slice(&[0; 4]);
    body.extend_from_slice(&[0; 2]);
    push_reference_u64(&mut body, u64::from(WRAPPER + 1));
    body.push(0);
    push_reference_u64(&mut body, u64::from(SCOPE));
    body
}

pub(crate) fn f3d_with_flange_width(smbh: &[u8], version: u32, width: Width) -> Vec<u8> {
    let owners = match width {
        Width::FullEdge => Vec::new(),
        Width::Symmetric(distance) => {
            vec![(FIRST_WIDTH_OWNER, length("EdgeWidth", distance))]
        }
        Width::TwoSides([first, second]) => vec![
            (FIRST_WIDTH_OWNER, length("EdgeWidth_1", first)),
            (SECOND_WIDTH_OWNER, length("EdgeWidth_2", second)),
        ],
    };
    let mut references = vec![WRAPPER, EDGE_GROUP, EDGE_MEMBER, HEIGHT_OWNER];
    references.extend(owners.iter().map(|(owner, _)| *owner));
    let mut records = RecordArchive::new();
    let class = (OPERATION_GUID, version);
    records.append_scope(class, SCOPE, &operation(), &references, "EdgeFlange");
    records.append((WRAPPER_GUID, 1), WRAPPER, &wrapper(width), &[]);
    records.append((NESTED_GUID, 1), WRAPPER + 1, &[0; 10], &[]);
    append_group(&mut records, SCOPE, EDGE_GROUP, EDGE_ROLE, EDGE_MEMBER);
    records.append((EDGE_GUID, 3), EDGE_MEMBER, &[0; 10], &[]);
    let height = length("FlangeHeight", 20.0);
    append_parameter(&mut records, SCOPE, HEIGHT_OWNER, 0, height);
    for ((owner, parameter), ordinal) in owners.into_iter().zip(1..) {
        append_parameter(&mut records, SCOPE, owner, ordinal, parameter);
    }
    records.finish(smbh, SCOPE)
}
