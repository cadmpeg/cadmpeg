// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::surfaces::exact_surface_untrim_operation;
use crate::test_support::indexed_header;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::feature::surface_ops::DesignSurfaceUntrimOperation;
const SCOPE: u32 = 40;
const OWNER: u32 = 41;
const FACE_GROUP: u32 = 44;
const FACE: u32 = 47;
fn marked(bytes: &mut Vec<u8>, record_index: u32) {
    bytes.push(1);
    bytes.extend_from_slice(&record_index.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
}
fn extension_owner(bytes: &mut Vec<u8>, extension: f64, scope: u32, ordinal: u32) -> usize {
    let start = bytes.len();
    indexed_header(bytes, *b"394", OWNER);
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[1, 1, 0, 0, 0]);
    marked(bytes, scope);
    bytes.extend_from_slice(&ordinal.to_le_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&extension.to_le_bytes());
    marked(bytes, OWNER + 1);
    bytes.extend_from_slice(&7u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    marked(bytes, scope);
    bytes.extend_from_slice(&[0; 2]);
    marked(bytes, OWNER + 2);
    bytes.push(0);
    marked(bytes, scope);
    indexed_header(bytes, *b"258", OWNER);
    start
}
struct UntrimFrame<'a> {
    zero_run: [u8; 10],
    loop_groups: &'a [u32],
    loop_type: u32,
    padded: bool,
    runs: [&'a [u32]; 3],
    table: &'a [u32],
    extension: f64,
    owner_count: usize,
    owner_scope: u32,
    owner_ordinal: u32,
    loop_count: Option<u32>,
    truncate_prefix: usize,
    scope_shift: u64,
    identity: &'a str,
}
impl UntrimFrame<'_> {
    fn all_loops() -> Self {
        Self {
            zero_run: [0; 10],
            loop_groups: &[],
            loop_type: 0,
            padded: true,
            runs: [&[], &[], &[FACE_GROUP]],
            table: &[OWNER, FACE_GROUP, FACE],
            extension: 0.3,
            owner_count: 1,
            owner_scope: SCOPE,
            owner_ordinal: 0,
            loop_count: None,
            truncate_prefix: 0,
            scope_shift: 0,
            identity: "00000000-0000-0000-0000-000000000000",
        }
    }

    fn decode(&self) -> (Option<DesignSurfaceUntrimOperation>, usize) {
        let (operation, owner_at, _) = self.decode_with_losses();
        (operation, owner_at)
    }

    fn decode_with_losses(
        &self,
    ) -> (
        Option<DesignSurfaceUntrimOperation>,
        usize,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    ) {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"393", SCOPE);
        bytes.extend_from_slice(&self.zero_run);
        bytes.extend_from_slice(
            &self
                .loop_count
                .unwrap_or_else(|| u32::try_from(self.loop_groups.len()).unwrap())
                .to_le_bytes(),
        );
        for group in self.loop_groups {
            marked(&mut bytes, *group);
        }
        marked(&mut bytes, OWNER);
        bytes.extend_from_slice(&self.loop_type.to_le_bytes());
        if self.padded {
            bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        for run in self.runs {
            bytes.extend_from_slice(&u32::try_from(run.len()).unwrap().to_le_bytes());
            for reference in run {
                marked(&mut bytes, *reference);
            }
        }
        bytes.extend_from_slice(&36u32.to_le_bytes());
        for unit in self.identity.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 3]);
        let reference_count_offset = bytes.len();
        bytes.extend_from_slice(&u32::try_from(self.table.len()).unwrap().to_le_bytes());
        for reference in self.table {
            marked(&mut bytes, *reference);
        }
        bytes.resize(bytes.len() + 120, 0);
        let frame_length = bytes.len();
        indexed_header(&mut bytes, *b"258", SCOPE);
        let mut owner_at = bytes.len();
        for index in 0..self.owner_count {
            let offset = extension_owner(
                &mut bytes,
                self.extension,
                self.owner_scope,
                self.owner_ordinal,
            );
            if index == 0 {
                owner_at = offset;
            }
        }
        let mut scope = DesignParameterScope::try_empty(
            "f3d:test:surface-untrim#1",
            DesignFeatureKind::SurfaceUntrim,
            SCOPE,
        )
        .unwrap();
        scope
            .try_edit(|draft| {
                draft.frame_length = u64_from_index(frame_length);
                draft.byte_offset = self.scope_shift;
                draft.reference_count_offset =
                    u64_from_index(reference_count_offset - self.truncate_prefix)
                        + self.scope_shift;
                draft.reference_members =
                    cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(
                        self.table.to_vec(),
                    );
                draft.layout_fixture_in_frame();
            })
            .unwrap();
        let mut losses = Vec::new();
        let operation = crate::test_support::with_decode_context(|ctx| {
            exact_surface_untrim_operation(
                ctx,
                &bytes,
                &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
                &scope,
                &mut losses,
            )
            .unwrap()
        });
        (operation, owner_at, losses)
    }
}
#[test]
fn impossible_counts_and_out_of_range_prefixes_stay_bounded() {
    for frame in [
        UntrimFrame {
            loop_count: Some(u32::MAX),
            ..UntrimFrame::all_loops()
        },
        UntrimFrame {
            truncate_prefix: 1,
            ..UntrimFrame::all_loops()
        },
        UntrimFrame {
            scope_shift: 100_000,
            ..UntrimFrame::all_loops()
        },
    ] {
        assert!(frame.decode().0.is_none());
    }
}
