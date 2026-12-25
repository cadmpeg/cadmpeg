// SPDX-License-Identifier: Apache-2.0
//! Every assembly operation type and every shared pattern layout type,
//! written, read back strictly, and written again; the stated wire forms; and
//! the schema of each type.

use cadmpeg_core::serde_erase::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use cadmpeg_core::json;

use super::*;
use crate::design::names::NameKind;
use crate::design::ops::shared::tests::fixtures::{id, lit as literal, text};
use crate::design::ops::shared::tests::generated::frame_construction;
use crate::design::options::NativeOption;
use crate::design::selection::{PathStep, StepRef};
use crate::design::tests::unit_variants::{self, assert_units_refuse_value, Reader};
use crate::scalar::NonZeroReal;
use crate::test_support::round_trip::{refuses, to_value};

fn occurrence(key: u32) -> OccurrenceId {
    id("occurrence", key)
}

fn options() -> NativeOptions {
    NativeOptions::from([(
        crate::codec_name!("f3d:joint_mode"),
        NativeOption::Text(literal(text("as_built"))),
    )])
}

fn settings() -> NativeOptions {
    NativeOptions::from([(
        crate::codec_name!("f3d:item_kind"),
        NativeOption::Text(literal(text("insert"))),
    )])
}

fn places() -> [Place; 2] {
    [
        Place {
            occurrence: occurrence(2),
            placement: None,
            scale: None,
            base: None,
            constraints: Vec::new(),
            packaged: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
        Place {
            occurrence: occurrence(5),
            placement: Some(frame_construction(NameKind::Face)),
            scale: Some(ScaleFactors::PerAxis {
                factors: [2.0, -1.0, 0.5]
                    .map(|factor| Some(literal(NonZeroReal::new(factor).unwrap()))),
                frame: None,
            }),
            base: Some(PlacementBase::Parent),
            constraints: Vec::new(),
            packaged: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
    ]
}

/// §6.7: `Place.scale` is written after `placement`, a per-axis one with no
/// frame is its factors alone, and `null` is refused.
#[test]
fn a_place_states_the_scale_composed_with_its_placement() {
    let [unscaled, place] = places();
    let value = to_value(&place);
    let text = json::to_string(&place).unwrap();
    let at = |key: &str| text.find(&format!("\"{key}\":")).unwrap();
    assert!(at("placement") < at("scale") && at("scale") < at("base"));
    assert_eq!(
        value["scale"],
        json!({"kind": "per_axis", "value": {"factors": [
            {"kind": "literal", "value": 2.0},
            {"kind": "literal", "value": -1.0},
            {"kind": "literal", "value": 0.5},
        ]}})
    );
    assert!(to_value(&unscaled).get("scale").is_none());
    let mut text = value.clone();
    text["scale"] = serde_json::Value::Null;
    assert!(refuses::<Place>(&text.to_string()).contains("scale"));
}

fn occurrence_path(keys: &[u32]) -> OccurrencePath {
    OccurrencePath(
        keys.iter()
            .map(|&key| PathStep {
                occurrence: StepRef::Occurrence(occurrence(key)),
                configuration: None,
            })
            .collect(),
    )
}

fn rigid_groups() -> Vec<RigidGroup> {
    vec![
        RigidGroup {
            members: BTreeSet::from([
                occurrence_path(&[]),
                occurrence_path(&[5]),
                occurrence_path(&[5, 6]),
            ]),
            native_options: options(),
            source_settings: settings(),
        },
        RigidGroup {
            members: BTreeSet::new(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        },
    ]
}

/// §2.5: each value has one spelling, so a unit variant of an adjacently
/// tagged enum is its `kind` alone and refuses a stated `value`.
#[test]
fn every_adjacent_unit_variant_refuses_a_stated_value() {
    let readers: [(&'static str, Reader); 1] =
        [("ContextEffect", unit_variants::reads::<ContextEffect>)];
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/design/ops/assembly.rs");
    assert_units_refuse_value(&[file], &BTreeMap::from(readers));
}

#[test]
fn rigid_group_members_are_a_sorted_set_that_refuses_repeats() {
    let group = rigid_groups().remove(0);
    let mut wire = to_value(&group);
    let members = wire["members"].as_array().unwrap().clone();
    assert_eq!(members.len(), 3);
    assert_eq!(members[0], json!([]));
    wire["members"] = json!([members[1], members[1]]);
    assert!(refuses::<RigidGroup>(&wire.to_string()).contains("twice"));
}
