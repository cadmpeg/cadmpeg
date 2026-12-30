// SPDX-License-Identifier: Apache-2.0
//! The construction groups and the parameters of a generated scope.

use super::push_reference_u64;
use super::record_archive::RecordArchive;
use crate::design::test_support::{parameter_owner_frame, parameter_record};

const GROUP_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
const OWNER_GUID: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";
const PARAMETER_GUID: &str = "7A6A3D31-BE74-4E19-9115-20642944C2E4";
const COMPANION_GUID: &str = "6CCF41D5-40BE-48ED-A834-18F3EAED6C57";
const INDEXED_HEADER: usize = 11;

pub(crate) fn append_group(
    records: &mut RecordArchive,
    scope: u32,
    group: u32,
    role: u32,
    member: u32,
) {
    append_group_with_locators(records, scope, group, role, member, [None; 2]);
}

pub(crate) fn append_group_with_locators(
    records: &mut RecordArchive,
    scope: u32,
    group: u32,
    role: u32,
    member: u32,
    locators: [Option<u32>; 2],
) {
    let mut body = vec![0; 10];
    body.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut body, u64::from(member));
    for locator in locators {
        match locator {
            Some(locator) => push_reference_u64(&mut body, u64::from(locator)),
            None => body.push(0),
        }
    }
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&(u64::from(role) << 32).to_le_bytes());
    body.extend_from_slice(&[0; 10]);
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&0.0_f64.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut body, u64::from(group + 2));
    body.extend_from_slice(&[1, 0, 0]);
    push_reference_u64(&mut body, u64::from(group + 1));
    body.push(0);
    push_reference_u64(&mut body, u64::from(scope));
    records.append((GROUP_GUID, 1), group, &body, &[]);
    for companion in [group + 1, group + 2] {
        records.append((COMPANION_GUID, 1), companion, &[0; 10], &[]);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Parameter {
    pub(crate) source_kind: &'static str,
    pub(crate) unit: &'static str,
    pub(crate) stated: f64,
    pub(crate) evaluated: f64,
}

pub(crate) fn append_parameter(
    records: &mut RecordArchive,
    scope: u32,
    owner: u32,
    ordinal: u32,
    parameter: Parameter,
) {
    let mut frame = parameter_owner_frame();
    for (at, record) in [
        (25, scope),
        (49, owner + 1),
        (68, scope),
        (82, owner + 2),
        (94, scope),
        (35, ordinal),
    ] {
        frame[at..at + 4].copy_from_slice(&record.to_le_bytes());
    }
    frame[40..48].copy_from_slice(&parameter.evaluated.to_le_bytes());
    records.append((OWNER_GUID, 0), owner, &frame[INDEXED_HEADER..], &[]);
    let frame = parameter_record(
        Some(owner),
        &format!("{} {}", parameter.stated, parameter.unit),
        parameter.source_kind,
        Some(parameter.unit),
        &format!("d{ordinal}"),
        parameter.evaluated,
    );
    let body = &frame[INDEXED_HEADER..];
    records.append((PARAMETER_GUID, 10), owner + 1, body, &[]);
    records.append((COMPANION_GUID, 1), owner + 2, &[0; 10], &[]);
}
