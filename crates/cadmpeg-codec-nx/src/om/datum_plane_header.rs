// SPDX-License-Identifier: Apache-2.0
//! Datum-plane common headers and exact construction forms.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::num::NonZeroU8;

use super::compact::CompactIndexAtom;
use super::operation_record::OperationPayload;
use super::reference_index::PayloadIndexToken;

const TRAILER_22: [u8; 22] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x0d,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SingleForm {
    CountTwo(NonZeroU8),
    Tag28,
}

impl SingleForm {
    pub(crate) fn from_header(count: u8, tag: u8) -> Option<Self> {
        match (count, tag) {
            (2, tag) => NonZeroU8::new(tag).map(Self::CountTwo),
            (3, 0x28) => Some(Self::Tag28),
            _ => None,
        }
    }
    fn header(self) -> (u8, u8) {
        match self {
            Self::CountTwo(tag) => (2, tag.get()),
            Self::Tag28 => (3, 0x28),
        }
    }
    fn separator(self) -> &'static [u8] {
        match self {
            Self::CountTwo(_) => &[0x01],
            Self::Tag28 => &[0x01, 0x29, 0x01, 0x02],
        }
    }
    fn suffix_parts(self) -> (&'static [u8], &'static [u8]) {
        match self {
            Self::CountTwo(_) => (
                &[
                    0x00, 0x14, 0x02, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0x00,
                ],
                &[],
            ),
            Self::Tag28 => (
                &[
                    0x01, 0x01, 0x07, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0x00,
                ],
                &TRAILER_22,
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DoubleForm {
    CountTwo,
    CountThree,
}

impl DoubleForm {
    pub(crate) fn from_header(count: u8, tag: u8) -> Option<Self> {
        match (count, tag) {
            (2, 0x29) => Some(Self::CountTwo),
            (3, 0x29) => Some(Self::CountThree),
            _ => None,
        }
    }
    fn count(self) -> u8 {
        match self {
            Self::CountTwo => 2,
            Self::CountThree => 3,
        }
    }
    fn separator(self) -> &'static [u8] {
        match self {
            Self::CountTwo => &[
                0x01, 0x01, 0x18, 0x03, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0xff,
            ],
            Self::CountThree => &[0x01, 0x01, 0x3a, 0x01, 0x02],
        }
    }
    fn suffix_parts(self) -> (&'static [u8], &'static [u8]) {
        match self {
            Self::CountTwo => (&[0x01], &TRAILER_22),
            Self::CountThree => (
                &[
                    0x01, 0x17, 0x02, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0x00,
                ],
                &TRAILER_22,
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DatumPlanePayloadHeader {
    pub(crate) control: u8,
    pub(crate) declared_count: u8,
    pub(crate) branch_tag: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DatumPlaneBranch<B> {
    Single {
        form: SingleForm,
        descriptor: (CompactIndexAtom, B),
        object: (PayloadIndexToken, B),
    },
    Double {
        form: DoubleForm,
        objects: [(PayloadIndexToken, B); 2],
    },
}

impl<B> DatumPlaneBranch<B> {
    fn byte_len(&self) -> Option<u64> {
        let (first_len, separator_len, second, suffix) = match self {
            Self::Single {
                form,
                descriptor,
                object,
            } => (
                descriptor.0.raw().len(),
                form.separator().len(),
                &object.0,
                form.suffix_parts(),
            ),
            Self::Double {
                form,
                objects: [first, second],
            } => (
                first.0.raw().len(),
                form.separator().len(),
                &second.0,
                form.suffix_parts(),
            ),
        };
        let fixed = crate::om::checked_relocate(10_u64, first_len)
            .and_then(|v| crate::om::checked_relocate(v, separator_len))
            .and_then(|v| crate::om::checked_relocate(v, suffix.0.len()))
            .and_then(|v| crate::om::checked_relocate(v, suffix.1.len()))?;
        super::reference_index::checked_token_frame_end(0, fixed, [Some(second)], "").ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DatumPlaneFrame<B> {
    origin: u64,
    first_offset: u64,
    second_offset: u64,
    branch: DatumPlaneBranch<B>,
}

impl<B> DatumPlaneFrame<B> {
    pub(crate) fn new(origin: u64, branch: DatumPlaneBranch<B>) -> Option<Self> {
        let byte_len = branch.byte_len()?;
        origin.checked_add(byte_len)?;
        let first_offset = origin.checked_add(10_u64)?;
        let (first_len, separator_len) = match &branch {
            DatumPlaneBranch::Single {
                form, descriptor, ..
            } => (descriptor.0.raw().len(), form.separator().len()),
            DatumPlaneBranch::Double {
                form,
                objects: [first, _],
            } => (first.0.raw().len(), form.separator().len()),
        };
        let second_offset = crate::om::checked_relocate(
            crate::om::checked_relocate(first_offset, first_len)?,
            separator_len,
        )?;
        Some(Self {
            origin,
            first_offset,
            second_offset,
            branch,
        })
    }

    pub(crate) fn origin(&self) -> u64 {
        self.origin
    }

    pub(crate) fn header(&self) -> (u8, u8) {
        match &self.branch {
            DatumPlaneBranch::Single { form, .. } => form.header(),
            DatumPlaneBranch::Double { form, .. } => (form.count(), 0x29),
        }
    }

    pub(crate) fn descriptor(&self) -> Option<(&CompactIndexAtom, &B, u64)> {
        match &self.branch {
            DatumPlaneBranch::Single { descriptor, .. } => {
                Some((&descriptor.0, &descriptor.1, self.first_offset))
            }
            DatumPlaneBranch::Double { .. } => None,
        }
    }

    pub(crate) fn objects(&self) -> impl Iterator<Item = (&PayloadIndexToken, &B, u64)> {
        let references = match &self.branch {
            DatumPlaneBranch::Single { object, .. } => {
                [Some((&object.0, &object.1, self.second_offset)), None]
            }
            DatumPlaneBranch::Double {
                objects: [first, second],
                ..
            } => [
                Some((&first.0, &first.1, self.first_offset)),
                Some((&second.0, &second.1, self.second_offset)),
            ],
        };
        references.into_iter().flatten()
    }

    pub(crate) fn relocate(self, base: u64) -> Option<Self> {
        Self::new(self.origin.checked_add(base)?, self.branch)
    }
}

impl DatumPlaneFrame<()> {
    pub(crate) fn resolve<B>(
        &self,
        mut block: impl FnMut(u32) -> Option<B>,
    ) -> Option<DatumPlaneFrame<B>> {
        let branch = match &self.branch {
            DatumPlaneBranch::Single {
                form,
                descriptor,
                object,
            } => DatumPlaneBranch::Single {
                form: *form,
                descriptor: (descriptor.0, block(descriptor.0.value())?),
                object: (object.0, block(object.0.value())?),
            },
            DatumPlaneBranch::Double {
                form,
                objects: [first, second],
            } => DatumPlaneBranch::Double {
                form: *form,
                objects: [
                    (first.0, block(first.0.value())?),
                    (second.0, block(second.0.value())?),
                ],
            },
        };
        Some(DatumPlaneFrame {
            origin: self.origin,
            first_offset: self.first_offset,
            second_offset: self.second_offset,
            branch,
        })
    }
}

pub(crate) fn datum_plane_payload_header(
    record: OperationPayload<'_>,
) -> Option<DatumPlanePayloadHeader> {
    const PREFIX: [u8; 5] = [0x00, 0x00, 0x01, 0x00, 0x01];
    if record.name() != "DATUM_PLANE"
        || record.payload().get(1..6) != Some(&PREFIX)
        || record.payload().get(8..10) != Some(&[0x01, 0x02])
    {
        return None;
    }
    let declared_count = *record.payload().get(6)?;
    (declared_count >= 2).then_some(DatumPlanePayloadHeader {
        control: record.payload()[0],
        declared_count,
        branch_tag: record.payload()[7],
    })
}

fn read_datum_plane_branch<A>(
    record: OperationPayload<'_>,
    separator: &[u8],
    suffix: (&[u8], &[u8]),
    read_first: impl FnOnce(&[u8]) -> Option<(A, usize)>,
    build: impl FnOnce(A, PayloadIndexToken) -> DatumPlaneBranch<()>,
) -> Option<DatumPlaneFrame<()>> {
    let payload = record.payload();
    let (first, first_width) = read_first(payload.get(10..)?)?;
    let mut at = 10_usize.checked_add(first_width)?;
    let sep_end = at.checked_add(separator.len())?;
    (payload.get(at..sep_end) == Some(separator)).then_some(())?;
    at = sep_end;
    let second = PayloadIndexToken::read(payload.get(at..)?)?;
    let rest = payload.get(at.checked_add(second.raw().len())?..)?;
    rest.strip_prefix(suffix.0)?.strip_prefix(suffix.1)?;
    DatumPlaneFrame::new(
        cadmpeg_core::decode::u64_from_index(record.payload_offset()),
        build(first, second),
    )
}

pub(crate) fn datum_plane_descriptor_reference_branch(
    record: OperationPayload<'_>,
) -> Option<DatumPlaneFrame<()>> {
    let header = datum_plane_payload_header(record)?;
    let form = SingleForm::from_header(header.declared_count, header.branch_tag)?;
    read_datum_plane_branch(
        record,
        form.separator(),
        form.suffix_parts(),
        |b| CompactIndexAtom::read(b).map(|a| (a, a.raw().len())),
        |descriptor, object| DatumPlaneBranch::Single {
            form,
            descriptor: (descriptor, ()),
            object: (object, ()),
        },
    )
}

pub(crate) fn datum_plane_double_reference_branch(
    record: OperationPayload<'_>,
) -> Option<DatumPlaneFrame<()>> {
    let header = datum_plane_payload_header(record)?;
    let form = DoubleForm::from_header(header.declared_count, header.branch_tag)?;
    read_datum_plane_branch(
        record,
        form.separator(),
        form.suffix_parts(),
        |b| PayloadIndexToken::read(b).map(|t| (t, t.raw().len())),
        |first, second| DatumPlaneBranch::Double {
            form,
            objects: [(first, ()), (second, ())],
        },
    )
}
