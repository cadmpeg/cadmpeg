// SPDX-License-Identifier: Apache-2.0

use super::{
    emit_annotation_records_dense, emit_unknown_annotation_records_dense, AnnotationDenseInputs,
};
use crate::brep::dense::{
    IdCache, ReachableBits, RecordTableView, NONE_POS, R_EMITTED_ENTITY, R_EMITTED_UNKNOWN,
    R_RANGED_EDGE,
};
use crate::brep::{AsmBrep, Carriers};
use crate::sab::{Record, Token};
use cadmpeg_ir::ids::{CurveId, SurfaceId};

fn emit(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    out: &mut AsmBrep,
    records: &[Record],
    (bits, carrier_out_idx): (&[u32], &[u32]),
    carriers: &Carriers,
    stream: &str,
    format: crate::ids::IdFormat,
) -> Result<(), cadmpeg_core::CodecError> {
    let view = RecordTableView::new(None, records)?;
    let mut reach = ReachableBits::new(&view, false);
    for (pos, &bits) in bits.iter().enumerate() {
        reach.insert(pos, bits);
    }
    emit_annotation_records_dense::<false>(
        ctx,
        out,
        records,
        &AnnotationDenseInputs {
            view: &view,
            reach: &reach,
            carriers,
            carrier_out_idx,
            stream,
            format,
        },
        &mut IdCache::new(format, &view),
    )
}

#[test]
fn every_annotation_copy_of_the_stream_name_is_charged() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;

    const SOURCES: usize = 1 << 6;
    const STREAM: usize = 1 << 12;
    let records = [Record {
        index: 37,
        name: "spline".into(),
        tokens: Vec::new().into(),
        offset: 0,
        len: 0,
    }];
    let carriers = Carriers {
        procedural_support_sources: (0..SOURCES)
            .map(|source| {
                (
                    37,
                    SurfaceId::mint(format!("f3d:child:support#{source}")).unwrap(),
                )
            })
            .collect(),
        ..Carriers::default()
    };
    let stream = "s".repeat(STREAM);
    let annotate = |policy: &DecodePolicy| {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy).unwrap();
        let mut out = AsmBrep::default();
        emit(
            &ctx,
            &mut out,
            &records,
            (&[0], &[NONE_POS]),
            &carriers,
            &stream,
            crate::asm_format!("f3d"),
        )
        .map(|()| out)
    };
    let out = annotate(&DecodePolicy::service()).unwrap();
    assert_eq!(out.annotation_records.len(), SOURCES);
    assert!(out
        .annotation_records
        .iter()
        .all(|annotation| annotation.stream == stream));

    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = cadmpeg_core::decode::u64_from_index(SOURCES * STREAM / 2);
    let Err(CodecError::ResourceLimit(limit)) = annotate(&policy) else {
        panic!("expected a retained-bytes refusal");
    };
    assert_eq!(limit.dimension, ResourceDimension::RetainedBytes);
}

#[test]
fn synthetic_annotations_use_record_keys_independent_of_id_text() {
    let records = [Record {
        index: 37,
        name: "spline".into(),
        tokens: Vec::new().into(),
        offset: 1234,
        len: 0,
    }];
    let mut out = AsmBrep::default();
    let carriers = Carriers {
        procedural_support_sources: vec![(37, SurfaceId::mint("f3d:child:support#named").unwrap())],
        procedural_curve_child_sources: vec![(37, CurveId::mint("f3d:child:curve#named").unwrap())],
        ..Carriers::default()
    };
    crate::test_support::with_service_context(&[], |ctx| {
        emit(
            ctx,
            &mut out,
            &records,
            (&[0], &[NONE_POS]),
            &carriers,
            "source",
            crate::asm_format!("f3d"),
        )
    })
    .unwrap()
    .unwrap();
    let annotations: Vec<_> = out
        .annotation_records
        .iter()
        .map(|record| {
            (
                record.id.as_str(),
                record.offset,
                record.tag.as_str(),
                record.stream.as_str(),
            )
        })
        .collect();
    assert_eq!(
        annotations,
        [
            (
                "f3d:child:support#named",
                1234,
                "procedural_support",
                "source"
            ),
            (
                "f3d:child:curve#named",
                1234,
                "procedural_curve_child",
                "source"
            ),
        ]
    );
    let serde_value::Value::Map(wire) = serde_value::to_value(&out).unwrap() else {
        panic!("ASM graph object")
    };
    assert!(!wire.contains_key(&serde_value::Value::String(
        "procedural_support_sources".into()
    )));
    assert!(!wire.contains_key(&serde_value::Value::String(
        "procedural_curve_child_sources".into()
    )));
}

/// The range of an edge on a line is multiplied by the length of the stored
/// direction. The range of an edge on a circle moves by whole turns only.
#[test]
fn only_an_edge_on_a_line_states_a_derived_range() {
    let record = |index, name: &str, tokens: Vec<Token>| Record {
        index,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    };
    let edge_on = |curve| {
        let mut tokens = vec![Token::Ref(-1); 8];
        tokens.push(Token::Ref(curve));
        tokens
    };
    let records = [
        record(0, "edge", edge_on(2)),
        record(1, "edge", edge_on(3)),
        record(2, "straight", Vec::new()),
        record(3, "ellipse", Vec::new()),
    ];
    let mut out = AsmBrep::default();
    let ranged = R_EMITTED_ENTITY | R_RANGED_EDGE;
    crate::test_support::with_service_context(&[], |ctx| {
        emit(
            ctx,
            &mut out,
            &records,
            (&[ranged, ranged, 0, 0], &[NONE_POS; 4]),
            &Carriers::default(),
            "BREP.test.smbh",
            crate::asm_format!("f3d"),
        )
    })
    .unwrap()
    .unwrap();
    let fields: Vec<_> = out
        .annotation_records
        .iter()
        .map(|record| record.derived_fields.as_slice())
        .collect();
    assert_eq!(fields, [&["carrier.param_range"][..], &[]]);
}

#[test]
fn an_inspection_builds_and_charges_only_the_annotations_of_unknown_records() {
    use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::ids::UnknownId;
    use cadmpeg_ir::UnknownRecord;

    const STREAM: &str = "source";
    let format = crate::asm_format!("sat");
    let records = [(3, "point"), (1, "edge"), (2, "spline")].map(|(index, name)| Record {
        index,
        name: name.into(),
        tokens: Vec::new().into(),
        offset: 10 * index,
        len: 0,
    });
    let view = RecordTableView::new(None, &records).unwrap();
    let carriers = Carriers {
        procedural_support_sources: vec![(2, SurfaceId::mint("sat:child:support#a").unwrap())],
        ..Carriers::default()
    };
    let decode = |unknowns: &[(usize, &str)], inspect: bool| {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        let mut reach = ReachableBits::new(&view, false);
        reach.insert(1, R_EMITTED_ENTITY);
        for &(pos, _) in unknowns {
            reach.insert(pos, R_EMITTED_UNKNOWN);
        }
        let mut out = AsmBrep {
            unknowns: unknowns
                .iter()
                .map(|(_, id)| {
                    let id = UnknownId::mint(*id).unwrap();
                    UnknownRecord::retained(id, 0, Vec::new(), Vec::new())
                })
                .collect(),
            ..AsmBrep::default()
        };
        let inputs = AnnotationDenseInputs {
            view: &view,
            reach: &reach,
            carriers: &carriers,
            carrier_out_idx: &[NONE_POS; 3],
            stream: STREAM,
            format,
        };
        if inspect {
            emit_unknown_annotation_records_dense(&ctx, &mut out, &records, &inputs)
        } else {
            emit_annotation_records_dense::<false>(
                &ctx,
                &mut out,
                &records,
                &inputs,
                &mut IdCache::new(format, &view),
            )
        }
        .unwrap();
        let annotations = out
            .annotation_records
            .iter()
            .map(|annotation| {
                (
                    annotation.id.as_str().to_owned(),
                    annotation.offset,
                    annotation.tag.as_str().to_owned(),
                    annotation.stream.clone(),
                )
            })
            .collect::<Vec<_>>();
        (annotations, ctx.usage().retained)
    };
    let point = (0, "sat:brep:point#3");
    let spline = (2, "sat:brep:spline#2");
    for unknowns in [&[point, spline][..], &[spline], &[]] {
        let (mut kept, _) = decode(unknowns, false);
        kept.retain(|(id, ..)| unknowns.iter().any(|(_, unknown)| unknown == id));
        assert_eq!(kept.len(), unknowns.len());
        let charged = u64_from_index(kept.len() * STREAM.len());
        assert_eq!(decode(unknowns, true), (kept, charged));
    }
}

#[test]
fn parallel_lcp_sorted_annotate_matches_direct_and_preserves_last_wins_and_derived_fields() {
    use super::{annotate, annotate_direct, AnnotationRecord, AnnotationTag};
    use cadmpeg_ir::annotations::AnnotationBuilder;
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::StreamName;

    // Exceed ANNOTATE_PARALLEL_SORT_THRESHOLD (16_384) and include duplicate IDs + multiple streams.
    const UNIQUE: usize = 16_500;
    let mut records = Vec::with_capacity(UNIQUE + 100);
    for i in (0..UNIQUE).rev() {
        let stream = if i % 3 == 0 {
            "BREP.a.smbh"
        } else {
            "BREP.b.smbh"
        };
        let id = CurveId::mint(format!(
            "f3d:brep/BREP.00000000-0000-0000-0000-000000000000.smbh/brep:curve#{i:06}"
        ))
        .unwrap()
        .into();
        let derived_fields = if i % 17 == 0 {
            vec!["geometry.value.direction"]
        } else {
            Vec::new()
        };
        records.push(AnnotationRecord {
            id,
            stream: stream.to_owned(),
            offset: u64::try_from(i * 10).unwrap(),
            tag: AnnotationTag::Record(format!("straight_{i}")),
            derived_fields,
        });
    }
    // Append duplicate IDs later in input order with new offsets/tags and additional derived fields.
    for i in (0..100).step_by(2) {
        let id = CurveId::mint(format!(
            "f3d:brep/BREP.00000000-0000-0000-0000-000000000000.smbh/brep:curve#{i:06}"
        ))
        .unwrap()
        .into();
        records.push(AnnotationRecord {
            id,
            stream: "BREP.override.smbh".to_owned(),
            offset: u64::try_from(900_000 + i).unwrap(),
            tag: AnnotationTag::ProceduralCurve,
            derived_fields: vec!["carrier.param_range"],
        });
    }

    let make_stream = |s: &str| StreamName::try_from(format!("f3d:{s}")).unwrap();

    let mut direct = AnnotationBuilder::new();
    annotate_direct(&mut direct, &records, make_stream).unwrap();
    let expected = direct.build();

    let serial = cadmpeg_core::parallelism::serially(|| {
        let mut builder = AnnotationBuilder::new();
        annotate(&mut builder, &records, make_stream).unwrap();
        builder.build()
    });

    let mut parallel_builder = AnnotationBuilder::new();
    annotate(&mut parallel_builder, &records, make_stream).unwrap();
    let parallel = parallel_builder.build();

    assert_eq!(serial, expected);
    assert_eq!(parallel, expected);
}
