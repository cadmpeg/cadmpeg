// SPDX-License-Identifier: Apache-2.0
//! Optional archive recovery and required-member admission boundaries.

use crate::test_support::assembly_fixture::{
    f3d_without_brep, f3z_archive, f3z_with_shared_failing_member, XREF_ROLE,
};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::f3d_with_smbh;
use crate::{F3dCodec, F3dLossCode};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, InspectOptions};
use cadmpeg_ir::codec::CodecBackend;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

pub(super) fn damage_local_frame(bytes: &mut [u8], name: &str) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let snapshot = cadmpeg_container::ArchiveSnapshot::new(&ctx, root).unwrap();
    let entry = snapshot.entry(name).unwrap();
    let start = usize::try_from(entry.header_start).unwrap();
    bytes[start] ^= 1;
}

#[test]
fn unreadable_unrelated_members_preserve_geometry_source_image_and_named_loss() {
    let root = f3d_with_smbh(&synthetic_geometry_smbh());
    let preview = b"unrelated preview".to_vec();
    for name in [
        "preview.bin",
        "FusionAssetName[Active]/Previews/preview.png",
    ] {
        let original = f3z_archive("root.f3d", &[(name, &preview), ("root.f3d", &root)]);
        let baseline = crate::test_support::archive_session::decode(
            &mut Cursor::new(&original),
            &DecodeOptions::default(),
        )
        .unwrap();
        assert!(!baseline.ir().geometry.faces.is_empty());
        let mut changed = original;
        damage_local_frame(&mut changed, name);
        let decoded = cadmpeg_test_support::EditableDecodeResult::from(
            crate::test_support::archive_session::decode(
                &mut Cursor::new(&changed),
                &DecodeOptions::default(),
            )
            .unwrap(),
        );
        assert_eq!(decoded.ir().geometry, baseline.ir().geometry);
        assert_eq!(decoded.ir().model, baseline.ir().model);
        assert!(cadmpeg_check::validate::validate_neutral(decoded.ir())
            .unwrap()
            .is_ok());
        assert!(<F3dCodec as CodecBackend>::validate_native(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            decoded.ir(),
            None,
        )
        .unwrap()
        .is_empty());
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "decode/record.unreadable"));
        assert_eq!(
            decoded
                .source_fidelity()
                .retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
                .unwrap()
                .data(),
            Some(changed.as_slice())
        );
        let summary = F3dCodec
            .inspect(&mut Cursor::new(&changed), &InspectOptions::default())
            .unwrap();
        assert!(summary
            .losses
            .iter()
            .any(|loss| loss.code.to_string() == "decode/record.unreadable"));
    }
}

#[test]
fn unreadable_required_members_still_refuse_the_document() {
    let root = f3d_with_smbh(&synthetic_geometry_smbh());
    let original = f3z_archive("root.f3d", &[("root.f3d", &root), ("other.f3d", &root)]);
    for name in ["root.f3d", "Manifest.json", "DesignDescription.json"] {
        let mut changed = original.clone();
        damage_local_frame(&mut changed, name);
        assert!(
            crate::test_support::archive_session::decode(
                &mut Cursor::new(changed),
                &DecodeOptions::default()
            )
            .is_err(),
            "{name}"
        );
    }
    let mut changed = root;
    damage_local_frame(&mut changed, "Manifest.dat");
    assert!(crate::test_support::archive_session::decode(
        &mut Cursor::new(changed),
        &DecodeOptions::default()
    )
    .is_err());
}

#[test]
fn unreadable_referenced_document_withholds_the_occurrence_with_named_losses() {
    let component = f3d_with_smbh(&synthetic_geometry_smbh());
    let root = f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("component.f3d", XREF_ROLE)],
    );
    let mut changed = f3z_archive(
        "root.f3d",
        &[("root.f3d", &root), ("component.f3d", &component)],
    );
    let baseline = crate::test_support::archive_session::decode(
        &mut Cursor::new(&changed),
        &DecodeOptions::default(),
    )
    .unwrap();
    assert!(!baseline.ir().geometry.faces.is_empty());
    damage_local_frame(&mut changed, "component.f3d");
    let decoded = crate::test_support::archive_session::decode(
        &mut Cursor::new(changed),
        &DecodeOptions::default(),
    )
    .unwrap();
    assert!(decoded.ir().geometry.faces.is_empty());
    assert!(decoded.ir().geometry.surfaces.is_empty());
    // §3.3: the given-up member entry is the one loss of the member.
    let member = format!("part {} \"component.f3d\" ", crate::container::ENTRY_PART);
    let losses = &decoded.report().losses;
    assert_eq!(
        losses
            .iter()
            .filter(|loss| {
                loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                    && loss.message.starts_with(&member)
            })
            .count(),
        1,
        "{losses:?}"
    );
    assert!(!losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::XrefMemberUndecoded.kind()));
}

#[test]
fn each_member_part_links_to_its_own_member_definition() {
    let preview = "FusionAssetName[Active]/Previews/thumbnail.png";
    let member = || {
        let mut member = crate::test_support::zip_fixture::f3d_with_configuration(
            &synthetic_geometry_smbh(),
            preview,
            b"preview",
        );
        damage_local_frame(&mut member, preview);
        member
    };
    let (first, second) = (member(), member());
    let root = f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("first.f3d", "first-role"), ("second.f3d", "second-role")],
    );
    let archive = f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("first.f3d", &first),
            ("second.f3d", &second),
        ],
    );
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(
        crate::test_support::archive_session::decode(
            &mut Cursor::new(&archive),
            &DecodeOptions::default(),
        )
        .unwrap(),
    );
    let definitions = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .map(|definition| definition.id.as_str())
        .collect::<Vec<_>>();
    // §8.1: the root file's root definition and one File definition per
    // member.
    assert_eq!(definitions.len(), 3, "{definitions:?}");
    let stubs = decoded
        .ir()
        .native_unknowns("f3d")
        .unwrap()
        .into_iter()
        .filter(|stub| stub.id.as_str().contains("@source:part#"))
        .collect::<Vec<_>>();
    assert_eq!(stubs.len(), 2, "{stubs:?}");
    let mut owners = Vec::new();
    for stub in &stubs {
        let [link] = stub.links.as_slice() else {
            panic!("{} has one link: {:?}", stub.id, stub.links);
        };
        let (member, _) = stub.id.as_str().split_once("@source:part#").unwrap();
        assert_eq!(
            link.as_str(),
            format!(
                "f3d:xref:product-definition#{}",
                member.strip_prefix("f3d:").unwrap()
            ),
            "{}",
            stub.id
        );
        assert!(definitions.contains(&link.as_str()));
        owners.push(link.as_str());
        let retained = decoded
            .source_fidelity()
            .retained_record(stub.id.as_str())
            .expect("the part is named in the sidecar");
        assert_eq!(
            retained.untyped(),
            &std::collections::BTreeSet::from([cadmpeg_core::decode::ArenaClass::Model])
        );
    }
    owners.sort_unstable();
    owners.dedup();
    assert_eq!(owners.len(), 2, "each member owns its own part");
    let findings = cadmpeg_check::validate::validate_neutral(decoded.ir())
        .unwrap()
        .findings;
    assert!(
        !findings
            .iter()
            .any(|finding| finding.check == cadmpeg_ir::report::check::Check::NativeLinks),
        "{findings:#?}"
    );
    assert!(decoded
        .source_fidelity()
        .unrepresented()
        .contains(&cadmpeg_core::decode::ArenaClass::Model));
    assert!(<F3dCodec as CodecBackend>::validate_native(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        decoded.ir(),
        None,
    )
    .unwrap()
    .is_empty());
}

#[test]
fn failed_member_placed_by_two_parents_is_given_up_once() {
    let archive = f3z_with_shared_failing_member();
    let decoded = F3dCodec
        .decode(&mut Cursor::new(&archive), &DecodeOptions::default())
        .unwrap();
    // §3.3: one lost fact makes one report entry. The member's give-up
    // states the failure for both references.
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::XrefMemberUndecoded.kind()));
    let unreadable = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()
                && loss.message.starts_with(&format!(
                    "part {} \"component.f3d\" ",
                    crate::container::ENTRY_PART
                ))
        })
        .count();
    assert_eq!(unreadable, 1);
}

#[test]
fn classify_members_isolates_part_refusal_and_keeps_session_fatal() {
    use std::io::Write;
    use zip::CompressionMethod;

    let good = f3d_without_brep("component-design", "good.f3d", &[]);
    let mut bad_writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let deflated = cadmpeg_container::member_options(CompressionMethod::Deflated);
    bad_writer.start_file("Manifest.dat", deflated).unwrap();
    bad_writer.write_all(&[b'x'; 4096]).unwrap();
    let bad = bad_writer.finish().unwrap().into_inner();
    let archive = f3z_archive("good.f3d", &[("good.f3d", &good), ("bad.f3d", &bad)]);

    let arena = DecodeArena::new();
    let (scan_ctx, root) =
        DecodeContext::from_root_bytes(&archive, &arena, &DecodePolicy::default()).unwrap();
    let scan = crate::container::scan(&scan_ctx, root).unwrap();

    let mut part_policy = DecodePolicy::service();
    part_policy.limits.max_decompressed_bytes_per_expand = 64;
    let (part_ctx, _) = DecodeContext::from_root_bytes(&archive, &arena, &part_policy).unwrap();
    let session = crate::f3z::archive::classify_members(
        &part_ctx,
        &scan,
        &std::collections::BTreeMap::new(),
        false,
    )
    .expect("per-expand refusal on one member must not abort archive classification");
    assert!(part_ctx.resource_refusal().is_none());
    assert!(matches!(
        session.members.get("good.f3d"),
        Some(crate::f3z::archive::ClassifiedMember::Scanned { .. })
    ));
    assert!(matches!(
        session.members.get("bad.f3d"),
        Some(crate::f3z::archive::ClassifiedMember::Unreadable(_))
    ));

    let mut session_policy = DecodePolicy::service();
    session_policy.limits.max_decompressed_bytes_total = 32;
    let (session_ctx, _) =
        DecodeContext::from_root_bytes(&archive, &arena, &session_policy).unwrap();
    let error = crate::f3z::archive::classify_members(
        &session_ctx,
        &scan,
        &std::collections::BTreeMap::new(),
        false,
    )
    .err()
    .expect("total decompression ceiling must remain session-fatal");
    assert!(matches!(
        error,
        cadmpeg_core::CodecError::ResourceLimit(limit)
            if limit.scope == cadmpeg_core::decode::LimitScope::Session
    ));
}
