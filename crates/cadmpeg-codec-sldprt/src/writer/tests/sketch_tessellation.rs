// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use cadmpeg_ir::math::portable::Portable;
use cadmpeg_test_support::{edit, EditableDecodeResult};

use crate::test_support::appearance::sldprt_with_body_and_material;
use crate::test_support::container::make_block;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::sldprt_with_compressed_nested_sketch_profile;
use crate::test_support::history::sldprt_with_nested_arc_sketch;
use crate::test_support::history::sldprt_with_nested_circular_sketch;
use crate::test_support::history::sldprt_with_nested_elliptical_sketch;
use crate::test_support::history::sldprt_with_nested_nurbs_sketches;
use crate::test_support::history::sldprt_with_nested_sketch_profile;
use crate::test_support::native::sldprt_native;
use crate::test_support::native::update_sldprt_native;
use crate::test_support::parasolid::entity51;
use crate::test_support::parasolid::entity53_color;
use crate::test_support::parasolid::face_color_definition;
use crate::test_support::parasolid::owned_triangle;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::FACE_COLOR_DEFINITION_ID;
use crate::test_support::tessellation::display_list_payload;
use crate::test_support::tessellation::sldprt_with_body_and_display_list;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

const EPS_SKETCH_ANGLE: f64 = 1.0e-12;

use cadmpeg_ir::codec::write::EncodeInput;
use std::io::Cursor;

use cadmpeg_ir::codec::write::Encoder;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::SldprtCodec;

#[test]
fn decode_reads_planar_and_spatial_sketch_space() {
    use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Sketch Name="Spatial path" Type="3DSketch" id="40"/>
            <Sketch Name="Profile" Type="Sketch" id="41"/>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let decoded = EditableDecodeResult::from(decoded);
    assert!(matches!(
        decoded.ir().model.features[0].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::SpatialSketch { sketch: None })
    ));
    assert!(matches!(
        decoded.ir().model.features[1].evaluation.definition(),
        FeatureDefinition::Operation(FeatureOperation::Sketch {
            sketch: cadmpeg_ir::features::SketchFeatureBinding::Unresolved
                | cadmpeg_ir::features::SketchFeatureBinding::Planar(None),
            ..
        })
    ));
}

/// Edits each planar curve the design states.
fn edit_curves(decoded: &mut EditableDecodeResult, mut edit: impl FnMut(&mut PlanarCurve)) {
    for entity in &mut decoded.ir_mut().design.sketch_entities {
        match &mut entity.definition {
            EntityDefinition::Free(curve)
            | EntityDefinition::Defined {
                solved: Some(curve),
                ..
            } => edit(curve),
            EntityDefinition::Defined { solved: None, .. } => {}
        }
    }
}

/// Moves each end of a curve at `from` to `to`.
fn move_ends(curve: &mut PlanarCurve, from: Point2, to: Point2) {
    let moved = |point: &mut FinitePoint2| {
        if (point.get().u - from.u).abs() < EPS_SKETCH_ANGLE
            && (point.get().v - from.v).abs() < EPS_SKETCH_ANGLE
        {
            *point = FinitePoint2::new(to).unwrap();
        }
    };
    match curve {
        PlanarCurve::Line { start, end } => {
            moved(start);
            moved(end);
        }
        PlanarCurve::Point(position) => moved(position),
        _ => {}
    }
}

/// The start of the first line of the design.
fn first_start(decoded: &EditableDecodeResult) -> Point2 {
    decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .find_map(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Line { start, .. })
            | EntityDefinition::Defined {
                solved: Some(PlanarCurve::Line { start, .. }),
                ..
            } => Some(start.get()),
            _ => None,
        })
        .unwrap()
}

#[test]
fn semantic_writer_applies_line_sketch_edits() {
    use cadmpeg_ir::sketches::SketchGeometryDefinition;

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &sldprt_with_nested_sketch_profile(&triangle_body()),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let from = first_start(&decoded);
    let to = Point2 {
        u: from.u + 1.0,
        v: from.v,
    };
    edit_curves(&mut decoded, |curve| move_ends(curve, from, to));

    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let edited = regenerated
        .ir()
        .model
        .sketch_entities
        .iter()
        .flat_map(|entity| match entity.geometry.definition() {
            SketchGeometryDefinition::Line { start, end } => [start.u, end.u],
            _ => panic!("line sketch entity"),
        })
        .filter(|value| (*value - 1.0).abs() < 1.0e-12)
        .count();
    assert_eq!(edited, 2);
}

#[test]
fn semantic_writer_applies_compressed_line_sketch_edits() {
    use cadmpeg_ir::sketches::SketchGeometryDefinition;

    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    let image = crate::test_support::container::native_envelope_fixture(
        &sldprt_with_compressed_nested_sketch_profile(&triangle_body()),
    );
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(&image), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let from = first_start(&decoded);
    let to = Point2 {
        u: from.u,
        v: from.v + 2.0,
    };
    edit_curves(&mut decoded, |curve| move_ends(curve, from, to));

    let mut written = Vec::new();
    let limits = cadmpeg_core::decode::ResourceLimits {
        max_input_bytes: cadmpeg_core::decode::u64_from_index(image.len()),
        ..cadmpeg_core::decode::ResourceLimits::desktop()
    };
    SldprtCodec
        .plan(EncodeInput {
            limits,
            ..EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity()))
        })
        .unwrap()
        .write_to(&mut written)
        .unwrap();
    let scan = crate::test_support::container::scan(&written);
    let lane = scan
        .blocks
        .iter()
        .find(|block| {
            block
                .section
                .name()
                .is_some_and(|section| section.contains("ResolvedFeatures"))
        })
        .unwrap();
    assert!(lane
        .payload
        .windows(2)
        .any(|bytes| { bytes[0] == 0x78 && matches!(bytes[1], 0x01 | 0x9c | 0xda) }));
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(written), &DecodeOptions::default())
        .unwrap();
    let edited = regenerated
        .ir()
        .model
        .sketch_entities
        .iter()
        .flat_map(|entity| match entity.geometry.definition() {
            SketchGeometryDefinition::Line { start, end } => [start.v, end.v],
            _ => panic!("line sketch entity"),
        })
        .filter(|value| (*value - 2.0).abs() < 1.0e-12)
        .count();
    assert_eq!(edited, 2);
}

#[test]
fn conflicting_edits_of_a_shared_sketch_point_are_dropped() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &sldprt_with_nested_sketch_profile(&triangle_body()),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let from = first_start(&decoded);
    let mut first = true;
    edit_curves(&mut decoded, |curve| {
        if std::mem::take(&mut first) {
            if let PlanarCurve::Line { start, .. } = curve {
                *start = FinitePoint2::new(Point2 {
                    u: from.u + 1.0,
                    v: from.v,
                })
                .unwrap();
            }
        }
    });

    let report = SldprtCodec
        .plan(EncodeInput::new(
            decoded.ir(),
            Some(decoded.source_fidelity()),
        ))
        .unwrap()
        .report()
        .clone();
    assert!(
        report.losses.iter().any(|loss| {
            crate::test_support::is_edit_dropped(&loss.code)
                && loss.message.contains("conflicting positions")
        }),
        "{:?}",
        report.losses
    );
}

#[test]
fn semantic_writer_applies_circle_sketch_edits() {
    use cadmpeg_ir::sketches::SketchGeometryDefinition;

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &sldprt_with_nested_circular_sketch(&triangle_body()),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    edit_curves(&mut decoded, |curve| {
        if let PlanarCurve::Circle { center, radius } = curve {
            *center = FinitePoint2::new(Point2 {
                u: 250.0,
                v: center.get().v,
            })
            .unwrap();
            *radius = PositiveLength::new(750.0).unwrap();
        }
    });

    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    assert!(matches!(
        (regenerated.ir().model.sketch_entities[0].geometry).definition(),
        SketchGeometryDefinition::Circle {
            center,
            radius: actual_radius,
        } if *center == cadmpeg_ir::math::Point2 { u: 250.0, v: 0.0 } && actual_radius.get() == 750.0
    ));
}

#[test]
fn semantic_writer_applies_ellipse_sketch_edits() {
    use cadmpeg_ir::sketches::SketchGeometryDefinition;

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &sldprt_with_nested_elliptical_sketch(&triangle_body()),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    edit_curves(&mut decoded, |curve| {
        if let PlanarCurve::Ellipse {
            center,
            major,
            radii,
            ..
        } = curve
        {
            *center = FinitePoint2::new(Point2 {
                u: center.get().u,
                v: 125.0,
            })
            .unwrap();
            *major = UnitVector2::new([0.25_f64.portable_cos(), 0.25_f64.portable_sin()]).unwrap();
            *radii = [
                PositiveLength::new(1500.0).unwrap(),
                PositiveLength::new(500.0).unwrap(),
            ];
        }
    });

    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    assert!(matches!(
        regenerated.ir().model.sketch_entities[0].geometry.definition(),
        SketchGeometryDefinition::Ellipse {
            center,
            major_angle: angle,
            radii,
            bounds: None,
        } if *center == cadmpeg_ir::math::Point2 { u: 0.0, v: 125.0 }
            && ((angle.get() - 0.25).abs() < EPS_SKETCH_ANGLE) && radii.major().get() == 1500.0 && radii.minor().get() == 500.0
    ));
}

#[test]
fn semantic_writer_applies_bounded_arc_sketch_edits() {
    use cadmpeg_ir::scalar::Angle;
    use cadmpeg_ir::sketches::SketchGeometryDefinition;

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &sldprt_with_nested_arc_sketch(&triangle_body()),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let at = |u: f64, radius: f64, angle: f64| Point2 {
        u: u + radius * angle.portable_cos(),
        v: radius * angle.portable_sin(),
    };
    let mut moves = Vec::new();
    edit_curves(&mut decoded, |curve| {
        if let PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } = curve
        {
            let before = center.get();
            for (angle, moved) in [(*start, 0.25), (*end, 1.25)] {
                let from = at(before.u, radius.get(), angle.get());
                moves.push((
                    Point2 {
                        u: from.u,
                        v: from.v + before.v,
                    },
                    at(100.0, 800.0, moved),
                ));
            }
            moves.push((before, Point2 { u: 100.0, v: 0.0 }));
            *center = FinitePoint2::new(Point2 { u: 100.0, v: 0.0 }).unwrap();
            *radius = PositiveLength::new(800.0).unwrap();
            *start = Angle::new(0.25).unwrap();
            *end = Angle::new(1.25).unwrap();
        }
    });
    assert_eq!(moves.len(), 3);
    edit_curves(&mut decoded, |curve| {
        for (from, to) in &moves {
            move_ends(curve, *from, *to);
        }
    });

    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    assert!(regenerated.ir().model.sketch_entities.iter().any(
        |entity| matches!(*entity.geometry.definition(),
            SketchGeometryDefinition::Arc {
                center,
                radius: actual_radius,
                start_angle: start,
                end_angle: end,
            } if center == cadmpeg_ir::math::Point2 { u: 100.0, v: 0.0 }
                && ((start.get() - 0.25).abs() < EPS_SKETCH_ANGLE && (end.get() - 1.25).abs() < EPS_SKETCH_ANGLE) && actual_radius.get() == 800.0
        )));
}

#[test]
fn semantic_writer_applies_rational_and_non_rational_sketch_nurbs_edits() {
    use cadmpeg_ir::sketches::SketchGeometryDefinition;

    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &sldprt_with_nested_nurbs_sketches(&triangle_body()),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    edit_curves(&mut decoded, |curve| {
        let PlanarCurve::Nurbs(curve) = curve else {
            return;
        };
        curve
            .try_map_control_points(|pole_index, point| {
                let mut point = point.get();
                if pole_index == 1 {
                    point.v += 250.0;
                }
                FinitePoint2::new(point).ok_or(())
            })
            .unwrap();
        if let Some(mut weights) = curve.pole_rows().weights() {
            weights[1] = 0.75;
            let poles = cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles::from_lanes(
                curve.pole_rows().raw_points(),
                Some(weights),
            )
            .unwrap();
            edit::replace(curve, |previous| {
                cadmpeg_ir::geometry::pcurve::PcurveNurbs::new(
                    previous.degree(),
                    previous.knots().to_vec(),
                    poles,
                    previous.periodic(),
                )
            })
            .unwrap();
        }
    });

    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let splines = regenerated
        .ir()
        .model
        .sketch_entities
        .iter()
        .filter_map(|entity| match entity.geometry.definition() {
            SketchGeometryDefinition::Nurbs { curve } => {
                Some((curve.control_points(), curve.pole_rows().weights()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(splines.len(), 2);
    assert!(splines
        .iter()
        .all(|(points, _)| (points[1].v - 1250.0).abs() < 1.0e-12));
    assert!(splines
        .iter()
        .any(|(_, weights)| *weights == Some(vec![1.0, 0.75, 1.0])));
}

#[test]
fn semantic_writer_preserves_opaque_auxiliary_blocks() {
    let payload = b"vendor-private\x00\x01\x02";
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x77, "Contents/CustomData", payload));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        cadmpeg_ir::features::geometry::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
            .unwrap(),
    );

    assert!(regenerated
        .source_fidelity()
        .retained_records()
        .iter()
        .any(|(id, record)| {
            regenerated
                .source_fidelity()
                .annotations
                .provenance
                .get(id.as_str())
                .is_some_and(|note| note.stream() == "Contents/CustomData")
                && record.data() == Some(payload.as_slice())
        }));
}

#[test]
fn semantic_writer_round_trips_all_supported_lanes_together() {
    use cadmpeg_ir::appearance::AppearanceTarget;

    let mut body = Vec::new();
    body.extend(face_color_definition());
    body.extend(entity51(2, 500, 0x0017, &[700, 0, 0, 0, 0, 0]));
    body.extend(entity51(
        1,
        700,
        FACE_COLOR_DEFINITION_ID,
        &[0, 0, 0, 0, 0, 900],
    ));
    body.extend(entity53_color(900, [0.25, 0.5, 0.75]));
    body.extend(owned_triangle(0, 700, 0.0));
    let mut source = sldprt_with_body_and_material(&body, "Steel", [32, 64, 128]);
    source.extend(make_block(
        0x41,
        "Contents/DisplayLists",
        &display_list_payload(),
    ));
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords Name="Bracket"><Configuration Name="Default" Material="Steel"/><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">12.5mm</Dimension></Extrusion></Keywords>"#));
    source.extend(make_block(0x77, "Contents/CustomData", b"opaque-state"));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        cadmpeg_ir::features::geometry::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 2.0,
        ))
        .expect("a finite position is a point"),
    );
    decoded.ir_mut().model.tessellations[0]
        .edit_vertices(|vertex| {
            vertex.z = 125.0;
            Ok(())
        })
        .unwrap();
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        native.feature_histories[0].features[0]
            .parameters
            .insert(cadmpeg_core::nonblank_literal!("Depth"), "20mm".into());
    });

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
            .unwrap(),
    );

    assert!(regenerated
        .ir()
        .model
        .appearances
        .iter()
        .any(|appearance| appearance.name.as_deref() == Some("Steel")));
    assert!(regenerated
        .ir()
        .model
        .appearance_bindings
        .iter()
        .any(|binding| matches!(&binding.target.entity, AppearanceTarget::Face(_))));
    assert_eq!(
        regenerated.ir().model.tessellations[0].vertices()[0].z,
        125.0
    );
    assert_eq!(
        sldprt_native(regenerated.ir()).feature_histories[0].features[0].parameters["Depth"],
        "20mm"
    );
    assert!(regenerated
        .source_fidelity()
        .retained_records()
        .iter()
        .any(|(id, record)| {
            regenerated
                .source_fidelity()
                .annotations
                .provenance
                .get(id.as_str())
                .is_some_and(|note| note.stream() == "Contents/CustomData")
                && record.data() == Some(b"opaque-state".as_slice())
        }));

    let written = regenerated
        .source_fidelity()
        .retained_record("sldprt:file:source-image#0")
        .and_then(|record| record.data())
        .unwrap();
    let scan = crate::test_support::container::scan(written);
    assert_eq!(scan.directory.len(), scan.blocks.len());
    for block in &scan.blocks {
        let section = block.section.name().unwrap();
        if section == "Contents/CustomData" {
            assert_eq!(block.type_id, 0x77);
        }
        assert!(scan.directory.iter().any(|entry| {
            entry.name == section && entry.size == block.comp_sz && entry.type_id == block.type_id
        }));
    }
}

#[test]
fn semantic_writer_preserves_display_list_geometry() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_display_list(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        cadmpeg_ir::features::geometry::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );
    decoded.ir_mut().model.tessellations[0]
        .edit_vertices(|vertex| {
            vertex.z = 250.0;
            Ok(())
        })
        .unwrap();

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    assert_eq!(regenerated.ir().model.tessellations.len(), 1);
    let mesh = &regenerated.ir().model.tessellations[0];
    assert_eq!(mesh.vertices()[0].z, 250.0);
    assert_eq!(mesh.triangles(), vec![[0, 1, 2]]);
    assert_eq!(mesh.strip_lengths(), vec![3]);
    assert_eq!(mesh.channels().len(), 6);
}

#[test]
fn semantic_writer_keeps_stored_tessellations_past_f32_range() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_display_list(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    decoded.ir_mut().model.tessellations[0]
        .edit_vertices(|vertex| {
            vertex.x = f64::MAX;
            Ok(())
        })
        .unwrap();
    let mut output = Vec::new();
    let report = SldprtCodec
        .plan(EncodeInput::new(
            decoded.ir(),
            Some(decoded.source_fidelity()),
        ))
        .unwrap()
        .write_to(&mut output)
        .unwrap();
    let kept = report
        .losses
        .iter()
        .find(|loss| crate::test_support::is_edit_dropped(&loss.code))
        .unwrap_or_else(|| panic!("{:?}", report.losses));
    assert!(
        kept.message
            .contains("tessellation position exceeds f32 range")
            && kept
                .message
                .contains(decoded.ir().model.tessellations[0].id.as_str()),
        "{}",
        kept.message
    );
    let written = SldprtCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .unwrap();
    let stored = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_display_list(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let vertices = |ir: &cadmpeg_ir::CadIr| {
        ir.model
            .tessellations
            .iter()
            .map(cadmpeg_ir::tessellation::Tessellation::vertices)
            .collect::<Vec<_>>()
    };
    assert_eq!(vertices(written.ir()), vertices(stored.ir()));
}

#[test]
fn semantic_writer_expands_indexed_tessellation() {
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::tessellation::{Tessellation, TessellationChannel};

    let corner_normals = vec![
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(-1.0, 0.0, 0.0),
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(0.0, 0.0, -1.0),
    ];
    let mesh = Tessellation::new(
        cadmpeg_ir::tessellation::TessellationId::mint("synthetic:test:tessellation#indexed")
            .expect("valid identity"),
        cadmpeg_ir::tessellation::TessellationMesh::from_corner_lanes(
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            vec![[0, 1, 2], [0, 2, 3]],
            Some(corner_normals.clone()),
        )
        .expect("normals cover the mesh"),
        vec![TessellationChannel::new(
            cadmpeg_ir::tessellation::ChannelAddressing::Vertex {},
            1,
            cadmpeg_ir::codec_name!("sldprt:7"),
            Some(2),
            vec![10, 11, 12, 13],
        )
        .expect("valid channel")],
    )
    .expect("valid tessellation");
    let expanded = crate::writer::sequential_tessellation(&mesh).unwrap();
    assert_eq!(expanded.strip_lengths(), vec![3, 3]);
    assert_eq!(expanded.triangles(), vec![[0, 1, 2], [3, 4, 5]]);
    assert_eq!(expanded.vertex_count(), 6);
    assert_eq!(expanded.vertex_normals(), corner_normals);
    assert!(expanded.per_corner_normals().is_empty());
    assert_eq!(expanded.channels()[0].count(), 6);
    assert_eq!(expanded.channels()[0].data(), vec![10, 11, 12, 10, 12, 13]);

    let attributed = mesh
        .clone()
        .with_triangle_groups(vec![
            cadmpeg_ir::tessellation::TessellationTriangleGroup::new(
                Some("synthetic:test:group#0".into()),
                vec![0, 1],
            ),
        ])
        .expect("valid triangle group partition");
    let expanded = crate::writer::sequential_tessellation(&attributed).unwrap();
    assert!(expanded.triangle_groups().is_empty());
    assert_eq!(expanded.triangles(), vec![[0, 1, 2], [3, 4, 5]]);

    let edged = mesh
        .with_feature_edges(vec![[0, 1]])
        .expect("valid feature edge");
    let expanded = crate::writer::sequential_tessellation(&edged).unwrap();
    assert!(expanded.feature_edges().is_empty());
    assert_eq!(expanded.vertex_count(), 6);
}

#[test]
fn semantic_writer_writes_default_channels_for_more_auxiliary_channels_than_the_table_carries() {
    use cadmpeg_ir::tessellation::Tessellation;

    // The display-list table carries exactly three auxiliary channels after
    // the strip, position and normal channels. A mesh stating a fourth is
    // written with the table's default channels and named.
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_display_list(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let original = decoded.ir().model.tessellations[0].clone();
    assert_eq!(original.channels().len(), 6);
    let mut channels = original.channels().to_vec();
    channels.push(channels[5].clone());
    let mut extended = Tessellation::new(
        cadmpeg_ir::tessellation::TessellationId::mint("synthetic:test:tessellation#extra-channel")
            .expect("valid identity"),
        original.mesh().clone().into_raw(),
        channels,
    )
    .unwrap();
    extended.id = original.id.clone();
    extended.of = original.of.clone();
    decoded.ir_mut().model.tessellations[0] = extended;

    let report = SldprtCodec
        .plan(EncodeInput::new(
            decoded.ir(),
            Some(decoded.source_fidelity()),
        ))
        .unwrap()
        .report()
        .clone();
    assert!(
        report.losses.iter().any(|loss| {
            loss.code.local_code() == "writer.tessellation-metadata-omitted"
                && loss
                    .message
                    .starts_with("1 tessellation(s) state auxiliary channels")
                && loss.message.contains(original.id.as_str())
        }),
        "{:#?}",
        report.losses
    );
    crate::test_support::plan_inherited_write(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut Vec::new(),
    )
    .unwrap();
}
