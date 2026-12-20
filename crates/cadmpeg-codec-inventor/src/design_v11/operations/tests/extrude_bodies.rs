// SPDX-License-Identifier: Apache-2.0

use super::*;

/// An extrude whose result collection names `names`, resolved against the
/// current bodies `current`.
fn extrude_over_bodies(names: &[&str], current: &[&str]) -> operation::Operation {
    let mut recorded = extrude_record();
    let operation::Operation::Extrude { bodies, .. } = &mut recorded else {
        panic!("extrude");
    };
    *bodies = maps::BodyOperand::grouped(
        "inventor:pmdc:object-collection#synthetic".to_owned(),
        names
            .iter()
            .map(|name| format!("inventor:pmdc:surface-body#{name}"))
            .collect(),
    );
    let current = current
        .iter()
        .map(|name| {
            (
                format!("inventor:pmdc:surface-body#{name}"),
                crate::feature::body_selection::tests::body(name),
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    recorded.resolve(&current, &std::collections::HashSet::new(), None, false);
    recorded
}

/// The named targets an extrude states, as wrapper names.
fn stated_target_names(value: &FeatureOperation) -> Vec<String> {
    let FeatureOperation::Extrude(value) = value else {
        panic!("extrude");
    };
    let Some(Boolean::Apply {
        targets: Some(Targets::Selected(selection)),
        ..
    }) = &value.output.boolean
    else {
        panic!("stated targets");
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("named targets");
    };
    members
        .as_slice()
        .iter()
        .map(
            |pick| match &pick.native.as_ref().expect("native name").value {
                cadmpeg_ir::design::names::NativeNameValue::Text(text) => text.to_string(),
                other => panic!("text name: {other:?}"),
            },
        )
        .collect()
}

#[test]
fn extrude_body_list_states_the_bodies_its_cut_changes() {
    let value = admit(&extrude_over_bodies(
        &["first", "second"],
        &["first", "second"],
    ));
    let FeatureOperation::Extrude(extrude) = &value else {
        panic!("extrude");
    };
    assert!(matches!(
        extrude.output.boolean,
        Some(Boolean::Apply {
            op: cadmpeg_ir::design::options::BooleanOp::Cut,
            ..
        })
    ));
    assert_eq!(
        stated_target_names(&value),
        [
            "inventor:pmdc:surface-body#first".to_string(),
            "inventor:pmdc:surface-body#second".to_string()
        ]
    );
    let FeatureOperation::Extrude(value) = value else {
        panic!("extrude");
    };
    let Some(Boolean::Apply {
        targets: Some(Targets::Selected(selection)),
        ..
    }) = value.output.boolean
    else {
        panic!("stated targets");
    };
    assert_eq!(
        selection
            .native
            .as_ref()
            .map(|group| group.as_slice().to_vec()),
        Some(vec!["inventor:pmdc:object-collection#synthetic".to_owned()])
    );
}

#[test]
fn extrude_body_list_states_only_the_named_bodies_of_several() {
    let value = admit(&extrude_over_bodies(&["first"], &["first", "second"]));
    assert_eq!(
        stated_target_names(&value),
        ["inventor:pmdc:surface-body#first".to_string()]
    );
}
