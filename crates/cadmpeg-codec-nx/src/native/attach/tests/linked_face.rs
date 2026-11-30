// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::operation::Definition;

#[test]
fn nx_linked_face_retains_body_affecting_family_without_roles() {
    assert_eq!(labeled("LINKED_FACE"), Definition::LinkedFace(None));
}
