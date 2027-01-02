// SPDX-License-Identifier: Apache-2.0
//! Exact non-null compact indices and bounded counted-lane members.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Direct(u8),
    Extended(ExtendedCompactIndex),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CompactIndexAtom(Encoding, u8);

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

pub(crate) fn atom(value: u32, raw: &[u8], field: &str) -> Result<CompactIndexAtom, String> {
    CompactIndexAtom::from_wire(value, raw).map_err(|error| format!("{field}: {error}"))
}

pub(crate) fn row_indices<const N: usize>(
    values: &[u32; N],
    raw: &[impl AsRef<[u8]>; N],
) -> [Result<CompactIndexAtom, String>; N] {
    std::array::from_fn(|i| atom(values[i], raw[i].as_ref(), "indices/raw_indices"))
}

impl CompactIndexAtom {
    /// Reads one atom and returns it with its width.
    pub(super) fn read_sized(bytes: &[u8]) -> Option<(Self, usize)> {
        let atom = Self::read(bytes)?;
        let width = atom.raw().len();
        Some((atom, width))
    }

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
        super::check_wire(
            Self::read(raw),
            |t| t.raw().len() == raw.len() && t.value() == value,
            "index raw token: invalid non-null compact encoding",
            "index/raw token: value or width mismatch",
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CompactIndexTarget<T> {
    pub(crate) atom: CompactIndexAtom,
    pub(crate) target: T,
}

impl<T> CompactIndexTarget<T> {
    pub(crate) fn try_resolve<U>(
        self,
        resolve: impl FnOnce(CompactIndexAtom) -> Option<U>,
    ) -> Option<CompactIndexTarget<U>> {
        Some(CompactIndexTarget {
            atom: self.atom,
            target: resolve(self.atom)?,
        })
    }

    pub(crate) fn positioned<O>(&self, offset: O) -> PositionedIndex<'_, T, O> {
        PositionedIndex {
            atom: self.atom,
            target: &self.target,
            offset,
        }
    }
}

pub(crate) fn try_resolve_array<U, const N: usize>(
    items: [CompactIndexTarget<()>; N],
    mut resolve: impl FnMut(CompactIndexAtom) -> Option<U>,
) -> Option<[CompactIndexTarget<U>; N]> {
    let mut out = Vec::new();
    for item in items {
        out.push(item.try_resolve(&mut resolve)?);
    }
    out.try_into().ok()
}

pub(crate) trait CheckedOffset: Copy {
    fn checked_add_usize(self, n: usize) -> Option<Self>;
}

impl CheckedOffset for usize {
    fn checked_add_usize(self, n: usize) -> Option<Self> {
        self.checked_add(n)
    }
}

impl CheckedOffset for u64 {
    fn checked_add_usize(self, n: usize) -> Option<Self> {
        super::checked_relocate(self, n)
    }
}

pub(crate) fn positioned_compact_stream<'a, Item: 'a, Out: 'a, O: CheckedOffset + 'a>(
    items: impl IntoIterator<Item = &'a Item, IntoIter: Clone + 'a>,
    offset: O,
    width: fn(&Item) -> usize,
    build: fn(&'a Item, O) -> Out,
) -> impl Iterator<Item = Out> + Clone + 'a {
    items.into_iter().scan(offset, move |cursor, item| {
        let current = *cursor;
        *cursor = cursor.checked_add_usize(width(item))?;
        Some(build(item, current))
    })
}

pub(crate) fn byte_len_sum<T, N: std::iter::Sum>(
    items: impl IntoIterator<Item = T>,
    width: impl Fn(T) -> N,
) -> N {
    items.into_iter().map(width).sum()
}

/// The end of a frame of `fixed_bytes` and tokens of the given widths that
/// starts at `offset`, or `None` if it does not fit the offset type.
pub(crate) fn checked_frame_end<O: CheckedOffset, W: TryInto<usize>>(
    offset: O,
    fixed_bytes: impl TryInto<usize>,
    widths: impl IntoIterator<Item = W>,
) -> Option<O> {
    widths.into_iter().try_fold(
        offset.checked_add_usize(fixed_bytes.try_into().ok()?)?,
        |end, width| end.checked_add_usize(width.try_into().ok()?),
    )
}

pub(crate) fn compact_offsets<Item, O: CheckedOffset, const N: usize>(
    items: &[Item; N],
    mut offset: O,
    width: impl Fn(&Item) -> usize,
) -> Option<([O; N], O)> {
    let mut out = [offset; N];
    for (slot, item) in out.iter_mut().zip(items) {
        *slot = offset;
        offset = offset.checked_add_usize(width(item))?;
    }
    Some((out, offset))
}

pub(crate) fn compact_targets_byte_len<'a, T: 'a>(
    items: impl IntoIterator<Item = Option<&'a CompactIndexTarget<T>>>,
) -> u16 {
    byte_len_sum(items, |slot| {
        slot.map_or(1, |t| u16::from(t.atom.byte_len()))
    })
}

impl From<CompactIndexAtom> for CompactIndexTarget<()> {
    fn from(atom: CompactIndexAtom) -> Self {
        Self { atom, target: () }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PositionedIndex<'a, T, O> {
    pub(crate) atom: CompactIndexAtom,
    pub(crate) target: &'a T,
    pub(crate) offset: O,
}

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
        (u32::from(self.0[0] & 0x7f) << 8) | u32::from(self.0[1])
    }

    pub(crate) fn raw(&self) -> &[u8; 2] {
        &self.0
    }

    pub(crate) fn from_wire(value: u32, raw: [u8; 2]) -> Result<Self, &'static str> {
        super::check_wire(
            Self::read(&raw),
            |i| i.value() == value,
            "invalid two-byte compact index",
            "index/raw token: value mismatch",
        )
    }
}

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
        super::check_wire(
            Self::read(raw),
            |a| a.value() == value,
            "invalid wrapped compact index",
            "index/raw word: value mismatch",
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocatedCompactIndex<O = usize, T = CompactIndexAtom> {
    pub(crate) atom: T,
    pub(crate) offset: O,
}

impl LocatedCompactIndex<u64> {
    pub(crate) fn from_wire(
        index: u32,
        raw: &[u8],
        offset: u64,
        label: &str,
    ) -> Result<Self, String> {
        Ok(Self {
            atom: atom(index, raw, label)?,
            offset,
        })
    }
}

impl LocatedCompactIndex {
    /// The index at its position in the file, when the record starts at `base`.
    pub(crate) fn relocate(self, base: u64) -> Option<LocatedCompactIndex<u64>> {
        Some(LocatedCompactIndex {
            atom: self.atom,
            offset: super::checked_relocate(base, self.offset)?,
        })
    }
    pub(super) fn read(bytes: &[u8], offset: usize) -> Option<Self> {
        Some(Self {
            atom: CompactIndexAtom::read(bytes.get(offset..)?)?,
            offset,
        })
    }
    pub(super) fn read_array<const N: usize>(bytes: &[u8], at: &mut usize) -> Option<[Self; N]> {
        super::read_fixed_array(bytes, at, |bytes, offset| {
            let token = Self::read(bytes, offset)?;
            let width = token.atom.raw().len();
            Some((token, width))
        })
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CountedIndexMembers<T, const RESERVED: u8 = 2>(Vec<T>, u8);

/// Reads `01`, a count byte and one item fewer than the count, from `at`.
/// `read` takes the offset of an item and the bytes from there, and returns the
/// item and its width. Returns the items and the offset past them.
pub(crate) fn read_counted<T>(
    payload: &[u8],
    at: usize,
    mut read: impl FnMut(usize, &[u8]) -> Option<(T, usize)>,
) -> Option<(Vec<T>, usize)> {
    let &count = payload.get(at..)?.strip_prefix(&[0x01])?.first()?;
    let mut end = at.checked_add(2_usize)?;
    let items = (0..count.checked_sub(1)?)
        .map(|_| {
            let (item, width) = read(end, payload.get(end..)?)?;
            end = end.checked_add(width)?;
            Some(item)
        })
        .collect::<Option<Vec<_>>>()?;
    Some((items, end))
}

impl<T, const RESERVED: u8> CountedIndexMembers<T, RESERVED> {
    /// Whether a list of `len` members is nonempty and fits the count byte.
    pub(crate) fn fits(len: usize) -> bool {
        u8::MAX
            .checked_sub(RESERVED)
            .is_some_and(|max| (1..=usize::from(max)).contains(&len))
    }

    pub(crate) fn new(members: Vec<T>) -> Result<Self, &'static str> {
        if !Self::fits(members.len()) {
            return Err("members: must be nonempty and fit the declared byte count");
        }
        let count = members
            .len()
            .checked_add(usize::from(RESERVED))
            .and_then(|n| u8::try_from(n).ok())
            .ok_or("members: must be nonempty and fit the declared byte count")?;
        Ok(Self(members, count))
    }

    pub(crate) fn declared_count(&self) -> u8 {
        self.1
    }

    pub(crate) fn as_slice(&self) -> &[T] {
        &self.0
    }

    /// Reads `01`, a count byte and one item fewer than the count, from `at`.
    pub(super) fn read_prefixed(
        payload: &[u8],
        at: usize,
        mut read: impl FnMut(&[u8]) -> Option<(T, usize)>,
    ) -> Option<(Self, usize)> {
        let (members, end) = read_counted(payload, at, |_, bytes| read(bytes))?;
        Some((Self::new(members).ok()?, end))
    }

    pub(crate) fn map<U>(self, f: impl FnMut(T) -> U) -> CountedIndexMembers<U, RESERVED> {
        CountedIndexMembers(self.0.into_iter().map(f).collect(), self.1)
    }

    pub(super) fn map_indexed<U>(
        self,
        mut f: impl FnMut(usize, T) -> U,
    ) -> CountedIndexMembers<U, RESERVED> {
        CountedIndexMembers(
            self.0
                .into_iter()
                .enumerate()
                .map(|(i, item)| f(i, item))
                .collect(),
            self.1,
        )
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
