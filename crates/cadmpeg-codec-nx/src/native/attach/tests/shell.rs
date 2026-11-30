// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::operation::Definition;

#[test]
fn nx_shell_preserves_family_without_assigning_construction_roles() {
    assert_eq!(labeled("SHELL"), Definition::Shell);
}
