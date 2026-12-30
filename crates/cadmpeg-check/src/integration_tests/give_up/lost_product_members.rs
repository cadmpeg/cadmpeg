// SPDX-License-Identifier: Apache-2.0
//! What a give-up leaves of a definition's representations and factory, and
//! of a feature's driver (§3.3, §5.10, §8.1).

use super::{assert_closed, feature, lose, seed};
use cadmpeg_core::json;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::topology::Unstated;

#[test]
fn a_feature_whose_driver_is_lost_loses_it_and_is_marked() {
    let operation = || json!({"kind": "unresolved", "value": {"family": "extrude", "native_options": {}, "source_settings": {}}});
    let mut ir = CadIr::empty();
    let driver = feature("driver", operation());
    let mut driven = feature("driven", operation());
    driven.driven_by = Some(cadmpeg_ir::design::feature::Driver::Feature(
        driver.id.clone(),
    ));
    ir.design.features.extend([driver.clone(), driven.clone()]);
    let outcome = lose(&mut ir, &seed("design", "features", driver.id.as_str()));
    assert!(outcome.dropped.is_empty(), "{outcome:?}");
    driven.driven_by = None;
    driven.unstated = Some(Unstated::Members);
    assert_eq!(ir.design.features, [driven]);
    assert_closed(&ir, driver.id.as_str(), &outcome);
}
