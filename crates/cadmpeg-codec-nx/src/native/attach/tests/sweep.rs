// SPDX-License-Identifier: Apache-2.0

use crate::native::attach::feature_projection::{label_definition, LabelSources};
use crate::native::operation::Definition;
use std::collections::BTreeMap;

#[test]
fn sweep_preserves_native_parameters_without_defaulting_unproved_policies() {
    let parameters = BTreeMap::from([(cadmpeg_core::nonblank_literal!("p7"), "23".to_string())]);
    let sources = LabelSources {
        native_parameters: parameters.clone(),
        ..LabelSources::default()
    };
    assert_eq!(
        label_definition("SWP104", sources),
        Definition::Native { parameters }
    );
}
