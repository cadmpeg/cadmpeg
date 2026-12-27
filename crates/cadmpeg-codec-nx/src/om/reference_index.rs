// SPDX-License-Identifier: Apache-2.0
//! Required operation-reference indices with their exact token encoding.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Direct(u8),
    Compact([u8; 2]),
    Word([u8; 3]),
    PayloadByte([u8; 2]),
    PayloadWord([u8; 3]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(try_from = "ReferenceIndexWire")]
pub(crate) struct ReferenceIndexToken(Encoding, u8);

impl ReferenceIndexToken {
    pub(super) fn read_payload(bytes: &[u8]) -> Option<Self> {
        match bytes {
            [0xf0, value, ..] => Some(Self(Encoding::PayloadByte([0xf0, *value]), 2)),
            [0xf1, high, low, ..] if *high != 0 => {
                Some(Self(Encoding::PayloadWord([0xf1, *high, *low]), 3))
            }
            _ => None,
        }
    }

    pub(super) fn read_feature(bytes: &[u8]) -> Option<Self> {
        match bytes {
            [value @ 0..=0x7f, ..] => Some(Self(Encoding::Direct(*value), 1)),
            [high @ 0x80..=0x8f, low, ..] => Some(Self(Encoding::Compact([*high, *low]), 2)),
            [0x90, high, low, ..] => Some(Self(Encoding::Word([0x90, *high, *low]), 3)),
            _ => None,
        }
    }

    pub(crate) fn from_wire(value: u32, raw: &[u8]) -> Result<Self, &'static str> {
        let token = Self::read_payload(raw)
            .or_else(|| Self::read_feature(raw))
            .filter(|token| token.raw().len() == raw.len())
            .ok_or("raw_object_index: invalid required reference token")?;
        if token.value() != value {
            return Err("object_index disagrees with raw_object_index");
        }
        Ok(token)
    }

    pub(crate) fn value(self) -> u32 {
        match self.0 {
            Encoding::Direct(value) | Encoding::PayloadByte([_, value]) => u32::from(value),
            Encoding::Compact([high, low]) => (u32::from(high - 0x80) << 8) | u32::from(low),
            Encoding::Word([_, high, low]) | Encoding::PayloadWord([_, high, low]) => {
                (u32::from(high) << 8) | u32::from(low)
            }
        }
    }

    pub(crate) fn byte_len(self) -> u8 {
        self.1
    }

    pub(crate) fn raw(&self) -> &[u8] {
        match &self.0 {
            Encoding::Direct(value) => std::slice::from_ref(value),
            Encoding::Compact(raw) | Encoding::PayloadByte(raw) => raw,
            Encoding::Word(raw) | Encoding::PayloadWord(raw) => raw,
        }
    }
}

/// Required index restricted to the direct/compact/word feature grammar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(try_from = "ReferenceIndexWire")]
pub(crate) struct FeatureReferenceToken(ReferenceIndexToken);

impl FeatureReferenceToken {
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        ReferenceIndexToken::read_feature(bytes).map(Self)
    }

    pub(crate) fn with_width(value: u32, width: u64) -> Option<Self> {
        let encoding = match (value, width) {
            (0..=0x7f, 1) => Encoding::Direct(u8::try_from(value).ok()?),
            (0..=0xfff, 2) => Encoding::Compact([
                0x80 | u8::try_from(value >> 8).ok()?,
                u8::try_from(value & 0xff).ok()?,
            ]),
            (0..=0xffff, 3) => Encoding::Word([
                0x90,
                u8::try_from(value >> 8).ok()?,
                u8::try_from(value & 0xff).ok()?,
            ]),
            _ => return None,
        };
        Some(Self(ReferenceIndexToken(
            encoding,
            u8::try_from(width).ok()?,
        )))
    }

    pub(crate) fn from_wire(value: u32, raw: &[u8]) -> Result<Self, &'static str> {
        let token = Self::read(raw).ok_or("raw_object_index: invalid feature reference token")?;
        if token.raw().len() != raw.len() || token.value() != value {
            return Err("object_index/raw_object_index: value or width mismatch");
        }
        Ok(token)
    }

    pub(crate) fn value(self) -> u32 {
        self.0.value()
    }
    pub(crate) fn byte_len(self) -> u8 {
        self.0.byte_len()
    }

    pub(crate) fn raw(&self) -> &[u8] {
        self.0.raw()
    }
}

impl TryFrom<ReferenceIndexWire> for FeatureReferenceToken {
    type Error = &'static str;

    fn try_from(wire: ReferenceIndexWire) -> Result<Self, Self::Error> {
        Self::from_wire(wire.object_index, &wire.raw_object_index)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CanonicalFeatureReferenceToken(FeatureReferenceToken);

impl CanonicalFeatureReferenceToken {
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let token = FeatureReferenceToken::read(bytes)?;
        let width = match token.value() {
            0..=0x7f => 1,
            0x80..=0xfff => 2,
            _ => 3,
        };
        (token.raw().len() == width).then_some(Self(token))
    }

    pub(crate) fn from_wire(value: u32, raw: &[u8]) -> Result<Self, &'static str> {
        let token = Self::read(raw).ok_or("invalid canonical feature reference token")?;
        if token.raw().len() != raw.len() || token.value() != value {
            return Err("object_index/raw_object_index: value or width mismatch");
        }
        Ok(token)
    }

    pub(crate) fn value(self) -> u32 {
        self.0.value()
    }
    pub(crate) fn byte_len(self) -> u8 {
        self.0.byte_len()
    }

    pub(crate) fn raw(&self) -> &[u8] {
        self.0.raw()
    }
}

/// Required index restricted to the payload `f0`/`f1` grammar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(try_from = "ReferenceIndexWire")]
pub(crate) struct PayloadIndexToken(ReferenceIndexToken);

impl PayloadIndexToken {
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        ReferenceIndexToken::read_payload(bytes).map(Self)
    }

    pub(crate) fn from_wire(value: u32, raw: &[u8]) -> Result<Self, &'static str> {
        let token = Self::read(raw).ok_or("raw_object_index: invalid payload reference token")?;
        if token.raw().len() != raw.len() || token.value() != value {
            return Err("object_index/raw_object_index: value or width mismatch");
        }
        Ok(token)
    }

    pub(crate) fn value(self) -> u32 {
        self.0.value()
    }
    pub(crate) fn raw(&self) -> &[u8] {
        self.0.raw()
    }
}

#[derive(serde::Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
struct ReferenceIndexWire {
    object_index: u32,
    raw_object_index: NativeBytes<Vec<u8>>,
}

#[derive(serde::Serialize)]
struct ReferenceIndexRef<'a> {
    object_index: u32,
    raw_object_index: NativeBytes<&'a [u8]>,
}

impl serde::Serialize for ReferenceIndexToken {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ReferenceIndexRef {
            object_index: self.value(),
            raw_object_index: (self.raw()).into(),
        }
        .serialize(serializer)
    }
}

impl serde::Serialize for FeatureReferenceToken {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl serde::Serialize for PayloadIndexToken {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl TryFrom<ReferenceIndexWire> for ReferenceIndexToken {
    type Error = &'static str;

    fn try_from(wire: ReferenceIndexWire) -> Result<Self, Self::Error> {
        Self::from_wire(wire.object_index, &wire.raw_object_index)
    }
}

impl TryFrom<ReferenceIndexWire> for PayloadIndexToken {
    type Error = &'static str;
    fn try_from(wire: ReferenceIndexWire) -> Result<Self, Self::Error> {
        Self::from_wire(wire.object_index, &wire.raw_object_index)
    }
}
use cadmpeg_ir::native::bytes::NativeBytes;
