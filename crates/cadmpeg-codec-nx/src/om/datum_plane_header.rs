// SPDX-License-Identifier: Apache-2.0
//! Datum-plane common headers and exact construction forms.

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
    fn byte_len(&self) -> u64 {
        let length = match self {
            Self::Single {
                form,
                descriptor,
                object,
            } => {
                descriptor.0.raw().len()
                    + form.separator().len()
                    + object.0.raw().len()
                    + form.suffix_parts().0.len()
                    + form.suffix_parts().1.len()
            }
            Self::Double {
                form,
                objects: [first, second],
            } => {
                first.0.raw().len()
                    + form.separator().len()
                    + second.0.raw().len()
                    + form.suffix_parts().0.len()
                    + form.suffix_parts().1.len()
            }
        };
        10 + cadmpeg_core::decode::u64_from_index(length)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DatumPlaneFrame<B> {
    origin: u64,
    branch: DatumPlaneBranch<B>,
}

impl<B> DatumPlaneFrame<B> {
    pub(crate) fn new(origin: u64, branch: DatumPlaneBranch<B>) -> Option<Self> {
        origin.checked_add(branch.byte_len())?;
        Some(Self { origin, branch })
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
                Some((&descriptor.0, &descriptor.1, self.origin + 10))
            }
            DatumPlaneBranch::Double { .. } => None,
        }
    }

    pub(crate) fn objects(&self) -> impl Iterator<Item = (&PayloadIndexToken, &B, u64)> {
        let references = match &self.branch {
            DatumPlaneBranch::Single {
                form,
                descriptor,
                object,
            } => [
                Some((
                    &object.0,
                    &object.1,
                    self.origin
                        + 10
                        + cadmpeg_core::decode::u64_from_index(descriptor.0.raw().len())
                        + cadmpeg_core::decode::u64_from_index(form.separator().len()),
                )),
                None,
            ],
            DatumPlaneBranch::Double {
                form,
                objects: [first, second],
            } => [
                Some((&first.0, &first.1, self.origin + 10)),
                Some((
                    &second.0,
                    &second.1,
                    self.origin
                        + 10
                        + cadmpeg_core::decode::u64_from_index(first.0.raw().len())
                        + cadmpeg_core::decode::u64_from_index(form.separator().len()),
                )),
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
    let mut at = 10 + first_width;
    (payload.get(at..at + separator.len()) == Some(separator)).then_some(())?;
    at += separator.len();
    let second = PayloadIndexToken::read(payload.get(at..)?)?;
    at += second.raw().len();
    (payload.get(at..at + suffix.0.len()) == Some(suffix.0)).then_some(())?;
    at += suffix.0.len();
    (payload.get(at..at + suffix.1.len()) == Some(suffix.1)).then_some(())?;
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
