// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::operation::Definition;

#[test]
fn nx_enlarge_preserves_surface_extension_family_without_roles() {
    assert_eq!(labeled("ENLARGE"), Definition::ExtendSheet);
}
