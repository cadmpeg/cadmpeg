// SPDX-License-Identifier: Apache-2.0
//! Writer-domain synthetic tests.
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

use crate::test_support::native_fixture::f3d_native_mut;

#[test]
fn generated_source_less_drops_act_without_segment_metadata() {
    use crate::records::act::ActEntity;

    let mut source_less = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let mut native = f3d_native_mut(&mut source_less);
    native.act_entities = vec![ActEntity::try_new(
        "f3d:generated:act-entity#7".into(),
        7,
        "0_985".into(),
        Some(crate::records::act::ActTableRow::new(0).unwrap()),
        crate::records::act::ActChannelGroup::try_new(
            100,
            Some(200),
            "261".to_owned().try_into().unwrap(),
            std::collections::BTreeMap::from([(
                "Appearance".into(),
                crate::records::identity::Located {
                    value: "11111111-2222-3333-4444-555555555555"
                        .to_owned()
                        .try_into()
                        .unwrap(),
                    offset: 120,
                },
            )]),
            None,
        )
        .unwrap(),
    )
    .unwrap()];
    drop(native);
    crate::test_support::assert_written_with_loss(
        &source_less,
        None,
        "export/native.records-omitted",
        "ACT records",
    );
}

#[test]
fn generated_f3d_regenerates_on_act_binding_divergence() {
    super::assert_protein_native_edit_declined("", |native| {
        native.act_entities[0]
            .set_channel_guid(
                "Appearance",
                String::from("dddddddd-1111-2222-3333-eeeeeeeeeeee")
                    .try_into()
                    .unwrap(),
            )
            .unwrap();
    });
}

#[test]
fn generated_f3d_regenerates_on_act_record_index_edit_without_metastream_edit() {
    super::assert_protein_native_edit_declined(
        "ACT component-link edit changes fields",
        |native| {
            native.act_component_links[0].record_index += 1;
        },
    );
}
