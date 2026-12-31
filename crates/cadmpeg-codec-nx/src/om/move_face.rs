// SPDX-License-Identifier: Apache-2.0
//! Complete native face-motion cores and ordered result lists, without authored roles.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::body_write::{BodyWriteFrame, BODY_IMAGE_CLASS};
use super::core_reader::Reader;
use super::operation_record::OperationPayload;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::bytes::NativeBytes;
use serde::{Deserialize, Serialize};

const CLASSES: [&str; 3] = [
    "UGS::ModlDirectDB::AdmMoveFaceParms",
    "UGS::ModlDirect::FaceRecognition",
    "UGS::ModlUtils::OrientXpress",
];

/// A complete unresolved core. Wire admission replays its entire grammar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct MoveFaceCore(
    #[serde(deserialize_with = "deserialize_core")] NativeBytes<Vec<u8>>,
);

fn deserialize_core<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<NativeBytes<Vec<u8>>, D::Error> {
    cadmpeg_core::absent_key::deserialize_admitted(d, |bytes: NativeBytes<Vec<u8>>| {
        super::check_wire(
            CoreView::parse(&bytes),
            |view| view.byte_len == bytes.len(),
            "core: invalid complete core",
            "core: bytes after terminal frame",
        )?;
        Ok::<_, &str>(bytes)
    })
}

impl MoveFaceCore {
    pub(crate) fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

pub(crate) struct CoreView<'a> {
    bytes: &'a [u8],
    selectors: [u8; 3],
    relation_start: usize,
    #[cfg(test)]
    groups_start: usize,
    #[cfg(test)]
    images_start: usize,
    entries: Vec<(
        u8,
        super::body_write::BodyWriteIndex,
        usize,
        std::num::NonZeroU8,
        super::body_write::BodyWriteIndex,
        usize,
    )>,
    pub(crate) byte_len: usize,
    zero_terminated: bool,
}
impl<'a> CoreView<'a> {
    pub(crate) fn retain(&self) -> Result<MoveFaceCore, CodecError> {
        let bytes = self.bytes.get(..self.byte_len).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "{} exceeds its local bound",
                "NX move-face core span"
            ))
        })?;
        Ok(MoveFaceCore((bytes).to_vec().into()))
    }
    fn parse(bytes: &'a [u8]) -> Option<Self> {
        let mut r = Reader { bytes, at: 0 };
        let owner = r.byte()?;
        r.fixed(b"\0\0\x01\0")?;
        r.feature()?;
        r.fixed(b"\0\xff\xff")?;
        let face = r.byte()?;
        r.payload()?;
        r.fixed(b"\0")?;
        r.payload()?;
        let orient = r.byte()?;
        r.fixed(b"\x01\x01")?;
        let control = r.byte()?;
        match control {
            5 => (),
            6 => r.fixed(b"\xff")?,
            _ => return None,
        }
        r.payload()?;
        r.fixed(b"\xff")?;
        if control == 5 {
            r.fixed(b"\xff")?;
        }
        r.fixed(b"\0\0\0")?;
        r.payload()?;
        r.fixed(b"\0\xff\xff\xff\xff\xff\xff\xff\xff\xff\0\0\0\0")?;
        let relation_start = r.at;
        r.fixed(b"\x01")?;
        let count = r.byte()?;
        let entry_count = count.checked_sub(1).filter(|n| *n > 0)?;
        #[cfg(test)]
        let groups_start = r.at;
        let mut groups = Vec::with_capacity(usize::from(entry_count));
        for _ in 0..entry_count {
            let body_at = r.at;
            let identity = r.byte()?;
            let group = r.body()?;
            r.fixed(b"\x97\x75")?;
            groups.push((identity, group, body_at));
        }
        r.fixed(&[1, count])?;
        #[cfg(test)]
        let images_start = r.at;
        let mut entries = Vec::with_capacity(usize::from(entry_count));
        for (identity, group, body_at) in groups {
            let (class, image, image_at) = r.image()?;
            entries.push((identity, group, body_at, class, image, image_at));
        }
        r.fixed(b"\0\0\0\0\0\0")?;
        r.inherited_tail([0, 0])?;
        r.take(9)?;
        r.repeated_ordinal()?;
        r.feature()?;
        let zero_terminated = bytes.get(r.at) == Some(&0);
        if zero_terminated {
            r.at = r.at.checked_add(1)?;
        }
        [owner, face, orient].iter().all(|s| *s > 0).then_some(())?;
        Some(Self {
            bytes,
            selectors: [owner, face, orient],
            relation_start,
            #[cfg(test)]
            groups_start,
            #[cfg(test)]
            images_start,
            entries,
            byte_len: r.at,
            zero_terminated,
        })
    }
    pub(crate) fn read(
        record: OperationPayload<'a>,
        classes: &[super::TypeDefinition<'_>],
    ) -> Option<Self> {
        if record.name() != "MOVE_FACE" {
            return None;
        }
        let core = Self::parse(record.payload())?;
        for (selector, expected) in core.selectors.into_iter().zip(CLASSES) {
            (classes.get(usize::from(selector).checked_sub(1)?)?.name == expected).then_some(())?;
        }
        for &(_, _, _, class, _, _) in &core.entries {
            (classes.get(usize::from(class.get()).checked_sub(1)?)?.name == BODY_IMAGE_CLASS)
                .then_some(())?;
        }
        if core.byte_len != core.bytes.len() {
            if core.zero_terminated {
                return None;
            }
            let selector = usize::from(*core.bytes.get(core.byte_len)?).checked_sub(1)?;
            (classes.get(selector)?.name == "UGS::CM_object").then_some(())?;
        }
        Some(core)
    }
    pub(crate) fn writes(&self, base: usize) -> Result<Vec<BodyWriteFrame<usize>>, CodecError> {
        let single = self.entries.len() == 1;
        let mut writes = Vec::with_capacity(self.entries.len());
        for &(identity, group, body_at, class, image, image_at) in &self.entries {
            let parsed = if single {
                base.checked_add(self.relation_start)
                    .and_then(|at| BodyWriteFrame::<usize>::new(identity, group, class, image, at))
            } else {
                match (base.checked_add(body_at), base.checked_add(image_at)) {
                    (Some(b), Some(i)) => {
                        BodyWriteFrame::<usize>::listed(identity, group, class, image, b, i)
                    }
                    _ => None,
                }
            };
            let write = parsed.ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "{} exceeds its local bound",
                    "NX move-face result positions"
                ))
            })?;
            writes.push(write);
        }
        Ok(writes)
    }
}

pub(crate) fn core_for_decode<'a>(
    record: OperationPayload<'a>,
    classes: &[super::TypeDefinition<'_>],
) -> Option<CoreView<'a>> {
    if record.name() != "MOVE_FACE" {
        return None;
    }
    CoreView::read(record, classes)
}

#[cfg(test)]
mod tests;
