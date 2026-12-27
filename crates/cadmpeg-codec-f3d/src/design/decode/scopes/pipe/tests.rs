// SPDX-License-Identifier: Apache-2.0

use crate::test_support::pipe::{Config, Fixture, Layout, References, SectionFrame};
use cadmpeg_f3d_native::records::feature::scope::DesignScopePayload;
use cadmpeg_f3d_native::records::feature::work_geometry::POINT_DATA_TYPE_GUID;

#[test]
fn pipe_point_input_count_rejects_an_unbounded_run() {
    let mut fixture = Fixture::new(Config {
        point_version: Some(3),
        ..Default::default()
    });
    let paired = usize::try_from(
        fixture
            .secondary
            .iter()
            .find(|(id, _)| *id == 500)
            .unwrap()
            .1,
    )
    .unwrap();
    fixture.bulk[paired - 15..paired - 11].copy_from_slice(&u32::MAX.to_le_bytes());
    let records = crate::metastream::IndexedRecordOffsets::build(&fixture.bulk);
    let types = crate::design::decode::meta::StreamTypes::from_iter([(
        500_u64,
        (POINT_DATA_TYPE_GUID, 3_u32),
    )]);
    assert!(super::exact_point_data_construction(
        &fixture.bulk,
        &records,
        std::iter::once(&500_u32),
        &types
    )
    .is_none());
}

#[test]
fn pipe_with_typed_references_states_its_controls_and_section() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (legacy, operation, shape) in [(false, 4, 0), (true, 2, 1), (true, 1, 2)] {
        let fixture = Fixture::new(Config {
            legacy,
            operation,
            section: Some(SectionFrame::of(shape)),
            layout: Layout {
                references: References::Typed,
                ..Default::default()
            },
            ..Default::default()
        });
        let native = fixture.decode(&ctx).unwrap();
        let scope = &native.design_parameter_scopes[0];
        let DesignScopePayload::Pipe(Some(pipe)) = scope.payload() else {
            panic!("a Pipe with typed references")
        };
        let prefix = if legacy { 32 } else { 28 };
        assert_eq!(pipe.operation_offset + 6, prefix);
        assert_eq!(pipe.record_indexes, [100, 103, 106, 109]);
        let section = pipe.section.expect("the section");
        assert_eq!(section.shape_value, shape);
        assert_eq!(section.shape_offset, prefix + 307);
        for (id, (_, start)) in pipe.record_indexes.iter().zip(&fixture.records[1..]) {
            let owner = native
                .design_parameter_owners
                .iter()
                .find(|owner| owner.record_index() == *id)
                .unwrap();
            assert_eq!(owner.frame_length(), 303);
            assert_eq!(owner.evaluated_value_offset(), start + 80);
        }
    }
}

#[test]
fn a_typed_pipe_section_must_name_the_owners_of_the_scope() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let native = Fixture::new(Config {
        section: Some(SectionFrame {
            path: 200,
            ..SectionFrame::of(1)
        }),
        layout: Layout {
            references: References::Typed,
            ..Default::default()
        },
        ..Default::default()
    })
    .decode(&ctx)
    .unwrap();
    let DesignScopePayload::Pipe(Some(pipe)) = native.design_parameter_scopes[0].payload() else {
        panic!("a Pipe with typed references")
    };
    assert_eq!(pipe.section, None);
}
