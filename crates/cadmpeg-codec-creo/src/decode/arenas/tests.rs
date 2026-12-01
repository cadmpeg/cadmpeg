// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use crate::decode::arenas::fill;
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{Faces, Hole, HoleForm, Operation};
use crate::decode::parameter::test_support::{assignment, dimension};
use crate::decode::parameter::{Parameter, ParameterSource};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::feature::definitions::DimensionValue;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::scalar::PositiveLength;

fn properties(parameter: &Parameter) -> BTreeMap<String, String> {
    parameter
        .arena()
        .expect("arena parameter")
        .properties
        .into_iter()
        .map(|(name, value)| (name.as_str().to_owned(), value))
        .collect()
}

fn entries(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn an_unread_dimension_keeps_its_token() {
    let unread = dimension(3, DimensionValue::UnresolvedToken(vec![0x00, 0x0a, 0xff]));
    assert_eq!(unread.arena().expect("arena parameter").expression, "");
    assert_eq!(
        properties(&unread),
        entries(&[
            ("definition_id", "917"),
            ("dimension_type", "1"),
            ("direction_byte", "0"),
            ("external_id", "3"),
            ("source_ordinal", "0"),
            ("value_encoding", "three_byte_placeholder"),
            ("value_state", "unresolved"),
            ("value_token", "000aff"),
        ])
    );
}

#[test]
fn an_assignment_keeps_the_names_it_does_not_resolve() {
    let mut parameter = assignment(1, "x", "x2+t+a+b+c", None);
    parameter.name = "x#2".to_owned();
    if let ParameterSource::Assignment {
        ordinal,
        assignment,
        external,
        ambiguous,
        cyclic,
    } = &mut parameter.source
    {
        *ordinal = 4;
        assignment.dependencies = vec!["x2".to_owned(), "T".to_owned()];
        *external = vec!["a".to_owned(), "x2".to_owned()];
        *ambiguous = vec!["b".to_owned()];
        *cyclic = vec!["c".to_owned()];
    }
    assert_eq!(
        properties(&parameter),
        entries(&[
            ("activation", "active"),
            ("ambiguous_dependencies", "b"),
            ("cyclic_dependencies", "c"),
            ("external_dependencies", "a,x2"),
            ("independent_variables", "T"),
            ("source_assignment_ordinal", "4"),
            ("source_name", "x"),
        ])
    );
}

#[test]
fn the_arenas_stay_empty_where_they_cannot_hold_a_record() {
    let feature = |id: &str, operation| {
        let id = FeatureId::mint(format!("creo:model:feature#{id}")).expect("valid identity");
        FeatureRecord::new(id, operation)
    };
    let head = |diameter: f64| {
        Operation::Hole(Hole {
            entry: None,
            placements: Vec::new(),
            form: HoleForm::Counterbore {
                diameter: PositiveLength::new(diameter),
                depth: PositiveLength::new(1.0),
            },
            diameter: PositiveLength::new(2.0),
            depth: None,
            flat_bottom: false,
        })
    };
    let copied = |diameter: f64| {
        let mut carriers = SourceUnitCarriers::default();
        for feature in [
            feature(
                "1",
                Operation::Merge {
                    faces: Faces::Unread,
                },
            ),
            feature("2", head(diameter)),
        ] {
            carriers.admit_feature(feature).expect("feature admission");
        }
        let mut ir = CadIr::empty();
        fill(&carriers, &mut ir);
        ir.model.features.len()
    };
    assert_eq!(copied(4.0), 2);
    assert_eq!(copied(1.0), 0);
}
