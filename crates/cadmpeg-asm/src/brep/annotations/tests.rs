// SPDX-License-Identifier: Apache-2.0

use super::{
    emit_annotation_records_dense, emit_unknown_annotation_records_dense, AnnotationDenseInputs,
    AnnotationRecord, AnnotationSource,
};
use crate::brep::dense::{
    IdCache, ReachableBits, RecordTableView, NONE_POS, R_COMPUTED_EDGE_RANGE, R_CURVE,
    R_CURVE_FORWARD_USE, R_CURVE_REVERSED_USE, R_EMITTED_ENTITY, R_EMITTED_UNKNOWN,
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
    let records =
        [(0, "edge"), (1, "edge"), (2, "intcurve"), (3, "intcurve")].map(|(index, name)| Record {
            index,
            name: name.into(),
            tokens: Vec::new().into(),
            offset: 0,
            len: 0,
        });
    let bits = [
        R_EMITTED_ENTITY | R_COMPUTED_EDGE_RANGE,
        R_EMITTED_ENTITY,
        R_EMITTED_ENTITY,
        R_EMITTED_ENTITY,
    ];
    let carriers = Carriers {
        computed_shapes: [2].into_iter().collect(),
        ..Carriers::default()
    };
    let mut out = AsmBrep::default();
    crate::test_support::with_service_context(&[], |ctx| {
        emit(
            ctx,
            &mut out,
            &records,
            (&bits, &[NONE_POS; 4]),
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
        .map(|record| (record.id.as_str(), &source(record).derived_fields[..]))
        .collect();
    assert_eq!(
        fields,
        [
            ("f3d:brep:entity#0", &["carrier.param_range"][..]),
            ("f3d:brep:entity#1", &[]),
            ("f3d:brep:entity#2", &["geometry"]),
            ("f3d:brep:entity#3", &[]),
        ]
    );
}

/// `cadir-v11.md` §3.2: where one source record gives two records that state
/// the same value in two directions, both are read at that record and have its
/// exactness. A curve used only reversed and the reversed copy have equal
/// standing.
#[test]
fn the_reversed_copy_of_a_curve_has_the_standing_of_its_record() {
    use crate::brep::DecodePurpose;
    use crate::test_support::{cacheless_par_int_cur_record, with_service_context};
    use cadmpeg_ir::annotations::AnnotationBuilder;
    use cadmpeg_ir::{Exactness, StreamName};

    const CURVE: &str = "f3d:brep:entity#17";
    const REVERSED: &str = "f3d:brep:entity#17:reversed";

    let build_annotations = |brep: &AsmBrep| {
        let mut annotations = AnnotationBuilder::new();
        super::annotate(&mut annotations, &brep.annotation_records, |stream| {
            StreamName::try_from(stream.to_owned()).expect("stream name")
        })
        .expect("annotations are admitted");
        annotations.build()
    };

    let base = String::from_utf8(crate::brep::tests::CONE_WITH_POINT_APEX_SAT.to_vec())
        .expect("ASCII fixture")
        .replace("$15 0 $15 6.283185307179586", "$15 0 $15 1")
        .replace(
            "$16 1 $16 0 $12 $-1 forward",
            "$16 -1 $16 0 $12 $17 reversed",
        );
    let only_reversed_text = base.replace(
        "$15 0 $15 1 $10 $17 forward",
        "$15 -1 $15 0 $10 $17 reversed",
    );
    let source = base.as_bytes();
    with_service_context(source, |ctx| {
        let parsed = crate::sat::parse(ctx, source).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        let decode = |bytes: &[u8], records: &[Record], expected_curves: &[&str]| {
            let brep = crate::brep::decode_with_header(
                ctx,
                records,
                bytes,
                Some(&header),
                "stream",
                crate::asm_format!("f3d"),
                DecodePurpose::Model,
            )
            .expect("synthetic cone decodes");
            let curves: Vec<_> = brep.curves.iter().map(|curve| curve.id.as_str()).collect();
            assert_eq!(curves, expected_curves);
            build_annotations(&brep)
        };

        let stored = decode(source, &parsed.records, &[REVERSED, CURVE]);
        assert!(stored.provenance.contains_key(CURVE));
        assert_eq!(
            stored.provenance.get(REVERSED),
            stored.provenance.get(CURVE)
        );
        assert_eq!(
            stored.exactness().get(REVERSED),
            stored.exactness().get(CURVE)
        );
        let note = stored
            .exactness()
            .get(REVERSED)
            .expect("ellipse directions are derived");
        assert_eq!(note.entity(), Exactness::ByteExact);
        assert!(!note.fields().contains_key("geometry"));

        let only_reversed_bytes = only_reversed_text.as_bytes();
        let only_reversed_parsed =
            crate::sat::parse(ctx, only_reversed_bytes).expect("synthetic SAT stream");
        let only_reversed = decode(only_reversed_bytes, &only_reversed_parsed.records, &[CURVE]);
        assert_eq!(
            only_reversed
                .provenance
                .get(CURVE)
                .map(|p| (p.stream(), p.offset, &p.tag)),
            stored.provenance.get(REVERSED).map(|p| {
                (
                    p.stream(),
                    only_reversed_text
                        .find("ellipse-curve")
                        .map(cadmpeg_core::decode::u64_from_index),
                    &p.tag,
                )
            })
        );
        assert_eq!(
            only_reversed.exactness().get(CURVE),
            stored.exactness().get(REVERSED)
        );

        let mut records = parsed.records.clone();
        records[17] = cacheless_par_int_cur_record(17);
        let computed = decode(source, &records, &[REVERSED, CURVE]);
        assert!(computed.provenance.contains_key(CURVE));
        assert_eq!(
            computed.provenance.get(REVERSED),
            computed.provenance.get(CURVE)
        );
        assert_eq!(
            computed.exactness().get(REVERSED),
            computed.exactness().get(CURVE)
        );
        let computed_note = computed
            .exactness()
            .get(REVERSED)
            .expect("computed curve marks geometry derived");
        assert_eq!(computed_note.entity(), Exactness::ByteExact);
        assert_eq!(
            computed_note.fields().get("geometry").copied(),
            Some(Exactness::Derived)
        );
    })
    .expect("fixture is within the service input limit");
}

/// `cadir-v11.md` §2.3 and §3.2: the reversed copy of a computed curve carries
/// the `geometry: derived` field mark of its source record and stays outside
/// vertex-tolerance widening.
#[test]
fn the_reversed_copy_of_a_computed_curve_stays_outside_vertex_tolerance() {
    use crate::brep::DecodePurpose;
    use crate::test_support::{cacheless_par_int_cur_record, with_service_context};
    use cadmpeg_core::decode::DecodePolicy;
    use cadmpeg_ir::annotations::AnnotationBuilder;
    use cadmpeg_ir::report::loss::decode::DecodeLossCode;
    use cadmpeg_ir::{Exactness, StreamName};

    const CURVE: &str = "f3d:brep:entity#17";
    const REVERSED: &str = "f3d:brep:entity#17:reversed";
    const VERTEX: &str = "f3d:brep:entity#16";

    let source = String::from_utf8(crate::brep::tests::CONE_WITH_POINT_APEX_SAT.to_vec())
        .expect("ASCII fixture")
        .replace(
            "$15 0 $15 6.283185307179586",
            "$15 0 $15 1.5707963267948966",
        )
        .replace(
            "$16 1 $16 0 $12 $-1 forward",
            "$16 -1.5707963267948966 $16 0 $12 $17 reversed",
        )
        .replace("point $-1 -1 $-1 5 0 0 #", "point $-1 -1 $-1 1 0 0 #")
        .replace("point $-1 -1 $-1 0 0 10 #", "point $-1 -1 $-1 1 0.05 0 #");
    let source = source.as_bytes();
    with_service_context(source, |ctx| {
        let parsed = crate::sat::parse(ctx, source).expect("synthetic SAT stream");
        let header = parsed.header.as_kernel_header();
        let mut records = parsed.records.clone();
        records[17] = cacheless_par_int_cur_record(17);
        let brep = crate::brep::decode_with_header(
            ctx,
            &records,
            source,
            Some(&header),
            "stream",
            crate::asm_format!("f3d"),
            DecodePurpose::Model,
        )
        .expect("synthetic cone decodes");
        let mut ir = cadmpeg_ir::document::CadIr::empty();
        let (_, remainder) =
            crate::brep::transfer::transfer_typed(ctx, &mut ir, brep).expect("transfer into IR");
        let mut builder = AnnotationBuilder::new();
        super::annotate(&mut builder, &remainder.annotation_records, |stream| {
            StreamName::try_from(stream.to_owned()).expect("stream name")
        })
        .expect("annotations are admitted");
        let mut annotations = builder.build();
        assert_eq!(
            annotations
                .exactness()
                .get(REVERSED)
                .and_then(|note| note.fields().get("geometry"))
                .copied(),
            Some(Exactness::Derived)
        );
        assert_eq!(
            annotations.provenance.get(REVERSED),
            annotations.provenance.get(CURVE)
        );

        let mut control_ir = ir.clone();
        let mut control_builder = AnnotationBuilder::resume(annotations.clone());
        control_builder.retain_exactness(|owner| owner != REVERSED);
        let mut control_annotations = control_builder.build();

        let widening = DecodeLossCode::VertexToleranceWidened.note("").code;
        let losses = cadmpeg_ir::codec::vertex_tolerance::widen(
            &mut ir,
            &mut annotations,
            &DecodePolicy::service(),
        );
        let vertex = ir
            .geometry
            .vertices
            .iter()
            .find(|v| v.id.as_str() == VERTEX)
            .expect("reversed-edge vertex");
        assert_eq!(vertex.tolerance, None);
        assert!(
            !losses.iter().any(|loss| loss.code == widening),
            "{losses:?}"
        );

        let control_losses = cadmpeg_ir::codec::vertex_tolerance::widen(
            &mut control_ir,
            &mut control_annotations,
            &DecodePolicy::service(),
        );
        let control_vertex = control_ir
            .geometry
            .vertices
            .iter()
            .find(|v| v.id.as_str() == VERTEX)
            .expect("reversed-edge vertex");
        let tol = control_vertex
            .tolerance
            .expect("unmarked reversed copy widens the gap")
            .get();
        assert!((tol - 0.05).abs() < 1e-9, "tol={tol}");
        assert!(
            control_losses.iter().any(|loss| loss.code == widening),
            "{control_losses:?}"
        );
    })
    .expect("fixture is within the service input limit");
}

/// `cadir-v11.md` §3.2: the reversed construction of a helix follows the
/// construction of its source record.
#[test]
fn the_reversed_construction_of_a_helix_follows_the_construction_of_its_record() {
    use crate::brep::emit::emit_carrier_curve_dense;
    use crate::brep::ProceduralCurveSource;
    use cadmpeg_ir::annotations::AnnotationBuilder;
    use cadmpeg_ir::geometry::CurveGeometry;
    use cadmpeg_ir::ids::ProceduralCurveId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::{Exactness, StreamName};

    const PROC: &str = "f3d:brep:procedural_curve#4";
    const PROC_REV: &str = "f3d:brep:procedural_curve#4:reversed";
    const ENTITY: &str = "f3d:brep:entity#4";
    const ENTITY_REV: &str = "f3d:brep:entity#4:reversed";

    for (reversed, forward, expect_rev) in [
        (true, true, true),
        (true, false, false),
        (false, true, false),
    ] {
        let helix = crate::nurbs::proc_curve::HelixDefinition {
            angle_range: [0.25, 1.5],
            center: Point3::new(1.0, 2.0, 3.0),
            major: Vector3::new(4.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 4.0, 0.0),
            pitch: Vector3::new(0.0, 0.0, 2.0),
            apex_factor: 0.5,
            axis: Vector3::new(0.0, 0.0, 1.0),
        };
        let mut carriers = Carriers::default();
        carriers.curve_geo.insert(
            4,
            CurveGeometry::Procedural {
                construction: ProceduralCurveId::mint(PROC).unwrap(),
                cache: None,
            },
        );
        carriers.procedural_curve_defs.insert(
            4,
            ProceduralCurveSource::Cacheless(Box::new(
                helix.into_definition().expect("the helix is admitted"),
            )),
        );
        let records = [Record {
            index: 4,
            name: "intcurve-curve".into(),
            tokens: Vec::new().into(),
            offset: 4321,
            len: 0,
        }];
        let mut out = AsmBrep::default();
        let (out_idx, emitted_proc) = emit_carrier_curve_dense(
            &mut out,
            4,
            CurveId::mint(ENTITY).unwrap(),
            &mut carriers,
            reversed,
            forward,
            crate::asm_format!("f3d"),
        )
        .expect("the helix is emitted");
        assert!(out.annotation_records.is_empty());

        let mut bits = emitted_proc | R_CURVE;
        if out_idx.is_some() {
            bits |= R_EMITTED_ENTITY;
        }
        if reversed {
            bits |= R_CURVE_REVERSED_USE;
        }
        if forward {
            bits |= R_CURVE_FORWARD_USE;
        }
        crate::test_support::with_service_context(&[], |ctx| {
            emit(
                ctx,
                &mut out,
                &records,
                (&[bits], &[out_idx.unwrap_or(NONE_POS)]),
                &carriers,
                "source",
                crate::asm_format!("f3d"),
            )
        })
        .unwrap()
        .unwrap();

        let mut builder = AnnotationBuilder::new();
        super::annotate(&mut builder, &out.annotation_records, |stream| {
            StreamName::try_from(stream.to_owned()).expect("stream name")
        })
        .expect("annotations are admitted");
        let annotations = builder.build();
        let proc_prov = annotations.provenance.get(PROC).expect("helix row");
        assert_eq!(proc_prov.offset, Some(4321));
        assert_eq!(proc_prov.tag.as_deref(), Some("procedural_curve"));
        assert!(!annotations.exactness().contains_key(PROC));
        if expect_rev {
            assert_eq!(annotations.provenance.get(PROC_REV), Some(proc_prov));
            assert_eq!(
                annotations
                    .exactness()
                    .get(PROC_REV)
                    .map(cadmpeg_ir::ExactnessNote::entity),
                None
            );
            assert_eq!(
                annotations.provenance.get(ENTITY_REV),
                annotations.provenance.get(ENTITY)
            );
            assert_eq!(
                annotations.exactness().get(ENTITY_REV),
                annotations.exactness().get(ENTITY)
            );
        } else {
            assert!(!annotations.provenance.contains_key(PROC_REV));
            assert!(!annotations.exactness().contains_key(PROC_REV));
            assert!(!annotations.provenance.contains_key(ENTITY_REV));
            assert_eq!(
                annotations
                    .exactness()
                    .get(ENTITY_REV)
                    .map(cadmpeg_ir::ExactnessNote::entity),
                None
            );
        }
        assert_ne!(
            annotations
                .exactness()
                .get(PROC_REV)
                .map(cadmpeg_ir::ExactnessNote::entity),
            Some(Exactness::Derived)
        );
    }
}

#[test]
fn derived_only_emits_reversed_copy_only_when_record_has_derived_fields() {
    use cadmpeg_ir::geometry::{analytic::LineCurve, Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    let records = [
        (0, "straight-curve", 10),
        (1, "intcurve-curve", 20),
        (2, "intcurve-curve", 30),
    ]
    .map(|(index, name, offset)| Record {
        index,
        name: name.into(),
        tokens: Vec::new().into(),
        offset,
        len: 0,
    });
    let both = R_EMITTED_ENTITY | R_CURVE | R_CURVE_FORWARD_USE | R_CURVE_REVERSED_USE;
    let carriers = Carriers {
        computed_shapes: [2].into_iter().collect(),
        ..Carriers::default()
    };
    let line = Curve::new(
        CurveId::mint("f3d:brep:entity#0").unwrap(),
        CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        )),
    );
    let mut out = AsmBrep {
        curves: vec![line],
        ..AsmBrep::default()
    };
    let view = RecordTableView::new(None, &records).unwrap();
    let mut reach = ReachableBits::new(&view, true);
    for pos in 0..records.len() {
        reach.insert(pos, both);
    }
    crate::test_support::with_service_context(&[], |ctx| {
        emit_annotation_records_dense::<true>(
            ctx,
            &mut out,
            &records,
            &AnnotationDenseInputs {
                view: &view,
                reach: &reach,
                carriers: &carriers,
                carrier_out_idx: &[0, NONE_POS, NONE_POS],
                extended_pcurves: &FastSet::default(),
                stream: "source",
                format: crate::asm_format!("f3d"),
            },
            &mut IdCache::new(crate::asm_format!("f3d"), &view),
        )
    })
    .unwrap()
    .unwrap();
    let rows: Vec<_> = out
        .annotation_records
        .iter()
        .map(|row| {
            let src = source(row);
            (row.id.as_str(), src.offset, &src.derived_fields[..])
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("f3d:brep:entity#0", 10, &["geometry.value.direction"][..]),
            (
                "f3d:brep:entity#0:reversed",
                10,
                &["geometry.value.direction"][..]
            ),
            ("f3d:brep:entity#2", 30, &["geometry"][..]),
            ("f3d:brep:entity#2:reversed", 30, &["geometry"][..]),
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
