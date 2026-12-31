// SPDX-License-Identifier: Apache-2.0
//! Losses a later standard population carries into the merged report.

use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::unknown::part::{dropped_with, needs, record_undecoded_kind, Cause, GivenUpRecord};

use crate::families::standard::decode::{population_loss, rescope_standard_id};

/// The losses that a decode holds after a later population with `losses` joins it.
fn joined_losses(
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    scope: &str,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let side = || crate::families::FamilyOutput {
        ir: cadmpeg_ir::CadIr::empty(),
        report: cadmpeg_ir::codec::DecodeBody::new(
            cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {},
        ),
        annotations: cadmpeg_ir::Annotations::default(),
        unknowns: Vec::new(),
        given_up: Vec::new(),
        admitted_model_entities: 0,
        face_families: crate::face_family::FaceFamilies::default(),
    };
    let mut merged = side();
    let mut later = side();
    later.report.losses = losses;
    crate::test_support::with_service_context(|ctx| {
        crate::families::join(
            ctx,
            &mut merged,
            &mut later,
            &|id| rescope_standard_id(id, scope),
            |loss| population_loss(loss, scope),
        )
    })
    .expect("join the population")
    .expect("no annotation collides");
    merged.report.losses
}

fn id(text: &str) -> Identity {
    Identity::new(text).expect("a typed id")
}

#[test]
fn a_population_merge_keeps_and_rescopes_its_give_ups_and_dropped_records() {
    let charge = GivenUpRecord::new(
        id("catia:standard:face#3"),
        Cause::Undecoded,
        "catia/topology.boundary-graph-not-emitted: the curve support table is absent",
    )
    .loss();
    let dropped = dropped_with(id("catia:standard:loop#7"), id("catia:standard:face#3"));
    let summary = crate::loss::CatiaLossCode::GeometryCarrierSummary.note("population summary");
    let merged = joined_losses(vec![charge, summary, dropped], "population-1");

    let [charge, dropped] = merged.as_slice() else {
        panic!("the charge and the dropped-with note: {merged:?}");
    };
    assert_eq!(charge.code, record_undecoded_kind());
    assert!(
        charge
            .message
            .starts_with("record catia:standard:population-1/face#3 given up: "),
        "{}",
        charge.message
    );
    let (record, needed) = needs(dropped).expect("a dropped-with note");
    assert_eq!(record.as_str(), "catia:standard:population-1/loop#7");
    assert_eq!(needed.as_str(), "catia:standard:population-1/face#3");
    assert!(
        dropped
            .message
            .contains("catia:standard:population-1/loop#7"),
        "{}",
        dropped.message
    );
}

#[test]
fn a_later_population_keeps_a_counted_loss_under_its_name() {
    let counted = crate::loss::CatiaLossCode::GeometryFaceLocalFreeformNotTransferred
        .note("3 faces have no surface.");
    let file =
        crate::loss::CatiaLossCode::GeometryCarrierSummary.note("The file states its carriers.");
    let merged = joined_losses(vec![counted, file], "population-2");
    let [kept] = merged.as_slice() else {
        panic!("the counted loss: {merged:?}");
    };
    assert_eq!(kept.message, "population-2: 3 faces have no surface.");
}

#[test]
fn multi_population_selections_pair_vertex_rosters_in_logical_stream_order() {
    use crate::container::{DIR_MAGIC, OUTER_MAGIC};

    let mut pop_main = Vec::new();
    pop_main.extend_from_slice(&[0x01, 0x41, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00]);
    pop_main.extend_from_slice(&[0, 0, 0, 1, 0, 2]);
    pop_main.extend_from_slice(&[0x01, 0x49, 0x01, 0xff, 0x03, 0x00, 0x00, 0x00]);
    for v in [0.0f32, 0.0, 1.0] {
        pop_main.extend_from_slice(&v.to_le_bytes());
    }
    pop_main.extend_from_slice(&[0, 0, 0, 1, 0, 2]);
    for _ in 0..2 {
        pop_main.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2, 0xd2]);
    }
    pop_main.extend_from_slice(&[0x01, 0x01, 1, 0x02, 2, 0, 0, 0, 1]);
    pop_main.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0, 0, 0]);
    pop_main.extend_from_slice(&[0x01, 0x02, 0]);
    pop_main.extend_from_slice(&[0x10, 0x24, 0x04, 0xff, 0xff, 0, 0, 0]);
    pop_main.extend_from_slice(&[0x01, 0x06, 3]);
    for xyz in [[0.0f32, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]] {
        pop_main.extend_from_slice(&[0x05, 0x08, 0x01]);
        for v in xyz {
            pop_main.extend_from_slice(&v.to_le_bytes());
        }
    }

    let mut main = pop_main.clone();
    main.push(0x00);
    main.extend_from_slice(&pop_main);

    let make_surf_chunk = |face_tag0: u32, face_tag1: u32, edge_tag: u32, roster_tags: [u32; 3]| {
        let mut chunk = Vec::new();
        for face_tag in [face_tag0, face_tag1] {
            chunk.extend_from_slice(&face_tag.to_le_bytes());
            chunk.extend_from_slice(&[0, 0]);
            for v in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 2.0] {
                chunk.extend_from_slice(&v.to_le_bytes());
            }
            chunk.push(0x01);
        }
        chunk.push(0x60);
        chunk.extend_from_slice(&edge_tag.to_le_bytes());
        chunk.extend_from_slice(&[0x02, 0x00, 0x33, 0x36, 0, 1]);
        for tag in roster_tags {
            chunk.push(0x54);
            chunk.extend_from_slice(&tag.to_le_bytes());
            chunk.extend_from_slice(&[0, 0]);
        }
        chunk
    };

    let surf_log0 = make_surf_chunk(100, 101, 102, [10, 11, 12]);
    let surf_log1 = make_surf_chunk(200, 201, 202, [20, 21, 22]);

    let main_off = 16u32;
    let surf1_phys_off = main_off + u32::try_from(main.len()).unwrap();
    let surf0_phys_off = surf1_phys_off + u32::try_from(surf_log1.len()).unwrap();
    let dir_rel = surf0_phys_off + u32::try_from(surf_log0.len()).unwrap();

    let mut main_desc = vec![0u8; 0x54];
    let main_len = u32::try_from(main.len()).unwrap();
    main_desc[0x0c..0x10].copy_from_slice(&main_len.to_be_bytes());
    for (i, b) in "MainDataStream".bytes().enumerate() {
        main_desc[0x10 + i * 2] = b;
    }
    main_desc[0x50..0x54].copy_from_slice(&1u32.to_be_bytes());
    main_desc.extend_from_slice(&main_off.to_be_bytes());
    main_desc.extend_from_slice(&main_len.to_be_bytes());
    main_desc.extend_from_slice(&main_len.to_be_bytes());
    main_desc.extend_from_slice(&0u32.to_be_bytes());
    main_desc.extend_from_slice(&0u32.to_be_bytes());

    let surf0_len = u32::try_from(surf_log0.len()).unwrap();
    let surf1_len = u32::try_from(surf_log1.len()).unwrap();
    let surf_total = surf0_len + surf1_len;
    let mut surf_desc = vec![0u8; 0x54];
    surf_desc[0x0c..0x10].copy_from_slice(&surf_total.to_be_bytes());
    for (i, b) in "SurfacicReps".bytes().enumerate() {
        surf_desc[0x10 + i * 2] = b;
    }
    surf_desc[0x50..0x54].copy_from_slice(&2u32.to_be_bytes());
    for (phys_off, len, log_off) in [
        (surf0_phys_off, surf0_len, 0u32),
        (surf1_phys_off, surf1_len, surf0_len),
    ] {
        surf_desc.extend_from_slice(&phys_off.to_be_bytes());
        surf_desc.extend_from_slice(&len.to_be_bytes());
        surf_desc.extend_from_slice(&len.to_be_bytes());
        surf_desc.extend_from_slice(&log_off.to_be_bytes());
        surf_desc.extend_from_slice(&0u32.to_be_bytes());
    }

    let mut dir = DIR_MAGIC.to_vec();
    dir.extend_from_slice(&main_desc);
    dir.extend_from_slice(&surf_desc);
    dir.extend_from_slice(b"CB__END");
    let b_len = u32::try_from(dir.len()).unwrap();

    let mut inner = OUTER_MAGIC.to_vec();
    inner.extend_from_slice(&dir_rel.to_be_bytes());
    inner.extend_from_slice(&b_len.to_be_bytes());
    inner.extend_from_slice(&main);
    inner.extend_from_slice(&surf_log1);
    inner.extend_from_slice(&surf_log0);
    inner.extend_from_slice(&dir);

    let outer_dir_off = 16u32 + u32::try_from(inner.len()).unwrap();
    let mut file = OUTER_MAGIC.to_vec();
    file.extend_from_slice(&outer_dir_off.to_be_bytes());
    file.extend_from_slice(&0u32.to_be_bytes());
    file.extend_from_slice(&inner);

    let (first, rest) = crate::test_support::with_service_context(|ctx| {
        let scan = crate::families::scan::FamilyScan::read(ctx, file.as_slice())?;
        crate::families::standard::decode::standard_population_selections(ctx, &scan)
    })
    .expect("scan and select populations")
    .expect("two populations");
    assert_eq!(rest.len(), 1);
    assert_eq!(first.vertex_roster, Some(vec![10, 11, 12]));
    assert_eq!(rest[0].vertex_roster, Some(vec![20, 21, 22]));
}
