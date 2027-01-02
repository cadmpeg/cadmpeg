// SPDX-License-Identifier: Apache-2.0
//! Complete projected-curve storage graphs in serialized reference order.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use super::core_reader::Reader;
use super::operation_record::OperationPayload;
use super::reference_index::PayloadIndexToken;
use super::PayloadObjectReference;

const CPROJ_SUFFIX: [u8; 5] = [0xff, 0x01, 0x02, 0x02, 0x7d];
const CPROJ_ALTERNATE_SUFFIX: [u8; 5] = [0xff, 1, 1, 1, 0x50];
const CPROJ_ELEMENT_PREFIX: [u8; 23] = [
    0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0, 0, 1, 1, 0xff, 0xff, 1, 1, 1, 0, 0,
];
const CMB_PREFIX: [u8; 10] = [0x3c, 0x32, 0x01, 0x02, 0x32, 0x01, 0x04, 0x36, 0x01, 0x33];
const NETWORK_PREFIX: [u8; 5] = [1, 1, 0x1d, 1, 17];
const NETWORK_TRIPLE: [u8; 10] = [0x1f, 0x20, 1, 2, 0x20, 1, 4, 0x21, 1, 0x22];
const BRANCH_MIDDLE: [u8; 10] = [1, 2, 0, 0, 0, 0, 0, 0xff, 1, 2];
const NETWORK_MIDDLE: [u8; 8] = [0, 0, 0, 0, 0, 0xff, 1, 2];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProjectedCurveReferences {
    references: Vec<PayloadObjectReference<PayloadIndexToken>>,
}

fn read_ref(
    r: &mut Reader<'_>,
    origin: usize,
) -> Option<PayloadObjectReference<PayloadIndexToken>> {
    let at = r.at;
    let token = r.payload()?;
    let offset = origin.checked_add(at)?;
    Some(PayloadObjectReference { offset, token })
}

fn read_projected(r: &mut Reader<'_>, origin: usize) -> Option<ProjectedCurveReferences> {
    let leader = r.byte()?;
    r.fixed(&[0, 0, 1, 0, 0, 0])?;
    r.take(8)?;
    r.fixed(&[0, 0, 0, 1, 2])?;
    let header = r.compact()?;
    r.fixed(&[0xff, 1])?;
    let declared = r.compact()?;
    // A direct count includes the final reference slot. In the extended
    // form the encoded value is the number of pair elements.
    let pairs = if declared.raw().len() == 1 {
        declared.value().checked_sub(1)?
    } else {
        declared.value()
    };
    let pairs = usize::try_from(pairs).ok()?;
    let remaining = r.bytes.len().checked_sub(r.at)?;
    let max_pairs = remaining.checked_div(31_usize)?;
    (pairs > 0 && pairs <= max_pairs).then_some(())?;
    let element_leader = leader.checked_add(1)?;
    let mut references = Vec::new();
    for _ in 0..pairs {
        r.fixed(&[element_leader])?;
        r.fixed(&CPROJ_ELEMENT_PREFIX)?;
        r.fixed(&[1, 2])?;
        references.push(read_ref(r, origin)?);
        references.push(read_ref(r, origin)?);
        (r.compact()? == header).then_some(())?;
    }
    r.fixed(&[0, 2, 1])?;
    references.push(read_ref(r, origin)?);
    let suffix = r.take(5)?;
    (suffix == CPROJ_SUFFIX || suffix == CPROJ_ALTERNATE_SUFFIX).then_some(())?;
    Some(ProjectedCurveReferences { references })
}

fn read_combined(r: &mut Reader<'_>, origin: usize) -> Option<ProjectedCurveReferences> {
    r.fixed(&CMB_PREFIX)?;
    let first = read_ref(r, origin)?;
    r.fixed(&[0x33])?;
    let second = read_ref(r, origin)?;
    r.fixed(&[0])?;
    let third = read_ref(r, origin)?;
    r.fixed(&[0; 6])?;
    let fourth = read_ref(r, origin)?;
    let mut branch = |anchor: PayloadIndexToken| {
        r.fixed(&[0x16, 1, 2])?;
        let repeated = read_ref(r, origin)?;
        (repeated.token == anchor).then_some(())?;
        r.fixed(&BRANCH_MIDDLE)?;
        let member = read_ref(r, origin)?;
        r.fixed(&[0, 0x81, 0x5c])?;
        Some((repeated, member))
    };
    let (first_repeat, fifth) = branch(first.token)?;
    let (second_repeat, sixth) = branch(second.token)?;
    r.fixed(&[0xff, 1, 0xff, 1])?;
    let seventh = read_ref(r, origin)?;
    let eighth = read_ref(r, origin)?;
    r.fixed(&[4, 2])?;
    Some(ProjectedCurveReferences {
        references: Vec::from([
            first,
            second,
            third,
            fourth,
            first_repeat,
            fifth,
            second_repeat,
            sixth,
            seventh,
            eighth,
        ]),
    })
}

fn read_network(r: &mut Reader<'_>, origin: usize) -> Option<ProjectedCurveReferences> {
    r.fixed(&NETWORK_PREFIX)?;
    r.fixed(&NETWORK_TRIPLE)?;
    let first = read_ref(r, origin)?;
    let mut references: [_; 68] = std::array::from_fn(|_| first.clone());
    for (ordinal, reference) in references.iter_mut().enumerate().skip(1) {
        match ordinal {
            1..=47 => match ordinal.checked_rem(3_usize)? {
                0 => r.fixed(&NETWORK_TRIPLE)?,
                1 => r.fixed(&[0x22])?,
                _ => r.fixed(&[0])?,
            },
            48 => r.fixed(&[0; 6])?,
            49 => r.fixed(&[0x1e, 1, 13])?,
            61 => r.fixed(&NETWORK_MIDDLE)?,
            62 => r.fixed(&[0, 9, 0x1e, 1, 4])?,
            65 => r.fixed(&NETWORK_MIDDLE)?,
            66 => r.fixed(&[0, 29, 0xff, 1, 0xff, 1])?,
            _ => {}
        }
        *reference = read_ref(r, origin)?;
    }
    r.fixed(&[4, 2])?;
    Some(ProjectedCurveReferences {
        references: Vec::from(references),
    })
}

impl ProjectedCurveReferences {
    pub(crate) fn read(record: OperationPayload<'_>) -> Option<Self> {
        if !matches!(record.name(), "CPROJ" | "CPROJ_CMB") {
            return None;
        }
        let bytes = record.payload();
        let origin = record.payload_offset();
        if record.name() == "CPROJ" {
            return super::unique_candidate((0..bytes.len()).filter_map(|start| {
                let mut r = Reader { bytes, at: start };
                read_projected(&mut r, origin)
            }));
        }
        super::unique_candidate((0..bytes.len()).filter_map(|start| {
            let mut r = Reader { bytes, at: start };
            if bytes
                .get(start..)
                .is_some_and(|tail| tail.starts_with(&CMB_PREFIX))
            {
                read_combined(&mut r, origin)
            } else if bytes
                .get(start..)
                .is_some_and(|tail| tail.starts_with(&NETWORK_PREFIX))
            {
                read_network(&mut r, origin)
            } else {
                None
            }
        }))
    }

    pub(crate) fn into_references(self) -> Vec<PayloadObjectReference<PayloadIndexToken>> {
        self.references
    }
}
