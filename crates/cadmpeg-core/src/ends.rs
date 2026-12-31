// SPDX-License-Identifier: Apache-2.0
//! Pairs of ends, which have no direction.

/// Whether the two `held` are the two `stated`, in either order.
pub fn same_ends<A: Copy, B: Copy>(
    [start, end]: [A; 2],
    [first, last]: [B; 2],
    near: impl Fn(A, B) -> bool,
) -> bool {
    (near(start, first) && near(end, last)) || (near(start, last) && near(end, first))
}
