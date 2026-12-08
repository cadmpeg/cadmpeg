// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

use super::InstanceTarget;
use crate::attributes::AttributeTarget;
use crate::design::ids::{ConfigurationId, FeatureId};
use crate::design::refs::{Evaluated, Member, Position, StateRef};
use crate::ids::FaceId;

fn face() -> FaceId {
    FaceId::mint("test:model:face#1").unwrap()
}

fn state() -> StateRef {
    StateRef {
        configuration: Some(ConfigurationId::mint("test:design:configuration#large").unwrap()),
        of: Evaluated::State(Position::After(Member::Feature(
            FeatureId::mint("test:design:feature#3").unwrap(),
        ))),
    }
}

fn round_trip<T>(value: &T, wire: serde_json::Value)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    assert_eq!(json::to_value(value).unwrap(), wire);
    assert_eq!(&json::from_value::<T>(wire).unwrap(), value);
}

#[test]
fn an_instance_target_writes_its_entity_and_only_the_path_and_state_it_states() {
    round_trip(
        &InstanceTarget::new(AttributeTarget::Face(face())),
        json!({"entity": {"kind": "face", "value": "test:model:face#1"}}),
    );
    round_trip(
        &InstanceTarget {
            entity: AttributeTarget::Document,
            path: None,
            state: Some(state()),
        },
        json!({
            "entity": {"kind": "document"},
            "state": {
                "configuration": "test:design:configuration#large",
                "of": {"kind": "state", "value": {"kind": "after", "value": {"kind": "feature", "value": "test:design:feature#3"}}}
            }
        }),
    );
}

#[test]
fn an_instance_target_refuses_a_second_spelling() {
    for wire in [
        json!({"entity": {"kind": "document"}, "path": null}),
        json!({"entity": {"kind": "document"}, "state": null}),
        json!({"entity": {"kind": "document"}, "extra": 1}),
        json!({"path": []}),
        json!({"entity": {"kind": "document", "value": null}}),
    ] {
        assert!(
            json::from_value::<InstanceTarget<AttributeTarget>>(wire.clone()).is_err(),
            "{wire}"
        );
    }
}

#[test]
fn only_a_state_or_a_local_path_configuration_reads_the_design() {
    let mut target = InstanceTarget::new(AttributeTarget::Face(face()));
    assert!(!target.reads_design());
    target.state = Some(state());
    assert!(target.reads_design());
    target.state = None;
    target.path = Some(
        json::from_value(json!([{
            "occurrence": {"kind": "occurrence", "value": "test:model:occurrence#1"},
            "configuration": {"kind": "named", "value": "Large"}
        }]))
        .unwrap(),
    );
    assert!(!target.reads_design());
    target.path = Some(
        json::from_value(json!([{
            "occurrence": {"kind": "occurrence", "value": "test:model:occurrence#1"},
            "configuration": {"kind": "local", "value": "test:design:configuration#large"}
        }]))
        .unwrap(),
    );
    assert!(target.reads_design());
}
