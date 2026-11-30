// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::operation::Definition;

#[test]
fn nx_bridge_curve_retains_unresolved_curve_family() {
    assert_eq!(labeled("BRIDGE_CURVE"), Definition::BridgeCurve);
}
