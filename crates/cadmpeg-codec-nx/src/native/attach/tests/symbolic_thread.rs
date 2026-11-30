// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::operation::{Definition, SymbolicThread};

#[test]
fn nx_symbolic_thread_retains_cosmetic_family_without_roles() {
    assert_eq!(
        labeled("SYMBOLIC_THREAD"),
        Definition::SymbolicThread(SymbolicThread::default())
    );
}
