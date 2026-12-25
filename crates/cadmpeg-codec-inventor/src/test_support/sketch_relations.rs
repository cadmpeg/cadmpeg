// SPDX-License-Identifier: Apache-2.0

use crate::sketch::PmDcSketchConstraint;
use cadmpeg_core::serde_erase::json;

/// `relation` after `edit` rewrites its wire form, which must then read as the
/// `expected` relation.
pub(crate) fn rewired(
    relation: &PmDcSketchConstraint,
    expected: &str,
    edit: impl FnOnce(&mut serde_json::Value),
) -> PmDcSketchConstraint {
    let mut wire = json::to_value(relation).expect("relation wire");
    edit(&mut wire);
    json::from_value(wire).expect(expected)
}

/// The same record read as a distance dimension driven by parameter
/// reference 5.
pub(crate) fn as_distance(relation: &PmDcSketchConstraint) -> PmDcSketchConstraint {
    rewired(relation, "distance wire", |wire| {
        wire["kind"] = cadmpeg_core::json!({
            "form": "distance",
            "first": wire["kind"]["first"].clone(),
            "second": wire["kind"]["second"].clone(),
            "value": 0,
            "values": [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        });
        wire["header"]["parameter"] = cadmpeg_core::json!({"index": 5, "qualified": true});
    })
}
