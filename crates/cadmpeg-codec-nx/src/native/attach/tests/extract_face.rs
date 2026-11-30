// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::operation::Definition;

#[test]
fn nx_extract_face_retains_family_without_unproven_roles() {
    assert_eq!(labeled("EXTRACT_FACE"), Definition::ExtractFace);
}
