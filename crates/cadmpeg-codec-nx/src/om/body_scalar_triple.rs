// SPDX-License-Identifier: Apache-2.0
//! Contiguous scalar triples anchored to ordered operation body references.

use super::operation_record::OperationBodyInput;
use super::scalar::PayloadScalarAtom;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScalarTriple {
    origin: u64,
    atoms: [PayloadScalarAtom; 3],
}

impl ScalarTriple {
    pub(crate) fn new(origin: u64, atoms: [PayloadScalarAtom; 3]) -> Option<Self> {
        atoms.iter().try_fold(origin, |at, atom| {
            at.checked_add(cadmpeg_core::decode::u64_from_index(atom.raw().len()))
        })?;
        Some(Self { origin, atoms })
    }

    #[cfg(test)]
    pub(crate) fn atoms(&self) -> &[PayloadScalarAtom; 3] {
        &self.atoms
    }

    pub(crate) fn source_offsets(self) -> [u64; 3] {
        let second = self.origin + cadmpeg_core::decode::u64_from_index(self.atoms[0].raw().len());
        [
            self.origin,
            second,
            second + cadmpeg_core::decode::u64_from_index(self.atoms[1].raw().len()),
        ]
    }

    pub(crate) fn relocate(self, base: u64) -> Option<Self> {
        Self::new(self.origin.checked_add(base)?, self.atoms)
    }
}

impl serde::Serialize for ScalarTriple {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(serde::Serialize)]
        struct Ref<'a> {
            values: [f64; 3],
            encodings: [super::scalar::PayloadScalarEncoding; 3],
            raw_values: [cadmpeg_ir::native::bytes::NativeBytes<&'a [u8]>; 3],
            source_offsets: [u64; 3],
        }
        Ref {
            values: self.atoms.map(|atom| atom.value().get()),
            encodings: self.atoms.map(PayloadScalarAtom::encoding),
            raw_values: self.atoms.each_ref().map(|a| a.raw().into()),
            source_offsets: self.source_offsets(),
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OperationBodyScalarTriple {
    pub(crate) body_reference_ordinal: u32,
    pub(crate) body_object_index: u32,
    pub(crate) branch: u8,
    pub(crate) scalars: ScalarTriple,
}

pub(crate) fn operation_body_scalar_triples(
    record: OperationBodyInput<'_>,
) -> Vec<OperationBodyScalarTriple> {
    let mut triples = Vec::new();
    for (ordinal, reference) in super::operation_body_reference_candidates(record).enumerate() {
        let parsed = (|| {
            let end = reference.offset - record.offset() + reference.object_index.raw().len();
            let branch = *record.bytes().get(end + 1)?;
            let at = end + 2;
            let origin = cadmpeg_core::decode::u64_from_index(record.offset().checked_add(at)?);
            let (atoms, _) = super::read_payload_scalar_triple(record.bytes(), at)?;
            let scalars = ScalarTriple::new(origin, atoms)?;
            Some(OperationBodyScalarTriple {
                body_reference_ordinal: u32::try_from(ordinal).ok()?,
                body_object_index: reference.object_index.value(),
                branch,
                scalars,
            })
        })();
        if let Some(triple) = parsed {
            triples.push(triple);
        }
    }
    triples
}
