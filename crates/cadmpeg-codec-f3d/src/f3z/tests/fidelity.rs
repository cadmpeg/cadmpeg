// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::smbh_geometry_fixture::synthetic_mixed_smbh;
use crate::test_support::zip_fixture::f3d_with_smbh;
use cadmpeg_ir::codec::DecodeOptions;
use std::io::Cursor;

fn malformed_design() -> cadmpeg_core::CodecError {
    cadmpeg_core::CodecError::malformed("injected design-intent failure")
}

/// The archive image is marked with what it keeps undecoded: at container
/// depth every class a member's parts can hold, at full depth what the root
/// member's own image left undecoded.
#[test]
fn the_archive_image_carries_what_its_members_leave_undecoded() {
    use cadmpeg_core::decode::{ArenaClass, DecodeDepth};
    let root = crate::test_support::zip_fixture::f3d_with_smbh_and_protein(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_history_smbh(),
    );
    let archive = f3z_archive("root.f3d", &[("root.f3d", &root)]);
    let image_marks = |depth| {
        let decoded = cadmpeg_ir::Codec::decode(
            &crate::F3dCodec,
            &mut Cursor::new(archive.clone()),
            &DecodeOptions {
                depth,
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        decoded
            .source_fidelity()
            .retained_record(crate::ids::FILE_SOURCE_IMAGE_ID)
            .expect("the unmerged archive retains its image")
            .untyped()
            .clone()
    };
    assert_eq!(
        image_marks(DecodeDepth::Container),
        [ArenaClass::Model, ArenaClass::Design].into()
    );
    assert!(image_marks(DecodeDepth::Design).is_empty());
    crate::decode::design_intent::inject_failure(malformed_design);
    assert_eq!(
        image_marks(DecodeDepth::Design),
        [ArenaClass::Design].into()
    );
}

#[test]
fn merged_archive_keeps_each_component_unknown_record_image_and_owner() {
    let component = f3d_with_smbh(&synthetic_mixed_smbh());
    let original = EditableDecodeResult::from(
        crate::test_support::archive_session::decode(
            &mut Cursor::new(component.clone()),
            &DecodeOptions::default(),
        )
        .unwrap(),
    );
    let unknowns = original.ir().native_unknowns("f3d").unwrap();
    assert!(!unknowns.is_empty());
    let root = f3d_without_brep("assembly-design", "root.f3d", &[("comp.f3d", XREF_ROLE)]);
    let archive = f3z_archive("root.f3d", &[("root.f3d", &root), ("comp.f3d", &component)]);
    let decoded = EditableDecodeResult::from(
        crate::test_support::archive_session::decode(
            &mut Cursor::new(archive),
            &DecodeOptions::default(),
        )
        .unwrap(),
    );
    for unknown in unknowns {
        let source_id = unknown.id.as_str();
        let original_record = original
            .source_fidelity()
            .retained_record(source_id)
            .unwrap();
        let suffix = source_id.strip_prefix("f3d:").unwrap();
        let id = format!("f3d:comp.f3d@{suffix}");
        let retained = decoded
            .source_fidelity()
            .retained_record(&id)
            .expect("merged unknown has its source record");
        assert_eq!(retained.data(), original_record.data());
        assert_eq!(retained.sha256(), original_record.sha256());
        assert_eq!(retained.offset(), original_record.offset());
        assert_eq!(retained.byte_len(), original_record.byte_len());
        let owner = format!("f3d:comp.f3d@{}", original_record.stream());
        assert_eq!(retained.stream(), owner);
        if let Some(provenance) = decoded.source_fidelity().annotations.provenance.get(&id) {
            assert_eq!(provenance.stream(), owner);
        }
    }
    let source_image = "f3d:comp.f3d@file:source-image#0";
    assert_eq!(
        decoded
            .source_fidelity()
            .retained_record(source_image)
            .unwrap()
            .data(),
        Some(component.as_slice())
    );
    assert!(decoded
        .source_fidelity()
        .retained_record(crate::ids::FILE_SOURCE_IMAGE_ID)
        .is_none());
}

#[test]
fn a_two_member_archive_reads_the_root_history() {
    let root = crate::test_support::zip_fixture::f3d_with_smbh_and_protein(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_history_smbh(),
    );
    let other = f3d_without_brep("assembly-design", "other.f3d", &[]);
    let archive = f3z_archive("root.f3d", &[("root.f3d", &root), ("other.f3d", &other)]);
    let options = DecodeOptions::default();
    let standalone = EditableDecodeResult::from(
        crate::test_support::archive_session::decode(&mut Cursor::new(root), &options).unwrap(),
    );
    let composed = EditableDecodeResult::from(
        crate::test_support::archive_session::decode(&mut Cursor::new(archive), &options).unwrap(),
    );
    assert_eq!(
        composed.ir().design.evaluations,
        standalone.ir().design.evaluations
    );
}

#[test]
fn a_part_member_projects_its_stored_timeline_states() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::test_support::reverse_normal::{timeline, STREAM};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let part = crate::test_support::zip_fixture::f3d_with_smbh_and_protein(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_insert_history_smbh(),
    );
    let root = f3d_without_brep("assembly-design", "root.f3d", &[("part.f3d", XREF_ROLE)]);
    let archive = f3z_archive("root.f3d", &[("root.f3d", &root), ("part.f3d", &part)]);
    let arena = DecodeArena::new();
    let (ctx, view) =
        DecodeContext::from_root_bytes(&archive, &arena, &DecodePolicy::default()).unwrap();
    let session = crate::F3dCodec.open_archive(&ctx, view).unwrap();
    let mut members = session
        .members()
        .iter()
        .map(|member| session.decode_member(member.id()).unwrap())
        .collect::<Vec<_>>();
    let part = members
        .iter_mut()
        .find(|member| member.id() == "part.f3d")
        .unwrap();
    let decoded = part.decoded.as_mut().unwrap().as_mut().unwrap();
    let scopes = [1, 2].map(|state| {
        let record = 100 + u32::try_from(state).expect("state index fits u32");
        let mut scope = DesignParameterScope::empty(
            &format!("{STREAM}:design-parameter-scope#{record}"),
            DesignFeatureKind::BaseFeature,
            record,
        );
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(state);
                draft.previous_history_state_id = Some(state - 1);
                draft.layout_fixture_tail();
            })
            .unwrap();
        scope
    });
    let namespace = decoded
        .ir
        .native
        .namespace_mut(cadmpeg_ir::codec_id!("f3d"));
    namespace
        .set_arena(&ctx, "design_parameter_scopes", &scopes)
        .unwrap();
    namespace
        .set_arena(&ctx, "design_feature_timelines", &[timeline(&[101, 102])])
        .unwrap();
    let composed = session.compose(members, &Default::default()).unwrap();
    assert_eq!(composed.ir().design.evaluations.len(), 1);
    assert!(composed.ir().design.evaluations[0]
        .id
        .as_str()
        .ends_with(":evaluation#after-101"));
    assert!(composed
        .ir()
        .design
        .evaluations
        .iter()
        .all(|evaluation| { evaluation.id.as_str().starts_with("f3d:part.f3d@") }));
}
