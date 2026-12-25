// SPDX-License-Identifier: Apache-2.0
//! Exact non-null compact indices and bounded counted-lane members.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Direct(u8),
    Extended(ExtendedCompactIndex),
}

/// Exact compact-index encoding, excluding the `ff` null token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CompactIndexAtom(Encoding, u8);

/// Serialize one retained compact token as its exact byte sequence.
#[derive(Clone, Copy)]
pub(crate) struct RawCompactIndex(pub(crate) CompactIndexAtom);

impl serde::Serialize for RawCompactIndex {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(
            &cadmpeg_ir::native::bytes::NativeBytes::from(self.0.raw()),
            serializer,
        )
    }
}

/// Reads one wire compact index, naming the field in the rejection message.
pub(crate) fn atom(value: u32, raw: &[u8], field: &str) -> Result<CompactIndexAtom, String> {
    CompactIndexAtom::from_wire(value, raw).map_err(|error| format!("{field}: {error}"))
}

/// Reads a row's compact indices from their wire values and raw tokens.
pub(crate) fn row_indices<const N: usize>(
    values: &[u32; N],
    raw: &[impl AsRef<[u8]>; N],
) -> [Result<CompactIndexAtom, String>; N] {
    std::array::from_fn(|i| atom(values[i], raw[i].as_ref(), "indices/raw_indices"))
}

impl CompactIndexAtom {
    pub(crate) fn read(bytes: &[u8]) -> Option<Self> {
        match bytes.first().copied()? {
            value @ 0..=0x7f => Some(Self(Encoding::Direct(value), 1)),
            _ => ExtendedCompactIndex::read(bytes).map(|index| Self(Encoding::Extended(index), 2)),
        }
    }

    pub(crate) fn value(self) -> u32 {
        match self.0 {
            Encoding::Direct(value) => u32::from(value),
            Encoding::Extended(index) => index.value(),
        }
    }

    pub(crate) fn byte_len(self) -> u8 {
        self.1
    }

    pub(crate) fn raw(&self) -> &[u8] {
        match &self.0 {
            Encoding::Direct(value) => std::slice::from_ref(value),
            Encoding::Extended(index) => index.raw(),
        }
    }

    pub(crate) fn from_wire(value: u32, raw: &[u8]) -> Result<Self, &'static str> {
        let atom = Self::read(raw).ok_or("index raw token: invalid non-null compact encoding")?;
        if atom.raw().len() != raw.len() || atom.value() != value {
            return Err("index/raw token: value or width mismatch");
        }
        Ok(atom)
    }
}

/// One source index paired with its resolved target, or `()` before resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CompactIndexTarget<T> {
    pub(crate) atom: CompactIndexAtom,
    pub(crate) target: T,
}

impl<T> CompactIndexTarget<T> {
    /// The same atom with the target `resolve` finds for it.
    pub(crate) fn try_resolve<U>(
        self,
        resolve: impl FnOnce(CompactIndexAtom) -> Option<U>,
    ) -> Option<CompactIndexTarget<U>> {
        Some(CompactIndexTarget {
            atom: self.atom,
            target: resolve(self.atom)?,
        })
    }
}

impl From<CompactIndexAtom> for CompactIndexTarget<()> {
    fn from(atom: CompactIndexAtom) -> Self {
        Self { atom, target: () }
    }
}

/// Read-only projection of one compact index and its derived source position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PositionedIndex<'a, T, O> {
    pub(crate) atom: CompactIndexAtom,
    pub(crate) target: &'a T,
    pub(crate) offset: O,
}

/// Non-null compact index restricted to its two-byte encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExtendedCompactIndex([u8; 2]);

impl ExtendedCompactIndex {
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        match bytes {
            [high @ 0x80..=0xfe, low, ..] => Some(Self([*high, *low])),
            _ => None,
        }
    }

    pub(crate) fn value(self) -> u32 {
        u32::from(self.0[0] - 0x80) * 256 + u32::from(self.0[1])
    }

    pub(crate) fn raw(&self) -> &[u8; 2] {
        &self.0
    }

    pub(crate) fn from_wire(value: u32, raw: [u8; 2]) -> Result<Self, &'static str> {
        let index = Self::read(&raw).ok_or("invalid two-byte compact index")?;
        if index.value() != value {
            return Err("index/raw token: value mismatch");
        }
        Ok(index)
    }
}

/// Extended compact index inside a `3d high low 00` word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WrappedCompactIndex(ExtendedCompactIndex);

impl WrappedCompactIndex {
    pub(super) fn read(raw: u32) -> Option<Self> {
        let [marker, high, low, terminal] = raw.to_be_bytes();
        (marker == 0x3d && terminal == 0).then_some(())?;
        ExtendedCompactIndex::read(&[high, low]).map(Self)
    }

    pub(crate) fn value(self) -> u32 {
        self.0.value()
    }

    pub(crate) fn raw(self) -> u32 {
        0x3d00_0000 | (u32::from(self.0.raw()[0]) << 16) | (u32::from(self.0.raw()[1]) << 8)
    }

    pub(crate) fn from_wire(value: u32, raw: u32) -> Result<Self, &'static str> {
        let atom = Self::read(raw).ok_or("invalid wrapped compact index")?;
        if atom.value() != value {
            return Err("index/raw word: value mismatch");
        }
        Ok(atom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocatedCompactIndex<O = usize, T = CompactIndexAtom> {
    pub(crate) atom: T,
    pub(crate) offset: O,
}

impl LocatedCompactIndex {
    pub(super) fn read(bytes: &[u8], offset: usize) -> Option<Self> {
        Some(Self {
            atom: CompactIndexAtom::read(bytes.get(offset..)?)?,
            offset,
        })
    }
    pub(super) fn read_array<const N: usize>(bytes: &[u8], at: &mut usize) -> Option<[Self; N]> {
        (0..N)
            .map(|_| {
                let token = Self::read(bytes, *at)?;
                *at += token.atom.raw().len();
                Some(token)
            })
            .collect::<Option<Vec<_>>>()?
            .try_into()
            .ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NullableCompactIndex {
    pub(super) atom: Option<CompactIndexAtom>,
    offset: usize,
}

impl NullableCompactIndex {
    pub(crate) fn read(bytes: &[u8], offset: usize) -> Option<Self> {
        let atom = if *bytes.get(offset)? == 0xff {
            None
        } else {
            Some(CompactIndexAtom::read(bytes.get(offset..)?)?)
        };
        Some(Self { atom, offset })
    }

    pub(crate) fn raw(&self) -> &[u8] {
        self.atom.as_ref().map_or(&[0xff], CompactIndexAtom::raw)
    }
}

/// Nonempty members of a byte-counted lane reserving entries for its framing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CountedIndexMembers<T, const RESERVED: u8 = 2>(Vec<T>, u8);

impl<T, const RESERVED: u8> CountedIndexMembers<T, RESERVED> {
    pub(crate) fn new(members: Vec<T>) -> Result<Self, &'static str> {
        if !(1..=usize::from(u8::MAX - RESERVED)).contains(&members.len()) {
            return Err("members: must be nonempty and fit the declared byte count");
        }
        let count = u8::try_from(members.len() + usize::from(RESERVED))
            .map_err(|_| "members: must be nonempty and fit the declared byte count")?;
        Ok(Self(members, count))
    }

    pub(crate) fn declared_count(&self) -> u8 {
        self.1
    }

    pub(crate) fn as_slice(&self) -> &[T] {
        &self.0
    }

    pub(crate) fn map<U>(self, f: impl FnMut(T) -> U) -> CountedIndexMembers<U, RESERVED> {
        CountedIndexMembers(self.0.into_iter().map(f).collect(), self.1)
    }

    pub(super) fn try_map<U>(
        self,
        f: impl FnMut(T) -> Option<U>,
    ) -> Option<CountedIndexMembers<U, RESERVED>> {
        Some(CountedIndexMembers(
            self.0.into_iter().map(f).collect::<Option<Vec<_>>>()?,
            self.1,
        ))
    }
}

impl<T, const RESERVED: u8> IntoIterator for CountedIndexMembers<T, RESERVED> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}
