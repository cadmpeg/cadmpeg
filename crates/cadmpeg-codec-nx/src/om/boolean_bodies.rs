// SPDX-License-Identifier: Apache-2.0
//! The bodies that a feature operation of a feature-history section combines,
//! and the bodies that it writes.
//!
//! `siemens_nx.md` §7.1 "**Combined bodies.**" states them.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::BTreeSet;

use super::core_reader::literal;
use super::edge_picks::only;
use super::model_objects::{read_model_ref, ModelRef};
use super::operation_body_write_frames;
use super::operation_chain::ObjectStarts;
use super::operation_record::OperationPayload;
use super::pattern_members::{object, optional_len};

/// The first bytes of a `UGS::ModlUtils::BooleanComponent`.
const COMPONENT_MARKER: [u8; 6] = [0xe0, 0x7f, 0xff, 0xff, 0xff, 0x01];
/// The last bytes of the name record of a body.
const BODY_NAME_END: [u8; 4] = [0x01, 0x93, 0x8e, 0x01];

/// The bodies of one operation, each by the number of its name record in the
/// section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OperationBodies {
    /// `None` where the operation states no lists or one of them does not read.
    pub(crate) combined: Option<CombinedBodies>,
    pub(crate) written: BTreeSet<usize>,
}

/// The two lists of a `UGS::ModlUtils::BooleanComponent`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CombinedBodies {
    pub(crate) targets: Vec<usize>,
    pub(crate) tools: Vec<usize>,
}

/// The bodies of each of `operations`. An operation is given by the offset of
/// its header in `section` and by its payload.
pub(crate) fn operation_bodies(
    section: &[u8],
    operations: &[(usize, OperationPayload<'_>)],
) -> Vec<OperationBodies> {
    let Some(objects) = ObjectStarts::read(section) else {
        return operations
            .iter()
            .map(|_| OperationBodies::default())
            .collect();
    };
    let is_body = |body: &usize| {
        objects
            .object(*body)
            .is_some_and(|record| record.ends_with(&BODY_NAME_END))
    };
    operations
        .iter()
        .map(|(header, payload)| {
            let Some(holder) = objects.containing(*header) else {
                return OperationBodies::default();
            };
            OperationBodies {
                combined: combined_bodies(payload.payload(), holder).filter(|combined| {
                    combined.targets.iter().all(is_body) && combined.tools.iter().all(is_body)
                }),
                written: operation_body_write_frames(*payload)
                    .iter()
                    .filter_map(|write| {
                        match read_model_ref(write.body_image().raw(), &mut 0, holder)? {
                            ModelRef::Index(body) => Some(body),
                            ModelRef::Null => None,
                        }
                    })
                    .filter(is_body)
                    .collect(),
            }
        })
        .collect()
}

/// The lists of the operation `payload` in the object `holder`.
fn combined_bodies(payload: &[u8], holder: usize) -> Option<CombinedBodies> {
    only(payload, |start| {
        let at = &mut { start };
        literal(payload, at, &COMPONENT_MARKER)?;
        literal(payload, at, &[0x00]).or_else(|| literal(payload, at, &[0x01]))?;
        let targets = bodies(payload, at, holder)?;
        literal(payload, at, &[0x00])?;
        let tools = bodies(payload, at, holder)?;
        Some(CombinedBodies { targets, tools })
    })
}

fn bodies(payload: &[u8], at: &mut usize, holder: usize) -> Option<Vec<usize>> {
    (0..optional_len(payload, at)?)
        .map(|_| object(payload, at, holder))
        .collect()
}

#[cfg(test)]
mod tests;
