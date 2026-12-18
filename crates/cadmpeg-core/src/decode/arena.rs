// SPDX-License-Identifier: Apache-2.0
//! Append-only byte store with stable slice addresses.

use std::cell::{Cell, OnceCell};

/// Log2 size of the first bucket (`1 << 2 = 4` slots).
const FIRST_BUCKET_SHIFT: u32 = 2;
/// Number of slots in bucket 0.
const FIRST_BUCKET_LEN: usize = 1 << FIRST_BUCKET_SHIFT;
/// Enough exponentially growing buckets (`4, 8, 16, ...`) to exceed any
/// addressable number of `OnceCell<Box<[u8]>>` slots on 32-bit and 64-bit targets.
const BUCKETS: usize = 30;

type Bucket = OnceCell<Box<[OnceCell<Box<[u8]>>]>>;

/// Owns stable byte buffers allocated during a decode.
#[derive(Debug, Default)]
pub struct DecodeArena {
    buckets: OnceCell<Box<[Bucket; BUCKETS]>>,
    len: Cell<usize>,
}

impl DecodeArena {
    /// Creates an empty arena.
    pub fn new() -> Self {
        Self::default()
    }

    /// Stores `bytes` and returns a borrow valid for the arena's lifetime.
    ///
    /// The returned slice is stable: later `alloc` calls never invalidate it.
    pub fn alloc(&self, bytes: Box<[u8]>) -> &[u8] {
        let index = self.len.get();
        let shifted = index + FIRST_BUCKET_LEN;
        let bucket_index = usize::try_from(shifted.ilog2() - FIRST_BUCKET_SHIFT).unwrap_or(BUCKETS);
        let bucket_len = FIRST_BUCKET_LEN << bucket_index;
        let slot_index = shifted - bucket_len;
        let buckets = self
            .buckets
            .get_or_init(|| Box::new(std::array::from_fn(|_| OnceCell::new())));
        let bucket = buckets[bucket_index].get_or_init(|| {
            std::iter::repeat_with(OnceCell::new)
                .take(bucket_len)
                .collect::<Box<[_]>>()
        });
        self.len.set(index + 1);
        bucket[slot_index].get_or_init(|| bytes).as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::DecodeArena;

    fn buffer(index: usize) -> Box<[u8]> {
        let len = (index % 7) + 1;
        vec![u8::try_from(index).expect("test index fits u8"); len].into_boxed_slice()
    }

    fn check(index: usize, slice: &[u8]) {
        assert_eq!(slice.len(), (index % 7) + 1, "length of buffer {index}");
        assert!(
            slice
                .iter()
                .all(|&byte| byte == u8::try_from(index).expect("test index fits u8")),
            "contents of buffer {index}",
        );
    }

    #[test]
    fn empty_buffer_borrows_survive_later_allocations() {
        let arena = DecodeArena::new();
        let empty = arena.alloc(Vec::new().into_boxed_slice());
        let present = arena.alloc(vec![7].into_boxed_slice());
        assert!(empty.is_empty());
        assert_eq!(present, &[7]);
    }

    #[test]
    fn an_owned_arena_can_move_between_threads() {
        let arena = DecodeArena::new();
        {
            arena.alloc(vec![7].into_boxed_slice());
        }
        let arena = std::thread::spawn(move || {
            {
                assert_eq!(arena.alloc(vec![9].into_boxed_slice()), &[9]);
            }
            arena
        })
        .join()
        .expect("the receiving thread retains and reads the arena");
        assert_eq!(arena.alloc(vec![11].into_boxed_slice()), &[11]);
    }

    /// Alloc while earlier borrows stay live: each iteration allocates, then
    /// re-reads every prior slice.
    #[test]
    fn interleaved_alloc_and_read_across_many_buffers() {
        let arena = DecodeArena::new();
        let mut borrows: Vec<&[u8]> = Vec::new();
        for index in 0..256usize {
            borrows.push(arena.alloc(buffer(index)));
            for (i, slice) in borrows.iter().enumerate() {
                check(i, slice);
            }
        }
    }
}
