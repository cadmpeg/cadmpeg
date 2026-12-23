// SPDX-License-Identifier: Apache-2.0
//! Native history and feature-input records, and design-read nodes, with no
//! optional content.

use cadmpeg_ir::design::ids::FeatureId;

use crate::design_read::nodes::{Node, Role};
use crate::records::{Feature, FeatureInputClass, FeatureInputLane, FeatureInputName};
use crate::test_support::history::{bare_feature, bare_lane};

/// The `Feature` element `id` of the history `"history"` at ordinal `0`, with no
/// tree parent, source id, parameters or content.
pub(crate) fn history_feature(
    id: &str,
    name: &str,
    kind: &str,
    input_class: Option<&str>,
) -> Feature {
    Feature {
        name: name.into(),
        kind: kind.into(),
        input_class: input_class.map(Into::into),
        ..bare_feature(id)
    }
}

/// The unsuppressed node `id` of the record `native_ref`, with no references.
pub(crate) fn feature_node(
    id: FeatureId,
    name: Option<&str>,
    native_ref: &str,
    role: Role,
) -> Node {
    Node {
        id,
        name: name.map(Into::into),
        suppressed: false,
        native_ref: native_ref.into(),
        role,
        references: Vec::new(),
        repeats: None,
    }
}

/// The feature-input lane `id` of `native_payload`, with no records.
pub(crate) fn feature_lane(id: &str, native_payload: Vec<u8>) -> FeatureInputLane {
    FeatureInputLane {
        native_payload: native_payload.into(),
        ..bare_lane(id)
    }
}

/// The name `value` of the lane `parent`, at ordinal `0`, with no object
/// identifier.
pub(crate) fn input_name(id: &str, parent: &str, offset: u64, value: &str) -> FeatureInputName {
    FeatureInputName {
        id: id.into(),
        parent: parent.into(),
        ordinal: 0,
        offset,
        object_id: None,
        value: value.into(),
    }
}

/// The class declaration `name` of the lane `parent`, at ordinal `0`.
pub(crate) fn input_class(id: &str, parent: &str, offset: u64, name: &str) -> FeatureInputClass {
    FeatureInputClass {
        id: id.into(),
        parent: parent.into(),
        ordinal: 0,
        offset,
        name: name.into(),
    }
}
