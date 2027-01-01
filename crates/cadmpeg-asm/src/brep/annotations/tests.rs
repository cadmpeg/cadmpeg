// SPDX-License-Identifier: Apache-2.0

use super::{
    emit_annotation_records_dense, emit_unknown_annotation_records_dense, AnnotationDenseInputs,
    AnnotationRecord, AnnotationSource,
};
use crate::brep::dense::{
    IdCache, ReachableBits, RecordTableView, NONE_POS, R_COMPUTED_EDGE_RANGE, R_CURVE_FORWARD_USE,
    R_CURVE_REVERSED_USE, R_EMITTED_ENTITY, R_EMITTED_UNKNOWN,
};
use crate::brep::{AsmBrep, Carriers};
use crate::fast_hash::FastSet;
use crate::sab::Record;
use cadmpeg_ir::ids::{CurveId, SurfaceId};

fn source(record: &AnnotationRecord) -> &AnnotationSource {
    record
        .source
        .as_ref()
        .expect("the source stores the record")
}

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
            extended_pcurves: &FastSet::default(),
            point_edges: &FastSet::default(),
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
        .all(|annotation| source(annotation).stream == stream));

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
            let source = source(record);
            (
                record.id.as_str(),
                source.offset,
                source.tag.as_str(),
                source.stream.as_str(),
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

#[test]
fn a_computed_range_and_a_computed_shape_state_derived_fields() {
    let records = [
        (0, "edge"),
        (1, "edge"),
        (2, "intcurve"),
        (3, "intcurve"),
        (4, "intcurve"),
    ]
    .map(|(index, name)| Record {
        index,
        name: name.into(),
        tokens: Vec::new().into(),
        offset: 0,
        len: 0,
    });
    let both_uses = R_EMITTED_ENTITY | R_CURVE_FORWARD_USE | R_CURVE_REVERSED_USE;
    let bits = [
        R_EMITTED_ENTITY | R_COMPUTED_EDGE_RANGE,
        R_EMITTED_ENTITY,
        R_EMITTED_ENTITY | R_CURVE_FORWARD_USE,
        both_uses,
        both_uses,
    ];
    let carriers = Carriers {
        computed_shapes: [2, 3].into_iter().collect(),
        ..Carriers::default()
    };
    let mut out = AsmBrep::default();
    crate::test_support::with_service_context(&[], |ctx| {
        emit(
            ctx,
            &mut out,
            &records,
            (&bits, &[NONE_POS; 5]),
            &carriers,
            "BREP.test.smbh",
            crate::asm_format!("f3d"),
        )
    })
    .unwrap()
    .unwrap();
    let fields: Vec<_> = out
        .annotation_records
        .iter()
        .map(|record| {
            let fields = record
                .source
                .as_ref()
                .map(|source| &source.derived_fields[..]);
            (record.id.as_str(), fields)
        })
        .collect();
    assert_eq!(
        fields,
        [
            ("f3d:brep:entity#0", Some(&["carrier.param_range"][..])),
            ("f3d:brep:entity#1", Some(&[])),
            ("f3d:brep:entity#2", Some(&["geometry"])),
            ("f3d:brep:entity#3:reversed", None),
            ("f3d:brep:entity#3", Some(&["geometry"])),
            ("f3d:brep:entity#4", Some(&[])),
        ]
    );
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
            extended_pcurves: &FastSet::default(),
            point_edges: &FastSet::default(),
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
                let source = source(annotation);
                (
                    annotation.id.as_str().to_owned(),
                    source.offset,
                    source.tag.as_str().to_owned(),
                    source.stream.clone(),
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
    use super::{annotate, annotate_direct, AnnotationTag};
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
            source: (i % 19 != 0).then(|| AnnotationSource {
                stream: stream.to_owned(),
                offset: u64::try_from(i * 10).unwrap(),
                tag: AnnotationTag::Record(format!("straight_{i}")),
                derived_fields,
            }),
        });
    }
    // Append duplicate IDs later in input order with new offsets/tags and additional marks.
    for i in (0..100).step_by(2) {
        let id = CurveId::mint(format!(
            "f3d:brep/BREP.00000000-0000-0000-0000-000000000000.smbh/brep:curve#{i:06}"
        ))
        .unwrap()
        .into();
        records.push(AnnotationRecord {
            id,
            source: (i % 10 != 0).then(|| AnnotationSource {
                stream: "BREP.override.smbh".to_owned(),
                offset: u64::try_from(900_000 + i).unwrap(),
                tag: AnnotationTag::ProceduralCurve,
                derived_fields: vec!["carrier.param_range"],
            }),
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
