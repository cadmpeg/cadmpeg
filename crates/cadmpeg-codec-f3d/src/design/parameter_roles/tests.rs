// SPDX-License-Identifier: Apache-2.0

use super::ParameterRoles;
use crate::design::test_support::parameter_owner_wire;
use crate::loss::F3dLossCode;
use crate::test_support::sketch_relations::relation_fixture_records;
use crate::test_support::sketch_text::neutral_text_record;
use cadmpeg_f3d_native::records::{
    feature::scope::{DesignFeatureKind, DesignParameterScope},
    parameters::{
        DesignParameter, DesignParameterDraft, DesignParameterKind, DesignParameterOwner,
        DesignParameterSource,
    },
    sketch_geometry::{SketchText, SketchTextLayout},
    sketch_relations::{SketchPatternDefinition, SketchRelation},
};
use DesignParameterKind::{Dimension, Feature};

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn parameter(source_kind: &str, owner: Option<u32>) -> DesignParameter {
    DesignParameter::try_from(DesignParameterDraft {
        id: format!("{STREAM}:design-parameter#900"),
        byte_offset: 0,
        class_tag: "301".to_owned().try_into().unwrap(),
        record_index: 900,
        source_ordinal: 0,
        source: DesignParameterSource::new(source_kind.into(), owner, None).unwrap(),
        expression: "2".into(),
        expression_offset: 40,
        source_kind_offset: 60,
        unit: None,
        name: "d1".into(),
        name_offset: 80,
        evaluated_value: 2.0,
        evaluated_value_offset: 90,
    })
    .unwrap()
}

/// An owner whose scope has its own record index, which is the one reference
/// of an empty scope.
fn owner(record: u32) -> DesignParameterOwner {
    parameter_owner_wire(STREAM, record, record)
        .try_into()
        .unwrap()
}

fn scope(kind: DesignFeatureKind, record: u32) -> DesignParameterScope {
    DesignParameterScope::try_empty(&format!("{STREAM}:scope#{record}"), kind, record).unwrap()
}

fn pattern() -> (SketchRelation, u32) {
    relation_fixture_records()
        .iter()
        .filter(|case| case.pattern_neutral_state.is_some())
        .map(crate::test_support::sketch_relations::RelationRecordCase::decode)
        .find_map(|relation| match relation.definition.pattern()? {
            SketchPatternDefinition::Circular {
                count_parameter, ..
            } => Some((relation.clone(), (*count_parameter)?)),
            _ => None,
        })
        .unwrap()
}

fn text(height: u32) -> SketchText {
    let mut text = neutral_text_record();
    text.id = format!("{STREAM}:sketch-text#20");
    text.layout = SketchTextLayout::TextexTag {
        width_factor: cadmpeg_ir::scalar::NonNegativeReal::new(1.0).unwrap(),
        alignment: None,
        first_reference: Some(height),
        second_reference: None,
        placement: text.placement(),
    };
    text
}

#[test]
fn the_scope_of_the_owner_decides_the_role_whatever_the_source_kind_says() {
    let (pattern, count) = pattern();
    let height = count + 1;
    let relations = [pattern];
    let texts = [text(height)];
    let own = count + 2;
    for (kind, record, source_kind, named, stated) in [
        (
            DesignFeatureKind::Sketch,
            own,
            "Lineare Bemaßung",
            Feature,
            Dimension,
        ),
        (
            DesignFeatureKind::Sketch,
            own,
            "Linear Dimension-2",
            Dimension,
            Dimension,
        ),
        (
            DesignFeatureKind::Sketch,
            count,
            "Muster-2",
            Dimension,
            Feature,
        ),
        (
            DesignFeatureKind::Sketch,
            height,
            "Text-2",
            Dimension,
            Feature,
        ),
        (
            DesignFeatureKind::Extrude,
            own,
            "Extrusion-2",
            Dimension,
            Feature,
        ),
        (
            DesignFeatureKind::Extrude,
            own,
            "AlongDistance",
            Feature,
            Feature,
        ),
    ] {
        let owners = [owner(record)];
        let scopes = [scope(kind, record)];
        let roles = ParameterRoles::new(&owners, &scopes, &[], &relations, &texts);
        let mut parameters = [parameter(source_kind, Some(record))];
        assert_eq!(parameters[0].kind(), named, "{source_kind}");
        assert!(roles.settle(&mut parameters).is_none(), "{source_kind}");
        assert_eq!(parameters[0].kind(), stated, "{source_kind}");
        let stored = cadmpeg_core::serde_erase::json::to_value(&parameters[0]).unwrap();
        assert_eq!(
            cadmpeg_core::serde_erase::json::from_value::<DesignParameter>(stored).unwrap(),
            parameters[0],
            "{source_kind}"
        );
    }
}

#[test]
fn a_role_that_only_the_source_kind_suggests_is_an_assumption() {
    let owners = [owner(70)];
    let roles = ParameterRoles::new(&owners, &[], &[], &[], &[]);
    for (source_kind, owner, kind, assumed) in [
        ("Linear Dimension-2", Some(70), Dimension, true),
        ("AlongDistance", Some(70), Feature, true),
        ("Lineare Bemaßung", Some(71), Feature, true),
        ("Linear Dimension-2", None, Dimension, true),
        ("AlongDistance", None, Feature, false),
        ("User Parameter", None, DesignParameterKind::User, false),
    ] {
        let mut parameters = [parameter(source_kind, owner)];
        let loss = roles.settle(&mut parameters);
        assert_eq!(parameters[0].kind(), kind, "{source_kind} {owner:?}");
        assert_eq!(
            loss.map(|loss| loss.code),
            assumed.then(|| F3dLossCode::ParameterRoleAssumed.kind()),
            "{source_kind} {owner:?}"
        );
    }
}

#[test]
fn a_detached_parameter_has_no_role_to_assume() {
    let roles = ParameterRoles::new(&[], &[], &[], &[], &[]);
    let mut parameters = [parameter("AlongDistance", Some(71))];
    parameters[0].mark_detached();
    assert!(roles.settle(&mut parameters).is_none());
}
