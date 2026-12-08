// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::operation::Definition;

#[test]
fn nx_move_object_retains_body_affecting_family_without_roles() {
    assert_eq!(labeled("MOVE_OBJECT"), Definition::MoveObject);
}
