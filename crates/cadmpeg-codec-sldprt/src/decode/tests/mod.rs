// SPDX-License-Identifier: Apache-2.0
//! Design-loss and geometry-report tests for SLDPRT decode.

use cadmpeg_test_support::bytes::set_fields;

fn empty_report(geometry_transferred: bool) -> cadmpeg_ir::codec::DecodeBody {
    cadmpeg_ir::codec::DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
        cadmpeg_core::decode::DecodeDepth::Design,
        geometry_transferred,
    ))
}

mod admission;
mod body_membership;

mod configuration;
mod configuration_completeness;
mod configuration_sites;
mod curve_orientation;
mod curves_and_loops;
mod design_completeness;
mod face_sense;
mod feature_degradation;
mod geometry_report;
mod lane_indexes;
mod loop_chain;
mod lost_faces;
mod merges;
mod metadata_fallback;
mod nurbs_surfaces;
mod offset_support;
mod partition_merge;
mod pcurves;
mod ring_admission;
mod round_trip;
mod surface_curves;
mod unnamed_colour_owner;
mod unstated_partitions;
mod vertex_loop;
mod wide_pointers;
mod zero_offset;

#[test]
fn a_wrapper_with_an_unreadable_later_frame_is_given_up_by_every_worker_count() {
    use std::io::Write as _;
    let partition = crate::test_support::parasolid::parasolid_with_body(
        "partition body",
        "SCH_SW_33103_11000",
        &crate::test_support::parasolid::triangle_body(),
    );
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&partition).unwrap();
    let member = encoder.finish().unwrap();
    let mut wrapped = crate::container::WRAPPED_PAYLOAD_MAGIC.to_vec();
    wrapped.extend_from_slice(&u32::try_from(partition.len()).unwrap().to_le_bytes());
    wrapped.extend_from_slice(&u32::try_from(member.len()).unwrap().to_le_bytes());
    wrapped.extend_from_slice(&member);
    wrapped.extend_from_slice(&4_u32.to_le_bytes());
    wrapped.extend_from_slice(&4_u32.to_le_bytes());
    wrapped.extend_from_slice(&[0xff; 4]);
    assert!(wrapped.len() <= 4096);
    let source = make_four_stream_compound(&wrapped);
    for workers in [1, 4] {
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&source, &arena, &DecodePolicy::service()).unwrap();
        let scan = crate::container::scan_with_workers(&ctx, root, workers).unwrap();
        assert_eq!(scan.compound_streams.len(), 4);
        let wrappers = scan
            .compound_streams
            .iter()
            .filter(|stream| {
                stream
                    .payload
                    .starts_with(&crate::container::WRAPPED_PAYLOAD_MAGIC)
            })
            .collect::<Vec<_>>();
        assert!(!wrappers.is_empty());
        for stream in &wrappers {
            assert_eq!(stream.decoded_payload, None);
            assert!(stream.ps_streams.is_empty());
        }
        assert_eq!(scan.given_up.len(), wrappers.len());
        assert!(scan
            .given_up
            .iter()
            .all(|part| part.kind() == crate::container::WRAPPED_MEMBER_PART));
    }
}

#[test]
fn parallel_container_and_display_match_serial() {
    use std::collections::BTreeSet;
    use std::io::Write as _;
    use std::time::Duration;

    use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::parallelism::Schedule;
    use cadmpeg_ir::annotations::Annotations;
    use cadmpeg_ir::CadIr;

    fn make_four_stream_compound(wrapped: &[u8]) -> Vec<u8> {
        const NO_STREAM: u32 = 0xffff_ffff;
        const END: u32 = 0xffff_fffe;
        const FAT: u32 = 0xffff_fffd;
        const SECTOR: usize = 512;
        const SECTORS_PER_STREAM: usize = 8; // 4096 bytes >= mini-stream cutoff

        let stream_start = [3_usize, 11, 19, 27];
        let total_sectors = 3 + 4 * SECTORS_PER_STREAM;
        let mut file = vec![0_u8; SECTOR * (1 + total_sectors)];
        set_fields(
            &mut file,
            "d0 cf 11 e0 a1 b1 1a e1 @24 u16:0x003e u16:3 u16:0xfffe u16:9 u16:6",
        );
        file[44..48].copy_from_slice(&1_u32.to_le_bytes());
        file[48..52].copy_from_slice(&1_u32.to_le_bytes());
        file[56..60].copy_from_slice(&4096_u32.to_le_bytes());
        file[60..64].copy_from_slice(&END.to_le_bytes());
        file[68..72].copy_from_slice(&END.to_le_bytes());
        for index in 0..109 {
            let offset = 76 + index * 4;
            file[offset..offset + 4].copy_from_slice(&NO_STREAM.to_le_bytes());
        }
        file[76..80].copy_from_slice(&0_u32.to_le_bytes());

        let write_fat_u32 = |buf: &mut [u8], sector_idx: usize, val: u32| {
            let off = SECTOR + sector_idx * 4;
            buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
        };
        for idx in 0..(SECTOR / 4) {
            write_fat_u32(&mut file, idx, NO_STREAM);
        }
        write_fat_u32(&mut file, 0, FAT);
        write_fat_u32(&mut file, 1, 2);
        write_fat_u32(&mut file, 2, END);
        for &start in &stream_start {
            for step in 0..(SECTORS_PER_STREAM - 1) {
                write_fat_u32(
                    &mut file,
                    start + step,
                    u32::try_from(start + step + 1).unwrap(),
                );
            }
            write_fat_u32(&mut file, start + SECTORS_PER_STREAM - 1, END);
        }

        let write_dir_entry = |buf: &mut [u8],
                               slot: usize,
                               name: &str,
                               kind: u8,
                               left: u32,
                               right: u32,
                               child: u32,
                               start: u32,
                               size: u32| {
            let sector_off = if slot < 4 { SECTOR * 2 } else { SECTOR * 3 };
            let base = sector_off + (slot % 4) * 128;
            let entry = &mut buf[base..base + 128];
            let utf16: Vec<u16> = name.encode_utf16().collect();
            for (i, unit) in utf16.iter().enumerate() {
                entry[i * 2..i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
            }
            entry[64..66]
                .copy_from_slice(&(u16::try_from(utf16.len() + 1).unwrap() * 2).to_le_bytes());
            entry[66] = kind;
            entry[67] = 1;
            entry[68..72].copy_from_slice(&left.to_le_bytes());
            entry[72..76].copy_from_slice(&right.to_le_bytes());
            entry[76..80].copy_from_slice(&child.to_le_bytes());
            entry[116..120].copy_from_slice(&start.to_le_bytes());
            entry[120..124].copy_from_slice(&size.to_le_bytes());
        };
        for slot in 0..8 {
            let sector_off = if slot < 4 { SECTOR * 2 } else { SECTOR * 3 };
            let base = sector_off + (slot % 4) * 128;
            file[base + 68..base + 80].fill(0xff);
        }
        write_dir_entry(
            &mut file,
            0,
            "Root Entry",
            5,
            NO_STREAM,
            NO_STREAM,
            1,
            END,
            0,
        );
        write_dir_entry(&mut file, 1, "ContentsB", 2, 2, 3, NO_STREAM, 3, 4096);
        write_dir_entry(
            &mut file,
            2,
            "ContentsA",
            2,
            NO_STREAM,
            NO_STREAM,
            NO_STREAM,
            11,
            4096,
        );
        write_dir_entry(
            &mut file,
            3,
            "ContentsC",
            2,
            NO_STREAM,
            4,
            NO_STREAM,
            19,
            4096,
        );
        write_dir_entry(
            &mut file,
            4,
            "ContentsD",
            2,
            NO_STREAM,
            NO_STREAM,
            NO_STREAM,
            27,
            4096,
        );

        for &start in &stream_start {
            let off = SECTOR * (1 + start);
            file[off..off + wrapped.len()].copy_from_slice(wrapped);
        }
        file
    }

    let display_face = crate::test_support::tessellation::display_list_payload();
    let mut sixty_four_faces = Vec::with_capacity(display_face.len() * 64);
    for _ in 0..64 {
        sixty_four_faces.extend_from_slice(&display_face);
    }
    let mut native_doc = crate::test_support::tessellation::sldprt_with_body_and_display_payload(
        &crate::test_support::parasolid::triangle_body(),
        &sixty_four_faces,
    );
    for idx in 0..3 {
        native_doc.extend_from_slice(&crate::test_support::container::make_block(
            0x41,
            &format!("Contents/DisplayLists__extra{idx}"),
            &display_face,
        ));
    }
    for (name, bytes) in [
        ("Contents/Config", b"<Config/>".as_slice()),
        ("Contents/Meta", b"<Meta/>".as_slice()),
        ("Contents/History", b"<History/>".as_slice()),
    ] {
        native_doc.extend_from_slice(&crate::test_support::container::make_block(
            0x41, name, bytes,
        ));
    }
    for (tight, max_decomp) in [(false, u64::MAX), (true, 256)] {
        let mut policy = DecodePolicy::service();
        if tight {
            policy.limits.max_decompressed_bytes_total = max_decomp;
        }
        let arena_s = DecodeArena::new();
        let (ctx_s, root_s) =
            DecodeContext::from_root_bytes(&native_doc, &arena_s, &policy).unwrap();
        let scan_s = crate::container::scan_with_workers(&ctx_s, root_s, 1);
        let arena_p = DecodeArena::new();
        let (ctx_p, root_p) =
            DecodeContext::from_root_bytes(&native_doc, &arena_p, &policy).unwrap();
        let scan_p = crate::container::scan_with_workers(&ctx_p, root_p, 4);
        match (scan_s, scan_p) {
            (Ok(s), Ok(p)) => {
                assert!(!tight);
                assert!(s.blocks.len() >= 4);
                let names_s: Vec<_> = s
                    .blocks
                    .iter()
                    .map(|b| (b.section.name().map(str::to_owned), b.payload.clone()))
                    .collect();
                let names_p: Vec<_> = p
                    .blocks
                    .iter()
                    .map(|b| (b.section.name().map(str::to_owned), b.payload.clone()))
                    .collect();
                assert_eq!(names_s, names_p);
                assert_eq!(
                    ctx_s.finish_session().is_ok(),
                    ctx_p.finish_session().is_ok()
                );
            }
            (Err(e_s), Err(e_p)) => {
                assert!(tight);
                assert_eq!(e_s.to_string(), e_p.to_string());
            }
            _ => panic!("native container workers=1 vs workers=4 mismatch (tight={tight})"),
        }
    }

    let mut ps_payload = crate::test_support::parasolid::parasolid_with_body(
        "partition body",
        "SCH_SW_33103_11000",
        &crate::test_support::parasolid::triangle_body(),
    );
    ps_payload.resize(4096, 0xff);
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&ps_payload).unwrap();
    let member = encoder.finish().unwrap();
    let mut wrapped = crate::container::WRAPPED_PAYLOAD_MAGIC.to_vec();
    wrapped.extend_from_slice(&u32::try_from(ps_payload.len()).unwrap().to_le_bytes());
    wrapped.extend_from_slice(&u32::try_from(member.len()).unwrap().to_le_bytes());
    wrapped.extend_from_slice(&member);
    wrapped.extend_from_slice(&[0; 8]);
    assert!(wrapped.len() <= 4096);
    let compound_bytes = make_four_stream_compound(&wrapped);
    for (tight, max_decomp) in [(false, u64_from_index(ps_payload.len()) * 8), (true, 2048)] {
        let mut policy = DecodePolicy::service();
        policy.limits.max_decompressed_bytes_total = max_decomp;
        let arena_s = DecodeArena::new();
        let (ctx_s, root_s) =
            DecodeContext::from_root_bytes(&compound_bytes, &arena_s, &policy).unwrap();
        let scan_s = crate::container::scan_with_workers(&ctx_s, root_s, 1);
        let arena_p = DecodeArena::new();
        let (ctx_p, root_p) =
            DecodeContext::from_root_bytes(&compound_bytes, &arena_p, &policy).unwrap();
        let scan_p = crate::container::scan_with_workers(&ctx_p, root_p, 4);
        match (scan_s, scan_p) {
            (Ok(s), Ok(p)) => {
                assert_eq!(s.compound_streams.len(), 4);
                assert_eq!(s.compound_streams.len(), p.compound_streams.len());
                for (left, right) in s.compound_streams.iter().zip(p.compound_streams.iter()) {
                    assert_eq!(left.path, right.path);
                    assert_eq!(left.payload, right.payload);
                    assert_eq!(left.decoded_payload, right.decoded_payload);
                    assert_eq!(left.ps_streams.len(), right.ps_streams.len());
                }
                let fin_s = ctx_s.finish_session().err().map(|e| e.to_string());
                let fin_p = ctx_p.finish_session().err().map(|e| e.to_string());
                assert_eq!(fin_s.is_some(), tight);
                assert_eq!(fin_s, fin_p);
            }
            (Err(e_s), Err(e_p)) => {
                assert!(tight);
                assert_eq!(e_s.to_string(), e_p.to_string());
            }
            _ => panic!("compound container workers=1 vs workers=4 mismatch (tight={tight})"),
        }
    }

    let ok_policy = DecodePolicy::service();
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&native_doc, &arena, &ok_policy).unwrap();
    let scan = crate::container::scan_with_workers(&ctx, root, 1).unwrap();
    let sections_s = super::collect_display_sections_with_workers(&ctx, &scan, 1).unwrap();
    let sections_p = super::collect_display_sections_with_workers(&ctx, &scan, 4).unwrap();
    assert!(sections_s.len() >= 4);
    assert_eq!(sections_s.len(), sections_p.len());
    for ((sec_s, faces_s), (sec_p, faces_p)) in sections_s.iter().zip(sections_p.iter()) {
        assert_eq!(sec_s.ordinal(), sec_p.ordinal());
        assert_eq!(faces_s.len(), faces_p.len());
    }
    assert!(sections_s.iter().map(|(_, f)| f.len()).sum::<usize>() >= 64);

    let mut ir_s = CadIr::empty();
    let mut ann_s = Annotations::default();
    let mut unk_s = Vec::new();
    let eligible = BTreeSet::new();
    let push_s = super::push_display_meshes_with_schedule(
        &ctx,
        &scan,
        sections_s,
        super::DisplayMeshTarget {
            ir: &mut ir_s,
            annotations: &mut ann_s,
            unknowns: &mut unk_s,
            eligible_features: &eligible,
        },
        Schedule {
            serial_span: Duration::ZERO,
            workers: 1,
        },
    )
    .unwrap();

    let mut ir_p = CadIr::empty();
    let mut ann_p = Annotations::default();
    let mut unk_p = Vec::new();
    let push_p = super::push_display_meshes_with_schedule(
        &ctx,
        &scan,
        sections_p,
        super::DisplayMeshTarget {
            ir: &mut ir_p,
            annotations: &mut ann_p,
            unknowns: &mut unk_p,
            eligible_features: &eligible,
        },
        Schedule {
            serial_span: Duration::ZERO,
            workers: 4,
        },
    )
    .unwrap();
    assert_eq!(push_s.mesh_count, push_p.mesh_count);
    assert!(push_s.mesh_count >= 64);
    assert_eq!(ir_s.model.tessellations, ir_p.model.tessellations);
    assert_eq!(ann_s, ann_p);
    assert_eq!(unk_s, unk_p);

    let run_tight_display = |workers: usize, max_retained: u64| -> Result<usize, String> {
        let mut policy = DecodePolicy::service();
        policy.limits.max_retained_bytes = max_retained;
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&native_doc, &arena, &policy).unwrap();
        let scan =
            crate::container::scan_with_workers(&ctx, root, workers).map_err(|e| e.to_string())?;
        let sections = super::collect_display_sections_with_workers(&ctx, &scan, workers)
            .map_err(|e| e.to_string())?;
        let mut ir = CadIr::empty();
        let mut ann = Annotations::default();
        let mut unk = Vec::new();
        let push = super::push_display_meshes_with_schedule(
            &ctx,
            &scan,
            sections,
            super::DisplayMeshTarget {
                ir: &mut ir,
                annotations: &mut ann,
                unknowns: &mut unk,
                eligible_features: &eligible,
            },
            Schedule {
                serial_span: Duration::ZERO,
                workers,
            },
        )
        .map_err(|e| e.to_string())?;
        Ok(push.mesh_count)
    };
    let tight_display_s = run_tight_display(1, 4096);
    let tight_display_p = run_tight_display(4, 4096);
    assert!(tight_display_s.is_err());
    assert_eq!(tight_display_s, tight_display_p);
}

#[test]
fn overlapped_prefix_matches_serial_on_normal_and_refusal_budgets() {
    use std::collections::BTreeSet;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let mut source = crate::test_support::tessellation::sldprt_with_body_and_display_list(
        &crate::test_support::parasolid::triangle_body(),
    );
    source.extend(crate::test_support::container::make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords Name="Bracket"><Configuration Name="Default" SourceIndex="0" Material="Steel" DisplayState="Shaded"/><Extrusion Name="Boss" Type="BossExtrude" id="7" Scope="Body1"><Dimension Name="Depth">12.5mm</Dimension></Extrusion></Keywords>"#,
    ));
    source.extend(crate::test_support::container::make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &crate::test_support::history::resolved_features_payload(&[1, 2, 3]),
    ));
    source = crate::test_support::container::native_envelope_fixture(&source);

    let run = |policy: &DecodePolicy,
               workers: usize|
     -> Result<(Vec<u8>, cadmpeg_ir::codec::DecodeBody), String> {
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&source, &arena, policy).map_err(|e| e.to_string())?;
        let mut scan = crate::container::scan(&ctx, root).map_err(|e| e.to_string())?;
        let (decoded, _) = super::decode_scan_with_workers(
            &ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
            super::ScannedPart::Owned(&mut scan),
            &BTreeSet::new(),
            true,
            workers,
        )
        .map_err(|e| e.to_string())?;
        ctx.finish_session().map_err(|e| e.to_string())?;
        let ir_json = serde_json::to_vec(&decoded.ir).unwrap();
        Ok((ir_json, decoded.body))
    };

    let service = DecodePolicy::service();
    let serial = run(&service, 1).expect("serial service decode");
    let parallel = run(&service, 4).expect("parallel service decode");
    assert_eq!(serial, parallel);

    for max_retained in [0_u64, 512, 2048, 4096, 8192, 16384] {
        let mut policy = DecodePolicy::service();
        policy.limits.max_retained_bytes = max_retained;
        assert_eq!(
            run(&policy, 1),
            run(&policy, 4),
            "max_retained={max_retained}"
        );
    }
    for max_entities in [0_u64, 1, 2, 5, 10, 20, 50] {
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = max_entities;
        assert_eq!(
            run(&policy, 1),
            run(&policy, 4),
            "max_entities={max_entities}"
        );
    }
}
