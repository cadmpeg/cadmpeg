// SPDX-License-Identifier: Apache-2.0
//! Own component paths of external occurrences.

use crate::records::xref::XrefOwnedPose;
use crate::test_support::{local_reference, typed_cross_document_reference};

const ROOT_COMPONENT: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";

/// A component-path record: its path elements, its matrix or the identity
/// flag, its closing chain, and the tagged or the plain closing form.
pub(crate) fn component_path(
    record: u64,
    elements: impl IntoIterator<Item = Vec<u8>, IntoIter: ExactSizeIterator>,
    chain: &[Vec<u8>],
    transform: Option<[[f64; 4]; 4]>,
    tagged: bool,
) -> Vec<u8> {
    let elements = elements.into_iter();
    let mut bytes = 3_u32.to_le_bytes().to_vec();
    bytes.extend(b"257");
    bytes.extend(record.to_le_bytes());
    bytes.extend(0_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend(u32::try_from(elements.len()).unwrap().to_le_bytes());
    for element in elements {
        bytes.extend(element);
        bytes.extend(1_u32.to_le_bytes());
    }
    bytes.push(0);
    bytes.push(u8::from(transform.is_none()));
    for value in transform.into_iter().flatten().flatten() {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(u32::try_from(chain.len()).unwrap().to_le_bytes());
    for reference in chain {
        bytes.extend(reference);
    }
    if tagged {
        bytes.push(2);
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(42_u32.to_le_bytes());
        bytes.extend(local_reference(8));
    }
    bytes.extend(local_reference(3));
    bytes.extend(local_reference(6));
    bytes
}

/// The own path of `placement`, an occurrence of `role`, with a closing chain
/// of local records, outermost first.
pub(crate) fn own_path(
    record: u64,
    role: &str,
    placement: u64,
    chain: &[u64],
    transform: [[f64; 4]; 4],
) -> Vec<u8> {
    let chain = chain
        .iter()
        .map(|&target| local_reference(target))
        .collect::<Vec<_>>();
    component_path(
        record,
        [
            typed_cross_document_reference(250, ROOT_COMPONENT, role),
            local_reference(placement),
        ],
        &chain,
        Some(transform),
        false,
    )
}

/// The retained pose of [`own_path`], whose chain names local owners.
pub(crate) fn own_pose(
    record: u64,
    role: &str,
    placement: u64,
    chain: &[u64],
    transform: [[f64; 4]; 4],
) -> XrefOwnedPose {
    retained(own_path(record, role, placement, chain, transform))
}

/// The retained pose of an own path that lists `owners`, innermost first,
/// among its elements.
pub(crate) fn listed_pose(
    record: u64,
    role: &str,
    placement: u64,
    owners: &[u64],
    transform: [[f64; 4]; 4],
) -> XrefOwnedPose {
    let mut locals = [placement].to_vec();
    locals.extend(owners);
    let mut elements = [typed_cross_document_reference(250, ROOT_COMPONENT, role)].to_vec();
    elements.extend(locals.iter().map(|&target| local_reference(target)));
    let chain = locals
        .iter()
        .rev()
        .map(|&target| local_reference(target))
        .collect::<Vec<_>>();
    retained(component_path(
        record,
        elements,
        &chain,
        Some(transform),
        false,
    ))
}

fn retained(bytes: Vec<u8>) -> XrefOwnedPose {
    let pose = crate::xref::owned_component_path_pose(&bytes, None).unwrap();
    XrefOwnedPose {
        carrier_record_index: pose.carrier_record_index,
        frame_bytes: bytes.into(),
        owner_record_indices: pose.owner_record_indices,
        transform: pose.transform.map(|rows| rows.try_into().unwrap()),
        superseded: false,
    }
}
