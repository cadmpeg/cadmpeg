// SPDX-License-Identifier: Apache-2.0
//! Native history and feature-input records, and design-read nodes, with no
//! optional content.

use cadmpeg_ir::design::ids::FeatureId;

use crate::design_read::nodes::{Node, Role};
use crate::records::{
    ArchiveParameterClass, Feature, FeatureHistory, FeatureInputClass, FeatureInputLane,
    FeatureInputName, FeatureInputScalar, FeatureInputScalarRole, FeatureSource, ObjectId,
};
use crate::test_support::history::{bare_feature, bare_lane};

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

pub(crate) fn feature_lane(id: &str, native_payload: Vec<u8>) -> FeatureInputLane {
    FeatureInputLane {
        native_payload: native_payload.into(),
        ..bare_lane(id)
    }
}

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

pub(crate) fn input_class(id: &str, parent: &str, offset: u64, name: &str) -> FeatureInputClass {
    FeatureInputClass {
        id: id.into(),
        parent: parent.into(),
        ordinal: 0,
        offset,
        name: name.into(),
    }
}

/// The stream of the configuration `slot` whose feature `Boss` stores `metres`
/// under the name `D1`.
pub(crate) fn dimension_lane(slot: &str, metres: f64) -> FeatureInputLane {
    FeatureInputLane {
        configuration: Some(slot.into()),
        names: vec![
            FeatureInputName {
                object_id: ObjectId::from_value(7),
                ..input_name("feature-name", slot, 0, "Boss")
            },
            input_name("scalar-name", slot, 100, "D1"),
        ],
        scalars: vec![FeatureInputScalar {
            id: format!("scalar-{slot}"),
            parent: slot.into(),
            feature_ref: Some("feature".into()),
            ordinal: 0,
            offset: 140,
            object_id: Some(8),
            name: "scalar-name".into(),
            value: cadmpeg_ir::scalar::FiniteReal::new(metres),
            role: FeatureInputScalarRole::Driving,
            operands: Vec::new(),
            archive_class: Some(ArchiveParameterClass::Length),
            archive_object_id: None,
        }],
        ..feature_lane(slot, vec![0; 180])
    }
}

pub(crate) fn boss() -> FeatureHistory {
    crate::test_support::history::history(vec![Feature {
        source_id: FeatureSource::from_value(7),
        ..history_feature("feature", "Boss", "Extrusion", Some("moExtrusion_c"))
    }])
}
