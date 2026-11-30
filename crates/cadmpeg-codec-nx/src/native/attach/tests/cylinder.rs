// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::operation::Definition;

#[test]
fn nx_cylinder_retains_body_affecting_family_without_dimensions() {
    assert_eq!(labeled("CYLINDER"), Definition::Cylinder { mode: None });
}
