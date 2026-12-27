// SPDX-License-Identifier: Apache-2.0
//! `Chamfer` scopes whose set list has no known layout.

use super::super::chamfer_set::{chamfer_statement, ChamferVersions};
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::loss::F3dLossCode;
use crate::test_support::indexed_header;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_ir::report::loss::LossNote;

const SCOPE: u32 = 90;

fn losses(corner_type: u32) -> Vec<LossNote> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"256", SCOPE);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&corner_type.to_le_bytes());
    bytes.extend_from_slice(&[0, 1]);
    bytes.extend_from_slice(&[0xff; 16]);
    bytes.resize(200, 0);
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#90",
        DesignFeatureKind::Chamfer,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 200;
            draft.layout_fixture_in_frame();
        })
        .unwrap();
    let mut losses = Vec::new();
    let statement = chamfer_statement(
        &bytes,
        &indexed_record_offsets_for_test(&bytes),
        &scope,
        ChamferVersions::default(),
        &[],
        &mut losses,
    );
    assert_eq!(statement, (None, None));
    losses
}

#[test]
fn a_set_list_that_no_layout_reads_is_one_loss() {
    assert_eq!(
        losses(1).iter().map(|loss| &loss.code).collect::<Vec<_>>(),
        [&F3dLossCode::FeatureChamferSetListUnread.kind()]
    );
}
