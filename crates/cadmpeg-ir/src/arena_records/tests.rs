// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_core::finite_json::{write_pretty_json_erased, FiniteJsonError, JsonFloats};
use serde::Serialize;

#[derive(Serialize)]
struct Record {
    id: String,
    values: Vec<f64>,
    inner: Option<Box<Record>>,
}

fn record(at: usize) -> Record {
    let leaf = |depth: usize| Record {
        id: format!("leaf{at}.{depth}"),
        values: vec![f64::from(u32::try_from(at).expect("small")) * 0.5, -0.0],
        inner: None,
    };
    let mut record = leaf(0);
    for depth in 1..=at % 4 {
        let mut outer = leaf(depth);
        outer.inner = Some(Box::new(record));
        record = outer;
    }
    record
}

struct Home<'a> {
    records: &'a [Record],
    workers: usize,
}

impl Serialize for Home<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        struct Arena<'a>(&'a Home<'a>);
        impl Serialize for Arena<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                super::records_on(self.0.records, serializer, self.0.workers)
            }
        }
        struct Root<'a>(&'a Home<'a>);
        impl Serialize for Root<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut home = serializer.serialize_struct("Home", 2)?;
                home.serialize_field("before", &1)?;
                home.serialize_field("records", &Arena(self.0))?;
                home.end()
            }
        }
        let mut root = serializer.serialize_struct("Root", 2)?;
        root.serialize_field("home", &Root(self))?;
        root.serialize_field("after", &[2, 3])?;
        root.end()
    }
}

/// The document [`Home`] writes, as `serde_json` writes it.
#[derive(Serialize)]
struct PlainRoot<'a> {
    home: PlainHome<'a>,
    after: [u8; 2],
}

#[derive(Serialize)]
struct PlainHome<'a> {
    before: u8,
    records: &'a [Record],
}

fn written(
    records: &[Record],
    workers: usize,
    max_recursion_depth: Option<u64>,
) -> Result<(String, u64), String> {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    if let Some(max) = max_recursion_depth {
        policy.limits.max_recursion_depth = max;
    }
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let mut out = Vec::new();
    let home = Home { records, workers };
    let admission = max_recursion_depth.map(|_| (&ctx, "records test"));
    let result = write_pretty_json_erased(
        admission,
        JsonFloats::Canonical,
        None,
        &mut out,
        &|adapter| home.serialize(adapter),
    );
    match result {
        Ok(()) => Ok((
            String::from_utf8(out).expect("JSON is text"),
            ctx.nesting_headroom(),
        )),
        Err(FiniteJsonError::Resource(limit)) => Err(format!(
            "resource {} after {} bytes",
            limit.operation,
            out.len()
        )),
        Err(FiniteJsonError::NonFinite(value)) => {
            Err(format!("non-finite {value} after {} bytes", out.len()))
        }
        Err(other) => Err(format!("{other:?}")),
    }
}

#[test]
fn records_written_on_workers_are_the_bytes_the_walk_writes() {
    let records: Vec<Record> = (0..1500).map(record).collect();
    let serial = written(&records, 1, None).expect("serial");
    assert_eq!(written(&records, 4, None).expect("parallel"), serial);
    let expected = serde_json::to_string_pretty(&PlainRoot {
        home: PlainHome {
            before: 1,
            records: &records,
        },
        after: [2, 3],
    })
    .expect("pretty");
    assert_eq!(
        serial.0.replace("-0.0", "0.0"),
        expected.replace("-0.0", "0.0")
    );
    assert!(!serial.0.contains("-0.0"));
}

#[test]
fn a_refusal_in_records_written_on_workers_is_the_walks_own() {
    let mut records: Vec<Record> = (0..1500).map(record).collect();
    for depth in [6, 9, 12, 64] {
        assert_eq!(
            written(&records, 4, Some(depth)),
            written(&records, 1, Some(depth)),
            "a ceiling of {depth} levels"
        );
    }
    records[1100].values[1] = f64::NAN;
    let serial = written(&records, 1, Some(64));
    assert!(serial
        .as_ref()
        .is_err_and(|error| error.starts_with("non-finite")));
    assert_eq!(written(&records, 4, Some(64)), serial);
}

struct Points<'a> {
    records: &'a [serde_json::Value],
    workers: usize,
}

impl Serialize for Points<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        struct Arena<'a>(&'a Points<'a>);
        impl Serialize for Arena<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                super::records_on(self.0.records, serializer, self.0.workers)
            }
        }
        struct Geometry<'a>(&'a Points<'a>);
        impl Serialize for Geometry<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut geometry = serializer.serialize_struct("Geometry", 1)?;
                geometry.serialize_field("points", &Arena(self.0))?;
                geometry.end()
            }
        }
        let mut root = serializer.serialize_struct("Root", 2)?;
        root.serialize_field("ir_version", "11")?;
        root.serialize_field("geometry", &Geometry(self))?;
        root.end()
    }
}

fn measured(
    records: &[serde_json::Value],
    workers: usize,
) -> (Vec<u8>, crate::past_bounds::Measured) {
    let mut out = Vec::new();
    let mut measure = crate::past_bounds::Measure::new(&mut out);
    let points = Points { records, workers };
    write_pretty_json_erased(
        None,
        JsonFloats::Canonical,
        None,
        &mut measure,
        &|adapter| points.serialize(adapter),
    )
    .expect("the document writes");
    let found = measure.finish();
    (out, found)
}

#[test]
fn a_measure_places_the_records_written_on_workers_as_it_places_the_walks() {
    use crate::bounds::{Bound, MAX_DOCUMENT_DEPTH};
    use crate::past_bounds::Place;
    let nest = |depth: usize| {
        (0..depth).fold(serde_json::Value::Null, |inner, _| {
            serde_json::Value::Array(vec![inner])
        })
    };
    let past = [70, 700, 1400];
    let records: Vec<serde_json::Value> = (0..1500)
        .map(|at| {
            let depth = if past.contains(&at) {
                MAX_DOCUMENT_DEPTH - 3
            } else if at == 900 {
                MAX_DOCUMENT_DEPTH - 4
            } else {
                at % 5
            };
            cadmpeg_core::json!({"id": format!("p{at}"), "x": nest(depth)})
        })
        .collect();
    let (serial_bytes, serial) = measured(&records, 1);
    let (bytes, found) = measured(&records, 4);
    assert_eq!(bytes, serial_bytes);
    assert_eq!(found.records, serial.records);
    assert_eq!(found.outside, serial.outside);
    assert_eq!(
        found.records.into_iter().collect::<Vec<_>>(),
        past.map(|index| (
            Place::Home {
                home: "geometry".to_owned(),
                arena: "points".to_owned(),
                index,
            },
            Bound::Document
        ))
    );
}

#[test]
fn pretty_walk_keeps_separators_at_chunk_boundaries() {
    let records: Vec<_> = (0..2049).map(record).collect();
    for count in [0, 1, 255, 256, 257, 1024, 2048, 2049] {
        let rows = &records[..count];
        assert_eq!(written(rows, 1, None), written(rows, 4, None));
    }
}

#[test]
fn heavy_evaluations_parallel_byte_identical() {
    struct HeavyHome<'a> {
        records: &'a [Record],
        workers: usize,
    }
    impl Serialize for HeavyHome<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            use serde::ser::SerializeStruct;
            struct Arena<'a>(&'a HeavyHome<'a>);
            impl Serialize for Arena<'_> {
                fn serialize<S: serde::Serializer>(
                    &self,
                    serializer: S,
                ) -> Result<S::Ok, S::Error> {
                    super::heavy_records_for_test(self.0.records, serializer, self.0.workers)
                }
            }
            let mut root = serializer.serialize_struct("Design", 1)?;
            root.serialize_field("evaluations", &Arena(self))?;
            root.end()
        }
    }
    let write_heavy = |records: &[Record], workers: usize| -> String {
        let mut out = Vec::new();
        let home = HeavyHome { records, workers };
        write_pretty_json_erased(None, JsonFloats::Canonical, None, &mut out, &|adapter| {
            home.serialize(adapter)
        })
        .expect("write");
        String::from_utf8(out).expect("utf8")
    };
    let records: Vec<_> = (0..64).map(record).collect();
    for count in [4, 7, 8, 9, 16, 33, 64] {
        let slice = &records[..count];
        let serial = write_heavy(slice, 1);
        for workers in [2, 4, 8] {
            assert_eq!(
                write_heavy(slice, workers),
                serial,
                "mismatch for count={count}, workers={workers}"
            );
        }
    }
}

#[test]
fn heavy_evaluation_intra_parallel_matches_serial_and_measure_bounds() {
    struct EvalRecord<'a> {
        id: String,
        inner: &'a [Record],
    }
    impl Serialize for EvalRecord<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            use serde::ser::SerializeStruct;
            struct Delta<'a>(&'a [Record]);
            impl Serialize for Delta<'_> {
                fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                    struct Arena<'a>(&'a [Record]);
                    impl Serialize for Arena<'_> {
                        fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                            super::records_with_standard_for_test(self.0, s, 4)
                        }
                    }
                    let mut st = s.serialize_struct("Records", 1)?;
                    st.serialize_field("surfaces", &Arena(self.0))?;
                    st.end()
                }
            }
            struct Content<'a>(&'a [Record]);
            impl Serialize for Content<'_> {
                fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                    let mut st = s.serialize_struct("Delta", 1)?;
                    st.serialize_field("records", &Delta(self.0))?;
                    st.end()
                }
            }
            struct State<'a>(&'a [Record]);
            impl Serialize for State<'_> {
                fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                    let mut st = s.serialize_struct("Content", 1)?;
                    st.serialize_field("delta", &Content(self.0))?;
                    st.end()
                }
            }
            let mut st = serializer.serialize_struct("Evaluation", 2)?;
            st.serialize_field("id", &self.id)?;
            st.serialize_field("content", &State(self.inner))?;
            st.end()
        }
    }
    struct Design<'a> {
        evals: &'a [EvalRecord<'a>],
        workers: usize,
    }
    impl Serialize for Design<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            use serde::ser::SerializeStruct;
            struct Arena<'a>(&'a [EvalRecord<'a>], usize);
            impl Serialize for Arena<'_> {
                fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                    super::heavy_records_weighted_for_test(self.0, s, self.1, |e| {
                        1 + e.inner.len() * 16
                    })
                }
            }
            let mut design = serializer.serialize_struct("Design", 1)?;
            design.serialize_field("evaluations", &Arena(self.evals, self.workers))?;
            design.end()
        }
    }
    struct Root<'a>(Design<'a>);
    impl Serialize for Root<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            use serde::ser::SerializeStruct;
            let mut root = serializer.serialize_struct("CadIr", 1)?;
            root.serialize_field("design", &self.0)?;
            root.end()
        }
    }
    let small: Vec<Record> = (0..4).map(record).collect();
    let giant: Vec<Record> = (0..320).map(record).collect();
    let evals = vec![
        EvalRecord {
            id: "ev_0".into(),
            inner: &small,
        },
        EvalRecord {
            id: "ev_1_giant".into(),
            inner: &giant,
        },
        EvalRecord {
            id: "ev_2".into(),
            inner: &small,
        },
        EvalRecord {
            id: "ev_3".into(),
            inner: &small,
        },
    ];
    let run = |workers: usize| -> (Vec<u8>, crate::past_bounds::Measured) {
        let mut out = Vec::new();
        let mut measure = crate::past_bounds::Measure::new(&mut out);
        let root = Root(Design {
            evals: &evals,
            workers,
        });
        write_pretty_json_erased(
            None,
            JsonFloats::Canonical,
            None,
            &mut measure,
            &|adapter| root.serialize(adapter),
        )
        .expect("write");
        let measured = measure.finish();
        (out, measured)
    };
    let (serial_bytes, serial_measured) = run(1);
    let (par_bytes, par_measured) = run(4);
    assert_eq!(par_bytes, serial_bytes);
    assert_eq!(par_measured.records, serial_measured.records);
    assert_eq!(par_measured.outside, serial_measured.outside);
}

#[test]
fn spooled_canonical_json_multi_arena_document_parity_1_vs_8_workers() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, MemorySpool};
    use cadmpeg_core::text::{CodecId, NonBlankString};

    use crate::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use crate::design::ids::{ContainerId, EvaluationId};
    use crate::design::names::{NameEntry, NativeName, NativeNameValue};
    use crate::design::refs::{EntityRef, Evaluated, Position, RecordRef};
    use crate::document::CadIr;
    use crate::ids::{FaceId, Identity, PointId, ProductDefinitionId};
    use crate::math::Point3;
    use crate::native::NativeRecord;
    use crate::scalar::FinitePoint3;
    use crate::topology::Point;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("ctx");

    let mut ir = CadIr::empty();
    let codec = CodecId::new("f3d").expect("codec");
    let scope = ProductDefinitionId::mint("f3d:root:part#0").expect("scope");
    let container = ContainerId::mint("f3d:root:container#0").expect("container");

    // 1) Populate geometry.points (>= 128 elements) and design.names (>= 128 entries)
    for i in 0..220_usize {
        let id = PointId::mint(format!("f3d:root:pt#{i:04}")).expect("point id");
        let pos = FinitePoint3::new(Point3::new(
            f64::from(u32::try_from(i).expect("u32")),
            -0.0,
            0.25,
        ))
        .expect("finite");
        ir.geometry.points.push(Point::new(id, pos, None));
        let face_id = FaceId::mint(format!("f3d:root:face#{i:04}")).expect("face id");
        ir.design.names.entries_mut().insert(
            EntityRef::Face(face_id),
            NameEntry {
                native: Some(NativeName {
                    codec: codec.clone(),
                    value: NativeNameValue::Text(
                        NonBlankString::new(format!("face-{i}")).expect("text"),
                    ),
                }),
                ..NameEntry::new()
            },
        );
    }

    // 2) Populate multiple design.evaluations with StateDelta.{records, removed, names}
    for e in 0..8_usize {
        let mut delta = StateDelta::default();
        for i in 0..160_usize {
            let pid = PointId::mint(format!("f3d:root:pt#e{e}_{i:04}")).expect("delta pt");
            let pos = FinitePoint3::new(Point3::new(
                1.5,
                f64::from(u32::try_from(i).expect("u32")),
                -0.0,
            ))
            .expect("finite");
            delta.records.points.push(Point::new(pid, pos, None));
            delta.removed.push(RecordRef::Point(
                PointId::mint(format!("f3d:root:pt#r{e}_{i:04}")).expect("removed pt"),
            ));
            let fid = FaceId::mint(format!("f3d:root:face#e{e}_{i:04}")).expect("delta face");
            delta.names.insert(
                EntityRef::Face(fid),
                Some(NameEntry {
                    native: Some(NativeName {
                        codec: codec.clone(),
                        value: NativeNameValue::Text(
                            NonBlankString::new(format!("eval-{e}-face-{i}")).expect("text"),
                        ),
                    }),
                    ..NameEntry::new()
                }),
            );
        }
        ir.design.evaluations.push(Evaluation {
            content: Some(StateContent {
                base: StateBase::Empty,
                delta,
            }),
            ..Evaluation::new(
                EvaluationId::mint(format!("f3d:root:eval#{e:04}")).expect("eval id"),
                scope.clone(),
                Evaluated::State(Position::Start(container.clone())),
                EvaluationStatus::Current,
            )
        });
    }

    // 3) Populate native.* arena (>= 128 records)
    let native_records: Vec<NativeRecord> = (0..220_usize)
        .map(|i| {
            let id = Identity::new(format!("f3d:root:nat#{i:04}")).expect("nat id");
            let json = format!(r#"{{"id":"{}","index":{},"flag":true}}"#, id.as_str(), i);
            NativeRecord::from_canonical_identity(&ctx, id, json, 1).expect("native record")
        })
        .collect();
    let mut namespace = crate::native::NativeNamespace::default();
    namespace.arenas_mut().insert(
        NonBlankString::new("test_records").expect("arena name"),
        native_records,
    );
    ir.native.0.insert(codec, namespace);

    ir.finalize();

    let run_spooled = |workers: usize| {
        super::with_test_workers(workers, || {
            let (rendering, measured) =
                crate::document_digest::spooled_canonical_json(&ir, &MemorySpool).expect("spooled");
            let content_digest = rendering.content_digest.clone();
            let payload = rendering.into_payload();
            let payload_digest = payload.sha256().clone();
            let mut bytes = Vec::new();
            payload.write_to(&mut bytes).expect("write");
            (bytes, content_digest, payload_digest, measured)
        })
    };

    let (bytes_1, digest_1, payload_1, measured_1) = run_spooled(1);
    let (bytes_8, digest_8, payload_8, measured_8) = run_spooled(8);

    assert_eq!(
        bytes_8, bytes_1,
        "1T vs 8T spooled JSON bytes must match bit-for-bit"
    );
    assert_eq!(
        digest_8, digest_1,
        "1T vs 8T content_digest SHA-256 must match"
    );
    assert_eq!(
        payload_8, payload_1,
        "1T vs 8T payload_digest SHA-256 must match"
    );
    assert_eq!(measured_8.records, measured_1.records);
    assert_eq!(measured_8.outside, measured_1.outside);

    let (vec_1, vm_1) = super::with_test_workers(1, || {
        crate::document_digest::measured_canonical_json(&ir).expect("measured 1T")
    });
    let (vec_8, vm_8) = super::with_test_workers(8, || {
        crate::document_digest::measured_canonical_json(&ir).expect("measured 8T")
    });
    assert_eq!(vec_8, vec_1);
    assert_eq!(bytes_1.strip_suffix(b"\n"), Some(vec_8.as_slice()));
    assert_eq!(vm_8.records, vm_1.records);
    assert_eq!(vm_8.outside, vm_1.outside);
}

#[test]
fn each_row_with_a_large_t_spline_program_renders_in_a_chunk_of_its_own() {
    use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use crate::geometry::tsplines::{
        InlineTSplineSubtransform, TSplineSubtransform, TSplineSurfaceConstruction,
    };
    use crate::geometry::ProceduralSurface;

    let program = "v 0 0 0\n".repeat(1 << 17);
    let construction = TSplineSurfaceConstruction::try_new(
        [None; 2],
        0,
        TSplineSubtransform::Inline(
            InlineTSplineSubtransform::try_new(program, None, "values").unwrap(),
        ),
        0,
        Default::default(),
        false,
        None,
    )
    .unwrap();
    let surface = ProceduralSurface::new(
        crate::ids::ProceduralSurfaceId::mint("synthetic:test:construction#0")
            .expect("valid identity"),
        ProceduralSurfaceDefinition::TSpline {
            construction: Box::new(construction),
        },
        None,
    );
    let row = crate::brep::ProceduralWire::<crate::geometry::Surface> {
        owner: None,
        procedural: &surface,
    };
    let rows = [&row; 4];

    let chunks = super::build_chunks(&rows, 16, &super::STANDARD_ARENA, &|row| {
        super::RecordWeight::weight(row)
    });

    assert_eq!(chunks, [0..1, 1..2, 2..3, 3..4]);
}
