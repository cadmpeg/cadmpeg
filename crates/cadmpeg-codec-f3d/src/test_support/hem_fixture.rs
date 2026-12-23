// SPDX-License-Identifier: Apache-2.0
//! A generated design whose one timeline item is a `Hem`.

use super::operand_records::{append_group, append_parameter, Parameter};
use super::push_reference_u64;
use super::record_archive::RecordArchive;
use super::sheet_metal_fixture::{append_settings, SCOPE, SETTINGS};
use super::sheet_metal_rule::Rule;

const OPERATION_GUID: &str = "7AFA0A65-B53C-472C-ACA4-5C7C0A65001C";
const EDGE_GUID: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";
const WRAPPER_GUID: &str = "4A557CE2-375C-4F69-AA76-2403109F1491";
const EDGE_ROLE: u32 = 0x08;
const AGGREGATE_ROLE: u32 = 0x43;
const EDGE_GROUP: u32 = 1520;
const AGGREGATE_GROUP: u32 = 1530;
const WRAPPER: u32 = 1540;
const FIRST_OWNER: u32 = 1600;

/// The controls of the hem. Lengths are in millimetres.
#[derive(Clone, Copy)]
pub(crate) struct Hem {
    pub(crate) version: u32,
    /// Whether the scope is registered under another type.
    pub(crate) other_type: bool,
    /// Whether the frame names its result and stores a zero separator, which
    /// does not close in the grammar of its version.
    pub(crate) unclosed: bool,
    pub(crate) position: u32,
    pub(crate) flipped: bool,
    pub(crate) form: u32,
    pub(crate) degrees: Option<f64>,
    pub(crate) gap: Option<f64>,
    pub(crate) length: Option<f64>,
    pub(crate) radius: Option<f64>,
    pub(crate) setback: Option<f64>,
}

impl Hem {
    /// The parameters in the order of the owner slots.
    fn parameters(self) -> [Option<Parameter>; 5] {
        let length = |source_kind, millimetres: Option<f64>| {
            millimetres.map(|stated| Parameter {
                source_kind,
                unit: "mm",
                stated,
                evaluated: stated / 10.0,
            })
        };
        [
            self.degrees.map(|stated| Parameter {
                source_kind: "HemAngle",
                unit: "deg",
                stated,
                evaluated: stated.to_radians(),
            }),
            length("HemGap", self.gap),
            length("HemLength", self.length),
            length("HemRadius", self.radius),
            length("HemSetback", self.setback),
        ]
    }
}

/// An archive whose one timeline item is `hem`.
pub(crate) fn f3d_with_hem(smbh: &[u8], hem: Hem) -> Vec<u8> {
    let rule = Rule::new(1);
    let mut references = vec![
        SETTINGS,
        EDGE_GROUP,
        EDGE_GROUP + 3,
        AGGREGATE_GROUP,
        AGGREGATE_GROUP + 3,
        WRAPPER,
    ];
    // Zero bytes up to the operation at scope offset 85.
    let mut body = vec![0; 74];
    body.extend_from_slice(&hem.position.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut body, u64::from(WRAPPER));
    push_reference_u64(&mut body, u64::from(SETTINGS));
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&[0; 2]);
    body.extend_from_slice(&4_u32.to_le_bytes());
    body.push(u8::from(hem.flipped));
    let owners = (FIRST_OWNER..).step_by(10).zip(hem.parameters());
    for (owner, parameter) in owners.clone() {
        if parameter.is_some() {
            push_reference_u64(&mut body, u64::from(owner));
            references.push(owner);
        } else {
            body.push(0);
        }
    }
    body.extend_from_slice(&hem.form.to_le_bytes());
    body.push(0);
    body.extend_from_slice(&rule.thickness.to_le_bytes());
    if hem.version == 7 {
        body.extend_from_slice(&2_u32.to_le_bytes());
    }
    body.extend_from_slice(&[0; 6]);
    // One result, the separator, and the two groups.
    body.extend_from_slice(&1_u32.to_le_bytes());
    if hem.unclosed {
        push_reference_u64(&mut body, u64::from(WRAPPER));
    } else {
        body.push(0);
    }
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&u32::from(!hem.unclosed).to_le_bytes());
    push_reference_u64(&mut body, u64::from(AGGREGATE_GROUP));
    body.extend_from_slice(&[0; 12]);
    body.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut body, u64::from(EDGE_GROUP));

    let mut records = RecordArchive::new();
    let guid = if hem.other_type {
        WRAPPER_GUID
    } else {
        OPERATION_GUID
    };
    let class = (guid, hem.version);
    records.append_scope(class, SCOPE, &body, &references, "Hem");
    append_settings(&mut records, rule);
    for (group, role) in [(EDGE_GROUP, EDGE_ROLE), (AGGREGATE_GROUP, AGGREGATE_ROLE)] {
        append_group(&mut records, SCOPE, group, role, group + 3);
        records.append((EDGE_GUID, 3), group + 3, &[0; 10], &[]);
    }
    records.append((WRAPPER_GUID, 1), WRAPPER, &[0; 10], &[]);
    let present = owners.filter_map(|(owner, parameter)| Some((owner, parameter?)));
    for ((owner, parameter), ordinal) in present.zip(0..) {
        append_parameter(&mut records, SCOPE, owner, ordinal, parameter);
    }
    records.finish(smbh, SCOPE)
}
