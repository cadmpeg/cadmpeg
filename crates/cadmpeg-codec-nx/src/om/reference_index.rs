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

pub(super) fn checked_token_frame_end<'a>(
    offset: u64,
    fixed_bytes: u64,
    tokens: impl IntoIterator<Item = Option<&'a PayloadIndexToken>>,
    err: &'static str,
) -> Result<u64, &'static str> {
    let width = tokens
        .into_iter()
        .map(|token| {
            token.map_or(1, |token| {
                cadmpeg_core::decode::u64_from_index(token.raw().len())
            })
        })
        .sum::<u64>();
    offset
        .checked_add(fixed_bytes)
        .and_then(|end| end.checked_add(width))
        .ok_or(err)
}

pub(super) fn located_tokens<const N: usize>(
    tokens: &[PayloadIndexToken; N],
    start: u64,
    mut advance_before: impl FnMut(usize, u64) -> u64,
) -> [(PayloadIndexToken, u64); N] {
    let mut at = start;
    std::array::from_fn(|slot| {
        at = advance_before(slot, at);
        let offset = at;
        let token = tokens[slot];
        at += cadmpeg_core::decode::u64_from_index(token.raw().len());
        (token, offset)
    })
}

pub(super) fn token_offsets<'a, T>(
    items: &'a [T],
    start: u64,
    width: fn(&T) -> usize,
) -> impl Iterator<Item = u64> + Clone + 'a {
    let mut at = start;
    items.iter().map(move |item| {
        let offset = at;
        at += cadmpeg_core::decode::u64_from_index(width(item));
        offset
    })
}

pub(super) fn relocate_token_field(
    origin: u64,
    base: u64,
    fixed_bytes: u64,
    tokens: &[PayloadIndexToken],
) -> Option<u64> {
    let origin = base.checked_add(origin)?;
    checked_token_frame_end(origin, fixed_bytes, tokens.iter().map(Some), "").ok()?;
    Some(origin)
}

pub(crate) trait TokenFieldNames {
    const VALUE: &'static str;
    const RAW: &'static str;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BodyObjectIndexNames;
impl TokenFieldNames for BodyObjectIndexNames {
    const VALUE: &'static str = "body_object_index";
    const RAW: &'static str = "raw_body_object_index";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ObjectIdNames;
impl TokenFieldNames for ObjectIdNames {
    const VALUE: &'static str = "object_id";
    const RAW: &'static str = "raw_object_id";
}

pub(crate) trait WireToken: Sized + Copy {
    fn value(self) -> u32;
    fn raw(&self) -> &[u8];
    fn from_wire(value: u32, raw: &[u8]) -> Result<Self, &'static str>;
}

impl WireToken for FeatureReferenceToken {
    fn value(self) -> u32 {
        Self::value(self)
    }
    fn raw(&self) -> &[u8] {
        Self::raw(self)
    }
    fn from_wire(value: u32, raw: &[u8]) -> Result<Self, &'static str> {
        Self::from_wire(value, raw)
    }
}

impl WireToken for super::compact::CompactIndexAtom {
    fn value(self) -> u32 {
        Self::value(self)
    }
    fn raw(&self) -> &[u8] {
        Self::raw(self)
    }
    fn from_wire(value: u32, raw: &[u8]) -> Result<Self, &'static str> {
        Self::from_wire(value, raw)
    }
}

fn read_token_map<'de, A: serde::de::MapAccess<'de>, T: WireToken, N: TokenFieldNames>(
    map: &mut A,
    want_offset: bool,
) -> Result<(T, Option<u64>), A::Error> {
    let mut value: Option<u32> = None;
    let mut raw: Option<NativeBytes<Vec<u8>>> = None;
    let mut offset: Option<u64> = None;
    while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
        if key == N::VALUE {
            if value.replace(map.next_value()?).is_some() {
                return Err(serde::de::Error::duplicate_field(N::VALUE));
            }
        } else if key == N::RAW {
            if raw.replace(map.next_value()?).is_some() {
                return Err(serde::de::Error::duplicate_field(N::RAW));
            }
        } else if want_offset && key == "source_offset" {
            if offset.replace(map.next_value()?).is_some() {
                return Err(serde::de::Error::duplicate_field("source_offset"));
            }
        } else {
            map.next_value::<serde::de::IgnoredAny>()?;
        }
    }
    let value = value.ok_or_else(|| serde::de::Error::missing_field(N::VALUE))?;
    let raw = raw.ok_or_else(|| serde::de::Error::missing_field(N::RAW))?;
    let offset = if want_offset {
        Some(offset.ok_or_else(|| serde::de::Error::missing_field("source_offset"))?)
    } else {
        None
    };
    let token = T::from_wire(value, &raw)
        .map_err(|error| serde::de::Error::custom(format!("{}/{}: {error}", N::VALUE, N::RAW)))?;
    Ok((token, offset))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WireReferenceToken<N>(FeatureReferenceToken, std::marker::PhantomData<N>);

impl<N> From<FeatureReferenceToken> for WireReferenceToken<N> {
    fn from(token: FeatureReferenceToken) -> Self {
        Self(token, std::marker::PhantomData)
    }
}

impl<N> std::ops::Deref for WireReferenceToken<N> {
    type Target = FeatureReferenceToken;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<N: TokenFieldNames> serde::Serialize for WireReferenceToken<N> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry(N::VALUE, &self.0.value())?;
        map.serialize_entry(N::RAW, &NativeBytes::from(self.0.raw()))?;
        map.end()
    }
}

impl<'de, N: TokenFieldNames> serde::Deserialize<'de> for WireReferenceToken<N> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor<N>(std::marker::PhantomData<N>);
        impl<'de, N: TokenFieldNames> serde::de::Visitor<'de> for Visitor<N> {
            type Value = WireReferenceToken<N>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "a map containing {} and {}", N::VALUE, N::RAW)
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                read_token_map::<A, FeatureReferenceToken, N>(&mut map, false)
                    .map(|(token, _)| token.into())
            }
        }
        deserializer.deserialize_map(Visitor(std::marker::PhantomData))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WireLocatedCompactIndex<O = u64>(
    pub(crate) super::compact::LocatedCompactIndex<O>,
);

impl<O> From<super::compact::LocatedCompactIndex<O>> for WireLocatedCompactIndex<O> {
    fn from(index: super::compact::LocatedCompactIndex<O>) -> Self {
        Self(index)
    }
}

impl<O> std::ops::Deref for WireLocatedCompactIndex<O> {
    type Target = super::compact::LocatedCompactIndex<O>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl serde::Serialize for WireLocatedCompactIndex<u64> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry(ObjectIdNames::VALUE, &self.0.atom.value())?;
        map.serialize_entry(ObjectIdNames::RAW, &NativeBytes::from(self.0.atom.raw()))?;
        map.serialize_entry("source_offset", &self.0.offset)?;
        map.end()
    }
}

impl<'de> serde::Deserialize<'de> for WireLocatedCompactIndex<u64> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = WireLocatedCompactIndex<u64>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a map containing object_id, raw_object_id, and source_offset")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let (atom, offset) =
                    read_token_map::<A, super::compact::CompactIndexAtom, ObjectIdNames>(
                        &mut map, true,
                    )?;
                Ok(WireLocatedCompactIndex(
                    super::compact::LocatedCompactIndex {
                        atom,
                        offset: offset.unwrap_or(0),
                    },
                ))
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

use cadmpeg_ir::native::bytes::NativeBytes;
