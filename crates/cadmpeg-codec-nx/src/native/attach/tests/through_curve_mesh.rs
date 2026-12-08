// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::operation::Definition;

#[test]
fn nx_through_curve_mesh_retains_surface_family_without_roles() {
    assert_eq!(labeled("THRU_CURVE_MESH"), Definition::CurveMesh);
}
