// SPDX-License-Identifier: Apache-2.0

use crate::test_support::pipe::{Config, Fixture};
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
        (super::pipe::POINT_GUID, 3_u32),
    )]);
    assert!(super::exact_point_data_construction(
        &fixture.bulk,
        &records,
        std::iter::once(&500_u32),
        &types
    )
    .is_none());
}
