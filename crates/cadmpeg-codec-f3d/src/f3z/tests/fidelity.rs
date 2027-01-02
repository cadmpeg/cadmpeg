// SPDX-License-Identifier: Apache-2.0

use crate::test_support::history::settled_histories;
use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::smbh_geometry_fixture::synthetic_mixed_smbh;
use crate::test_support::zip_fixture::f3d_with_smbh;
use cadmpeg_ir::codec::DecodeOptions;
use std::io::Cursor;

fn malformed_design() -> cadmpeg_core::CodecError {
    cadmpeg_core::CodecError::malformed("injected design-intent failure")
}

#[test]
fn the_archive_image_carries_what_its_members_leave_undecoded() {
    use cadmpeg_core::decode::{ArenaClass, DecodeDepth};
    let root = crate::test_support::zip_fixture::f3d_with_smbh_and_protein(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_history_smbh(),
    );
    let archive = f3z_archive("root.f3d", &[("root.f3d", &root)]);
    let image_marks = |depth: DecodeDepth| {
        let decoded = cadmpeg_ir::Codec::decode(
            &crate::F3dCodec,
            &mut Cursor::new(archive.clone()),
            &DecodeOptions {
                demand: depth.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
        decoded
            .source_fidelity()
            .retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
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
        if let Some(provenance) = decoded
            .source_fidelity()
            .annotations
            .provenance
            .get(id.as_str())
        {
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
        .retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
        .is_none());
}

fn part_member_with_states() -> EditableDecodeResult {
    use crate::test_support::reverse_normal::{timeline, STREAM};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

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
        let mut scope = DesignParameterScope::try_empty(
            &format!("{STREAM}:design-parameter-scope#{record}"),
            DesignFeatureKind::BaseFeature,
            record,
        )
        .unwrap();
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
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(&ctx, namespace, &scopes).unwrap();
    namespace
        .set_arena(&ctx, "design_feature_timelines", &[timeline(&[101, 102])])
        .unwrap();
    let composed =
        EditableDecodeResult::from(session.compose(members, &Default::default()).unwrap());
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
    composed
}

fn member_with_created_component(held: bool) -> (Vec<String>, Vec<String>) {
    use crate::test_support::reverse_normal::{timeline, STREAM};
    use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_f3d_native::records::feature::component_item::{
        DesignComponentItem, COLLECTION_REFERENCE,
    };
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use cadmpeg_f3d_native::records::identity::Located;

    let smbh =
        crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_insert_history_smbh();
    let history = cadmpeg_f3d_native::history_records::framing::HistoryHeaderIndex::read(
        &smbh,
        cadmpeg_asm::kernel_header::RefWidth::Eight,
        0,
    )
    .expect("the history reads")
    .history("FusionAssetName[Active]/Breps.BlobParts/BREP.synthetic.smbh");
    let first = history
        .states()
        .iter()
        .find(|state| state.state_id == 1)
        .expect("the first state")
        .id
        .clone();
    let part = crate::test_support::zip_fixture::f3d_with_smbh_and_protein(&smbh);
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
    part.walk.scope_histories = settled_histories([(
        format!("{STREAM}:design-parameter-scope#102"),
        history.id.clone(),
    )]);
    if held {
        part.walk.facts.body_states.insert(first);
    }
    let decoded = part.decoded.as_mut().unwrap().as_mut().unwrap();
    let scopes = [(101, 2), (102, 1)].map(|(record, previous)| {
        let mut scope = DesignParameterScope::try_empty(
            &format!("{STREAM}:design-parameter-scope#{record}"),
            DesignFeatureKind::BaseFeature,
            record,
        )
        .unwrap();
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(2);
                draft.previous_history_state_id = Some(previous);
                draft.layout_fixture_tail();
            })
            .unwrap();
        if record == 102 {
            scope.component_item = Some(DesignComponentItem {
                item: Located {
                    value: 50,
                    offset: 0,
                },
                collection: Located {
                    value: 40,
                    offset: scope.paired_byte_offset() + u64_from_index(COLLECTION_REFERENCE + 1),
                },
            });
        }
        scope
    });
    let namespace = decoded
        .ir
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
    cadmpeg_f3d_native::native::set_parameter_scopes_arena(&ctx, namespace, &scopes).unwrap();
    namespace
        .set_arena(&ctx, "design_feature_timelines", &[timeline(&[50, 101])])
        .unwrap();
    let composed =
        EditableDecodeResult::from(session.compose(members, &Default::default()).unwrap());
    let evaluated = composed
        .ir()
        .design
        .evaluations
        .iter()
        .map(|evaluation| evaluation.id.as_str().to_owned())
        .collect();
    let unread = composed
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::F3dLossCode::HistoryStateUnread.kind())
        .map(|loss| loss.message.clone())
        .collect();
    (evaluated, unread)
}

#[test]
fn a_created_component_of_a_member_whose_first_state_holds_a_body_is_not_placed() {
    let of_item = |found: &[String]| found.iter().any(|id| id.ends_with("after-50"));
    let (evaluated, unread) = member_with_created_component(false);
    assert!(of_item(&evaluated), "{evaluated:?}");
    assert!(unread.is_empty(), "{unread:#?}");
    let (evaluated, unread) = member_with_created_component(true);
    assert!(!of_item(&evaluated), "{evaluated:?}");
    assert!(
        unread.iter().any(|message| message.contains("50")),
        "{unread:#?}"
    );
}

#[test]
fn a_member_scope_keeps_evaluations_when_an_owned_body_has_no_stored_state() {
    let mut composed = part_member_with_states();
    let mut losses = Vec::new();
    let mut ir = composed.ir_mut();
    let evaluations = ir.design.evaluations.clone();
    let definition = evaluations[0].scope.clone();
    let scope = ir
        .design
        .scopes
        .iter()
        .find(|scope| scope.definition == definition)
        .unwrap();
    let current = scope.current.clone();
    let unproduced = scope.unproduced.clone();
    let held = ir
        .geometry
        .bodies
        .iter()
        .find(|body| current.iter().any(|state| state.bodies.contains(&body.id)))
        .unwrap()
        .clone();
    let silent = (10..30)
        .map(|body| {
            cadmpeg_ir::ids::BodyId::mint(format!("f3d:part.f3d@brep:body#silent{body}")).unwrap()
        })
        .collect::<Vec<_>>();
    ir.geometry.bodies.extend(silent.iter().map(|id| {
        let mut body = held.clone();
        body.id = id.clone();
        body
    }));
    ir.model
        .product_definitions
        .iter_mut()
        .find(|owner| owner.id == definition)
        .unwrap()
        .bodies
        .extend(silent.iter().cloned());
    crate::design_v11::mark_incomplete_scopes(&mut ir, &mut losses);
    let scope = ir
        .design
        .scopes
        .iter()
        .find(|scope| scope.definition == definition)
        .unwrap();
    assert_eq!(
        scope.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert_eq!(scope.current, current);
    assert_eq!(scope.unproduced, unproduced);
    assert!(silent.iter().all(|body| !scope.unproduced.contains(body)));
    assert_eq!(ir.design.evaluations, evaluations);
    let loss = losses
        .iter()
        .find(|loss| loss.code == crate::loss::F3dLossCode::HistoryStatesUnread.kind())
        .expect("the unstated states");
    for body in &silent {
        assert!(loss.message.contains(body.as_str()), "{}", loss.message);
    }
    let findings = cadmpeg_check::validate::validate_neutral(&ir)
        .unwrap()
        .findings;
    assert!(!findings.iter().any(|finding| finding.rule.as_str() == "design.body-definition-scope-spans-belongs-no"), "{findings:#?}");
}

#[test]
fn t26_zero_copy_root_and_outer_f3z_arc_parity_and_evictable_member_entry_buffers_across_all_three_scan_paths(
) {
    use crate::test_support::history_stream::DesignScale;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
    use cadmpeg_ir::codec::{Codec, ContentDigest};
    use cadmpeg_ir::report::strictness::Strictness;
    use std::collections::BTreeMap;
    use std::io::Write as _;
    use std::sync::Arc;
    use zip::CompressionMethod;

    // 1. Standalone root Arc<[u8]> zero-copy pointer+length parity via DecodeContext::with_source_image
    let standalone_bytes = crate::test_support::zip_fixture::f3d_with_smbh_and_protein(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_insert_history_smbh(),
    );
    let root_arc: Arc<[u8]> = Arc::from(standalone_bytes.as_slice());
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&root_arc, &arena, &DecodePolicy::default()).unwrap();
    let ctx = ctx.with_source_image(Arc::clone(&root_arc));
    let standalone_decoded = crate::F3dCodec
        .decode_with_context(
            &ctx,
            View::over_retained(&root_arc),
            &Strictness::default(),
            ContentDigest::Omit,
        )
        .unwrap();
    let retained_standalone = standalone_decoded
        .source_fidelity()
        .retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
        .expect("standalone source_image retained")
        .data()
        .expect("inline bytes");
    assert!(
        std::ptr::eq(retained_standalone.as_ptr(), root_arc.as_ptr())
            && retained_standalone.len() == root_arc.len(),
        "standalone retain_image must reuse root Arc<[u8]> with exact pointer+length identity"
    );

    // Mismatched pointer (distinct allocation with identical bytes) must NOT falsely alias,
    // and checkpoint.resume keeps source_image == None.
    let copy_buf = standalone_bytes.clone();
    let resumed_arena = DecodeArena::new();
    let resumed = ctx.checkpoint().resume(&resumed_arena);
    assert!(resumed.source_image().is_none());
    let non_aliased = crate::decode::preserve_source_image_with_ctx(&ctx, &copy_buf, None).unwrap();
    let non_aliased_bytes = non_aliased.data().unwrap();
    assert!(!std::ptr::eq(non_aliased_bytes.as_ptr(), root_arc.as_ptr()));
    assert_eq!(non_aliased_bytes, copy_buf.as_slice());

    // 2a. Unmerged outer .f3z Arc<[u8]> zero-copy pointer+length parity (f3z.rs:197)
    let single_f3z_bytes = f3z_archive("root.f3d", &[("root.f3d", &standalone_bytes)]);
    let single_f3z_arc: Arc<[u8]> = Arc::from(single_f3z_bytes.as_slice());
    let single_f3z_arena = DecodeArena::new();
    let (single_f3z_ctx, _) = DecodeContext::from_root_bytes(
        &single_f3z_arc,
        &single_f3z_arena,
        &DecodePolicy::default(),
    )
    .unwrap();
    let single_f3z_ctx = single_f3z_ctx.with_source_image(Arc::clone(&single_f3z_arc));
    let single_f3z_decoded = crate::F3dCodec
        .decode_with_context(
            &single_f3z_ctx,
            View::over_retained(&single_f3z_arc),
            &Strictness::default(),
            ContentDigest::Omit,
        )
        .unwrap();
    let retained_outer = single_f3z_decoded
        .source_fidelity()
        .retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
        .expect("unmerged outer f3z source_image retained")
        .data()
        .expect("inline outer bytes");
    assert!(
        std::ptr::eq(retained_outer.as_ptr(), single_f3z_arc.as_ptr())
            && retained_outer.len() == single_f3z_arc.len(),
        "outer .f3z retention must reuse root Arc<[u8]> with exact pointer+length identity"
    );

    // 2b. Merged multi-member .f3z keeps member source_image fidelity (distinct from outer Arc)
    let root_member = f3d_without_brep("assembly-design", "root.f3d", &[("part.f3d", XREF_ROLE)]);
    let f3z_bytes = f3z_archive(
        "root.f3d",
        &[("root.f3d", &root_member), ("part.f3d", &standalone_bytes)],
    );
    let f3z_arc: Arc<[u8]> = Arc::from(f3z_bytes.as_slice());
    let f3z_arena = DecodeArena::new();
    let (f3z_ctx, _) =
        DecodeContext::from_root_bytes(&f3z_arc, &f3z_arena, &DecodePolicy::default()).unwrap();
    let f3z_ctx = f3z_ctx.with_source_image(Arc::clone(&f3z_arc));
    let f3z_decoded = crate::F3dCodec
        .decode_with_context(
            &f3z_ctx,
            View::over_retained(&f3z_arc),
            &Strictness::default(),
            ContentDigest::Omit,
        )
        .unwrap();
    assert!(
        f3z_decoded
            .source_fidelity()
            .retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
            .is_none(),
        "merged multi-member archive drops outer source_image in favor of per-member images"
    );
    let member_retained = f3z_decoded
        .source_fidelity()
        .retained_record("f3d:part.f3d@file:source-image#0")
        .expect("member source_image retained")
        .data()
        .expect("inline member bytes");
    assert_eq!(member_retained, standalone_bytes.as_slice());
    assert!(!std::ptr::eq(member_retained.as_ptr(), f3z_arc.as_ptr()));

    // 3. Evictable .f3z member history entry buffers across ALL THREE scan paths
    //    (with_member_history_scan, with_member_scan / ScanScope::Full,
    //    with_charged_member_history_scan)!
    let smbh_payload = DesignScale {
        states: 6,
        bodies: 6,
        faces_per_body: 2,
        updates_per_state: 1,
    }
    .history_smbh();
    assert!(smbh_payload.len() >= 4096);
    let brep_names: Vec<String> = (0..8).map(|i| format!("BREP.{i}.smbh")).collect();
    let multi_member = {
        let deflated = cadmpeg_container::member_options(CompressionMethod::Deflated);
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
        for name in &brep_names {
            zip.start_file(
                format!("FusionAssetName[Active]/Breps.BlobParts/{name}"),
                deflated,
            )
            .unwrap();
            zip.write_all(&smbh_payload).unwrap();
        }
        zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
            .unwrap();
        zip.start_file("FusionAssetName[Active]/Design1/MetaStream.dat", stored)
            .unwrap();
        zip.finish().unwrap().into_inner()
    };
    let multi_f3z = f3z_archive(
        "root.f3d",
        &[("root.f3d", &multi_member), ("part.f3d", &multi_member)],
    );

    let scan_arena = DecodeArena::new();
    let (outer_ctx, outer_root) =
        DecodeContext::from_root_bytes(&multi_f3z, &scan_arena, &DecodePolicy::default()).unwrap();
    let mut outer_scan = crate::container::scan(&outer_ctx, outer_root).unwrap();
    // Install a tight pool budget (~2 entries worth) so 8 compressed histories MUST evict individually!
    let tight_budget = u64::try_from(smbh_payload.len() * 2 + 1024).unwrap();
    let tight_pool = Arc::new(crate::archive_pool::HistoryArchivePool::with_budget(
        tight_budget,
    ));
    outer_scan.history_pool = Arc::clone(&tight_pool);
    let archive_session =
        crate::f3z::archive::classify_members(&outer_ctx, &outer_scan, &BTreeMap::new(), false)
            .unwrap();

    // Path 1: with_member_history_scan
    archive_session
        .with_member_history_scan(&outer_scan, "part.f3d", 2, |scan| {
            let names: Vec<String> = crate::container::history_breps(scan)
                .map(|b| b.name.clone())
                .collect();
            assert_eq!(names.len(), 8);
            for name in &names {
                assert!(
                    !scan.retains_entry_payload(name),
                    "with_member_history_scan must not pin {name} in inflated_entries"
                );
            }
            let sources = scan.history_brep_sources();
            assert_eq!(sources.len(), names.len());
            for name in &names {
                sources[name].with_bytes(|bytes| {
                    assert_eq!(bytes, smbh_payload.as_slice());
                    Ok(())
                })?;
            }
            assert!(
                !tight_pool.is_raw_resident(&crate::archive_pool::RawBufferKey::new(
                    "part.f3d", &names[0]
                )),
                "earliest member history entry must have been evicted individually from Tier 1"
            );
            Ok(())
        })
        .unwrap();
    assert!(
        tight_pool.stats().tier1_evictions > 0,
        "Path 1 (with_member_history_scan) must evict inactive member buffers under tight budget"
    );
    assert!(tight_pool.ledger().live_bytes() <= tight_budget);

    // Path 2: with_member_scan (ScanScope::Full)
    let evictions_before_p2 = tight_pool.stats().tier1_evictions;
    archive_session
        .with_member_scan(&outer_scan, "part.f3d", |scan| {
            assert!(
                scan.source_image_arc.is_some(),
                "member ContainerScan carries its own Arc<[u8]>"
            );
            let names: Vec<String> = crate::container::history_breps(scan)
                .map(|b| b.name.clone())
                .collect();
            assert_eq!(names.len(), 8);
            for name in &names {
                assert!(
                    !scan.retains_entry_payload(name),
                    "with_member_scan (ScanScope::Full) must not pin {name} in inflated_entries"
                );
                scan.with_entry_bytes(name, |bytes| {
                    assert_eq!(bytes, smbh_payload.as_slice());
                    Ok(())
                })?;
            }
            Ok(())
        })
        .unwrap();
    assert!(
        tight_pool.stats().tier1_evictions > evictions_before_p2,
        "Path 2 (with_member_scan / ScanScope::Full) must evict inactive member buffers under tight budget"
    );
    assert!(tight_pool.ledger().live_bytes() <= tight_budget);

    // Path 3: with_charged_member_history_scan (root member)
    let evictions_before_p3 = tight_pool.stats().tier1_evictions;
    archive_session
        .with_charged_member_history_scan(&outer_ctx, &outer_scan, "root.f3d", 2, |_local, scan| {
            let names: Vec<String> = crate::container::history_breps(scan)
                .map(|b| b.name.clone())
                .collect();
            assert_eq!(names.len(), 8);
            for name in &names {
                assert!(
                    !scan.retains_entry_payload(name),
                    "with_charged_member_history_scan must not pin {name} in inflated_entries"
                );
                scan.with_entry_bytes(name, |bytes| {
                    assert_eq!(bytes, smbh_payload.as_slice());
                    Ok(())
                })?;
            }
            Ok(())
        })
        .unwrap();
    assert!(
        tight_pool.stats().tier1_evictions > evictions_before_p3,
        "Path 3 (with_charged_member_history_scan) must evict inactive member buffers under tight budget"
    );
    assert!(tight_pool.ledger().live_bytes() <= tight_budget);
}

/// The item changes the history after its linked scope does, so the linked
/// scope is a part of the item where both bind this history.
#[test]
fn an_archive_root_keeps_its_history_bindings_without_a_walk_of_its_states() {
    use crate::test_support::reverse_normal::{timeline, STREAM};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy, Product};
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

    let root = crate::test_support::zip_fixture::f3d_with_smbh_and_protein(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_insert_history_smbh(),
    );
    let archive = f3z_archive("root.f3d", &[("root.f3d", &root)]);
    let features = |bound: bool| {
        let arena = DecodeArena::new();
        let (ctx, view) = DecodeContext::from_root_bytes_at(
            &archive,
            &arena,
            &DecodePolicy::default(),
            DecodeDemand::everything().without(Product::StoredStates),
        )
        .unwrap();
        let session = crate::F3dCodec.open_archive(&ctx, view).unwrap();
        let mut members = session
            .members()
            .iter()
            .map(|member| session.decode_member(member.id()).unwrap())
            .collect::<Vec<_>>();
        let root = members
            .iter_mut()
            .find(|member| member.id() == "root.f3d")
            .unwrap();
        let scopes = [(101, 3), (102, 2)].map(|(record, state)| {
            let mut scope = DesignParameterScope::try_empty(
                &format!("{STREAM}:design-parameter-scope#{record}"),
                DesignFeatureKind::Extrude,
                record,
            )
            .unwrap();
            scope
                .try_edit(|draft| {
                    draft.history_state_id = Some(state);
                    draft.previous_history_state_id = Some(state - 1);
                    draft.layout_fixture_tail();
                })
                .unwrap();
            if record == 101 {
                scope.linked_scopes = vec![101, 102];
            }
            scope
        });
        if bound {
            let history = "f3d:BREP.synthetic.smbh:asm-history#0";
            root.walk.scope_histories = settled_histories(
                scopes
                    .iter()
                    .map(|scope| (scope.id.clone(), history.to_owned())),
            );
        }
        let decoded = root.decoded.as_mut().unwrap().as_mut().unwrap();
        let namespace = decoded
            .ir
            .native
            .namespace_any_mut(cadmpeg_ir::codec_id!("f3d"));
        cadmpeg_f3d_native::native::set_parameter_scopes_arena(&ctx, namespace, &scopes).unwrap();
        namespace
            .set_arena(&ctx, "design_feature_timelines", &[timeline(&[101])])
            .unwrap();
        let composed =
            EditableDecodeResult::from(session.compose(members, &Default::default()).unwrap());
        composed.ir().design.features.len()
    };
    assert_eq!(features(false), 2);
    assert_eq!(features(true), 1);
}
