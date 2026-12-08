// SPDX-License-Identifier: Apache-2.0
//! The class of each source byte, two bits per byte.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ByteClass {
    Unclassified,
    Structural,
    Typed,
    Opaque,
}

impl ByteClass {
    const fn bits(self) -> u64 {
        match self {
            Self::Unclassified => 0,
            Self::Structural => 1,
            Self::Typed => 2,
            Self::Opaque => 3,
        }
    }

    const fn from_bits(bits: u64) -> Self {
        match bits & 3 {
            0 => Self::Unclassified,
            1 => Self::Structural,
            2 => Self::Typed,
            _ => Self::Opaque,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ByteAccounting {
    pub(super) structural: usize,
    pub(super) typed: usize,
    pub(super) opaque: usize,
    pub(super) unclassified: usize,
}

const BYTES_PER_WORD: usize = 32;
const LOW_BITS: u64 = 0x5555_5555_5555_5555;

/// One class for each byte of a source; the first claim of a byte stands.
pub(super) struct ByteClasses {
    words: Vec<u64>,
    len: usize,
}

impl ByteClasses {
    pub(super) fn new(
        len: usize,
        ctx: &DecodeContext<'_>,
        operation: &'static str,
    ) -> Result<Self, CodecError> {
        Ok(Self {
            words: ctx.alloc_filled(len.div_ceil(BYTES_PER_WORD), 0, operation)?,
            len,
        })
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn get(&self, at: usize) -> Option<ByteClass> {
        if at >= self.len {
            return None;
        }
        let word = self.words[at / BYTES_PER_WORD];
        Some(ByteClass::from_bits(word >> (2 * (at % BYTES_PER_WORD))))
    }

    /// Give `class` to every byte of `range` that holds no class; `None`
    /// when the range names bytes past [`Self::len`] or ends before it starts.
    pub(super) fn claim(&mut self, range: &std::ops::Range<usize>, class: ByteClass) -> Option<()> {
        let (start, end) = (range.start, range.end);
        if start > end || end > self.len {
            return None;
        }
        let pattern = class.bits() * LOW_BITS;
        let mut at = start;
        while at < end {
            let first = at % BYTES_PER_WORD;
            let count = (BYTES_PER_WORD - first).min(end - at);
            let fields = if count == BYTES_PER_WORD {
                u64::MAX
            } else {
                ((1_u64 << (2 * count)) - 1) << (2 * first)
            };
            let word = &mut self.words[at / BYTES_PER_WORD];
            let empty = !(*word | (*word >> 1)) & LOW_BITS;
            *word |= pattern & (empty | (empty << 1)) & fields;
            at += count;
        }
        Some(())
    }

    /// The bytes of each class, or `None` when a count does not fit `usize`.
    pub(super) fn counts(&self) -> Option<ByteAccounting> {
        let mut counts = ByteAccounting::default();
        for word in &self.words {
            let low = word & LOW_BITS;
            let high = (word >> 1) & LOW_BITS;
            counts.structural = counts.structural.checked_add(count_ones(low & !high)?)?;
            counts.typed = counts.typed.checked_add(count_ones(high & !low)?)?;
            counts.opaque = counts.opaque.checked_add(count_ones(low & high)?)?;
        }
        counts.unclassified = self
            .len
            .checked_sub(counts.structural)?
            .checked_sub(counts.typed)?
            .checked_sub(counts.opaque)?;
        Some(counts)
    }
}

fn count_ones(bits: u64) -> Option<usize> {
    usize::try_from(bits.count_ones()).ok()
}

#[cfg(test)]
mod tests {
    use super::{ByteClass, ByteClasses};
    use cadmpeg_core::decode::DecodeContext;

    fn classes(len: usize) -> ByteClasses {
        ByteClasses {
            words: vec![0; len.div_ceil(super::BYTES_PER_WORD)],
            len,
        }
    }

    #[test]
    fn the_first_claim_of_each_byte_stands_across_word_edges() {
        let mut classes = classes(100);
        for (range, class) in [
            (30..70, ByteClass::Typed),
            (0..100, ByteClass::Structural),
            (10..40, ByteClass::Opaque),
        ] {
            assert_eq!(classes.claim(&range, class), Some(()));
        }
        for at in 0..100 {
            let expected = if (30..70).contains(&at) {
                ByteClass::Typed
            } else {
                ByteClass::Structural
            };
            assert_eq!(classes.get(at), Some(expected), "byte {at}");
        }
        assert_eq!(classes.get(100), None);
        let counts = classes.counts().expect("counts fit usize");
        assert_eq!((counts.typed, counts.structural), (40, 60));
        assert_eq!((counts.opaque, counts.unclassified), (0, 0));
    }

    #[test]
    fn unclaimed_bytes_count_as_unclassified() {
        let input = [0; 33];
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = DecodeContext::from_root_bytes(&input, &arena, &policy)
            .expect("root fits the test policy");
        let mut classes = ByteClasses::new(33, &ctx, "test byte classes").expect("small table");
        assert_eq!(classes.claim(&(32..34), ByteClass::Opaque), None);
        assert_eq!(classes.claim(&(32..33), ByteClass::Opaque), Some(()));
        let counts = classes.counts().expect("counts fit usize");
        assert_eq!((counts.opaque, counts.unclassified), (1, 32));
        assert_eq!(classes.get(31), Some(ByteClass::Unclassified));
    }
}
