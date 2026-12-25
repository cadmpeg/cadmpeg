// SPDX-License-Identifier: Apache-2.0
//! Fixed datum coordinate-system reference frame.

use super::discriminators::u8_discriminator;
use super::operation_record::OperationPayload;
use super::reference_index::PayloadIndexToken;

u8_discriminator! {
    /// Position in the eight-reference datum-CSYS construction lane.
    #[derive(PartialOrd, Ord)]
    pub(crate) DatumCsysSlot {
        Zero = 0,
        One = 1,
        Two = 2,
        Three = 3,
        Four = 4,
        Five = 5,
        Six = 6,
        Seven = 7,
    }
    "DatumCsysSlot: expected 0..=7"; ALL
}

impl std::fmt::Display for DatumCsysSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&u8::from(*self), f)
    }
}

const HEADER_SUFFIX: [u8; 13] = [
    0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
];
const TRAILER: [u8; 8] = [0x01, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DatumCsysFrame<B> {
    control: u8,
    origin: u64,
    references: [(PayloadIndexToken, B); 8],
}

impl<B> DatumCsysFrame<B> {
    pub(crate) fn new(
        control: u8,
        origin: u64,
        references: [(PayloadIndexToken, B); 8],
    ) -> Result<Self, &'static str> {
        let width: u64 = references
            .iter()
            .map(|(token, _)| cadmpeg_core::decode::u64_from_index(token.raw().len()))
            .sum();
        origin
            .checked_add(14 + width + cadmpeg_core::decode::u64_from_index(TRAILER.len()))
            .ok_or("source_offsets: datum-CSYS frame end overflows")?;
        Ok(Self {
            control,
            origin,
            references,
        })
    }

    pub(crate) fn control(&self) -> u8 {
        self.control
    }
    pub(crate) fn members(&self) -> &[(PayloadIndexToken, B); 8] {
        &self.references
    }
    pub(crate) fn offsets(&self) -> [u64; 8] {
        let mut at = self.origin + 14;
        self.references.each_ref().map(|(token, _)| {
            let offset = at;
            at += cadmpeg_core::decode::u64_from_index(token.raw().len());
            offset
        })
    }
    pub(crate) fn references(&self) -> impl Iterator<Item = (&PayloadIndexToken, &B, u64)> {
        self.references
            .iter()
            .zip(self.offsets())
            .map(|((token, binding), offset)| (token, binding, offset))
    }
    pub(crate) fn relocate(self, base: u64) -> Option<Self> {
        Self::new(
            self.control,
            base.checked_add(self.origin)?,
            self.references,
        )
        .ok()
    }
    pub(crate) fn resolve<C>(
        self,
        mut resolve: impl FnMut(u32) -> Option<C>,
    ) -> Option<DatumCsysFrame<C>> {
        let [slot0, slot1, slot2, slot3, slot4, slot5, slot6, slot7] = self
            .references
            .map(|(token, _)| resolve(token.value()).map(|value| (token, value)));
        Some(DatumCsysFrame {
            control: self.control,
            origin: self.origin,
            references: [
                slot0?, slot1?, slot2?, slot3?, slot4?, slot5?, slot6?, slot7?,
            ],
        })
    }
}

pub(crate) fn datum_csys_references(record: OperationPayload<'_>) -> Option<DatumCsysFrame<()>> {
    if record.name() != "DATUM_CSYS" || record.payload().get(1..14) != Some(&HEADER_SUFFIX) {
        return None;
    }
    let mut at = 14;
    let [slot0, slot1, slot2, slot3, slot4, slot5, slot6, slot7] =
        std::array::from_fn::<_, 8, _>(|_| {
            let token = PayloadIndexToken::read(record.payload().get(at..)?)?;
            at += token.raw().len();
            Some((token, ()))
        });
    let references = [
        slot0?, slot1?, slot2?, slot3?, slot4?, slot5?, slot6?, slot7?,
    ];
    if record.payload().get(at..at + TRAILER.len()) != Some(&TRAILER) {
        return None;
    }
    DatumCsysFrame::new(
        record.payload()[0],
        cadmpeg_core::decode::u64_from_index(record.payload_offset()),
        references,
    )
    .ok()
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn construction_slots_reject_out_of_lane_wire_indices() {
        for value in 0..=u8::MAX {
            let decoded = json::from_value::<super::DatumCsysSlot>(value.into());
            assert_eq!(decoded.is_ok(), value < 8);
            if let Ok(slot) = decoded {
                assert_eq!(json::to_value(slot).unwrap(), cadmpeg_core::json!(value));
            }
        }
    }
}
