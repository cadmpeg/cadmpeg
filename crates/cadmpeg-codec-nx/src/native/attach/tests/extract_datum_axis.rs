// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::operation::{DatumKind, Definition};

#[test]
fn nx_extract_datum_axis_retains_unresolved_axis_family() {
    for label in ["DATUM_AXIS", "EXTRACT_DATUM_AXIS"] {
        assert_eq!(labeled(label), Definition::Datum(DatumKind::Axis));
    }
}
