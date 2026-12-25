use super::super::assert_lossless_and_valid;
use super::super::write_at;
use crate::test_support::decode;
use crate::test_support::plan_at;
use crate::test_support::test_owned::explicit_void_solid_file;
use crate::test_support::test_solids_and_structure::explicit_non_manifold_open_shell_file;
use crate::test_support::test_surface_fixtures::trimmed_plane_file;
use crate::IgesCodec;
use crate::IgesVersion;
use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::Codec;
use cadmpeg_test_support::appearance::shown_color;
use std::io::Cursor;

/// The document of the explicit solid with a void shell.
#[track_caller]
fn void_solid() -> CadIr {
    decode(explicit_void_solid_file().0).ir().clone()
}

/// The IGES 5.3 synthesis of `ir`.
#[track_caller]
fn synthesized(ir: &CadIr) -> crate::writer::Synthesis {
    crate::writer::tests::synthesis_and_dispositions(ir, IgesVersion::V5_3)
        .expect("synthesis")
        .0
}

/// The decode of the synthesis of `ir` at `version`.
#[track_caller]
fn reread(ir: &CadIr, version: IgesVersion) -> DecodeResult {
    decode(
        crate::writer::tests::synthesize(ir, version)
            .expect("synthesis")
            .bytes,
    )
}

#[track_caller]
fn sheet_body(ir: &CadIr) -> &Body {
    ir.geometry
        .bodies
        .iter()
        .find(|body| body.kind == BodyKind::Sheet)
        .expect("sheet body")
}

#[track_caller]
fn sheet_body_mut(ir: &mut CadIr) -> &mut Body {
    ir.geometry
        .bodies
        .iter_mut()
        .find(|body| body.kind == BodyKind::Sheet)
        .expect("sheet body")
}

/// The Directory labels of the records of `entity_type` in `ir`.
fn entity_labels(ir: &CadIr, entity_type: i64) -> Vec<String> {
    ir.native
        .namespace_any("iges")
        .expect("IGES native")
        .arenas()["entities"]
        .iter()
        .filter(|record| {
            record.field("entity_type").and_then(|value| value.as_i64()) == Some(entity_type)
        })
        .map(|record| {
            let bytes =
                crate::test_support::native_bytes(&record.field("label").expect("Directory label"));
            String::from_utf8(bytes)
                .expect("ASCII label")
                .trim()
                .to_owned()
        })
        .collect()
}

#[track_caller]
fn emitted_label(ir: &CadIr, entity_type: i64) -> String {
    entity_labels(ir, entity_type)
        .into_iter()
        .next()
        .expect("owning entity")
}

#[test]
fn encode_regenerates_decoded_brep_void_shell_without_source_bytes() {
    let decoded = decode(explicit_void_solid_file().0);
    let source_region = &decoded.ir().geometry.regions[0];
    assert_eq!(source_region.stated_shells().count(), 2);
    assert!(decoded
        .ir()
        .geometry
        .shells
        .iter()
        .find(|shell| Some(&shell.id)
            == source_region
                .stated_shells()
                .cloned()
                .collect::<Vec<_>>()
                .get(1))
        .is_some_and(|shell| decoded
            .ir()
            .geometry
            .stated_shell_faces(&shell.id)
            .all(|face| face.sense == Sense::Reversed)));
    let (_, written) = write_at(decoded.ir(), IgesVersion::V5_3);

    let round_trip = decode(written);
    let body = round_trip
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| body.kind == BodyKind::Solid)
        .unwrap();
    let region = round_trip
        .ir()
        .geometry
        .regions
        .iter()
        .find(|region| region.body == body.id)
        .unwrap();
    assert_eq!(region.stated_shells().count(), 2);
    let void_shell = round_trip
        .ir()
        .geometry
        .shells
        .iter()
        .find(|shell| shell.id == region.stated_shells().cloned().collect::<Vec<_>>()[1])
        .unwrap();
    assert!(round_trip
        .ir()
        .geometry
        .stated_shell_faces(&void_shell.id)
        .all(|face| face.sense == Sense::Reversed));
    assert_lossless_and_valid(&round_trip);
}

#[test]
fn synthesized_solid_preserves_long_name_color_and_visibility() {
    let mut ir = void_solid();
    let body = ir.geometry.bodies.first_mut().expect("body");
    body.name = Some("Hidden Red Body".into());
    body.color = cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0);
    body.visible = Some(false);

    let generated = synthesized(&ir);
    assert!(!generated.losses.iter().any(|loss| {
        loss.code == crate::loss::IgesLossCode::WriterBodyNameNotRepresented.kind()
    }));
    assert_eq!(generated.counts.get("406_name_property"), Some(&1));
    let round_trip = decode(generated.bytes);
    let body = round_trip
        .ir()
        .geometry
        .bodies
        .first()
        .expect("round-trip body");
    assert_eq!(emitted_label(round_trip.ir(), 186), "SOLID");
    assert_eq!(body.name.as_deref(), Some("Hidden Red Body"));
    assert_eq!(
        shown_color(round_trip.ir(), &body.id),
        ir.geometry.bodies[0].color
    );
    assert_eq!(body.visible, Some(false));
}

#[test]
fn synthesized_solid_writes_short_body_name_to_directory() {
    let mut ir = void_solid();
    ir.geometry.bodies[0].name = Some("RED_BODY".into());
    let generated = synthesized(&ir);
    assert!(!generated.losses.iter().any(|loss| {
        loss.code == crate::loss::IgesLossCode::WriterBodyNameNotRepresented.kind()
    }));
    let round_trip = decode(generated.bytes);
    assert_eq!(emitted_label(round_trip.ir(), 186), "RED_BODY");
    assert_eq!(
        round_trip.ir().geometry.bodies[0].name.as_deref(),
        Some("RED_BODY")
    );
}

#[test]
fn synthesized_solid_round_trips_long_body_name() {
    let mut ir = void_solid();
    ir.geometry.bodies[0].name = Some("A LONGER BODY NAME".into());
    let generated = synthesized(&ir);
    assert!(!generated.losses.iter().any(|loss| {
        loss.code == crate::loss::IgesLossCode::WriterBodyNameNotRepresented.kind()
    }));
    let round_trip = decode(generated.bytes);
    assert_eq!(
        round_trip.ir().geometry.bodies[0].name.as_deref(),
        Some("A LONGER BODY NAME")
    );
    let rewritten = crate::writer::tests::synthesize(round_trip.ir(), IgesVersion::V5_3)
        .expect("decoded name writes again");
    let redecoded = decode(rewritten.bytes);
    assert_eq!(
        redecoded.ir().geometry.bodies[0].name.as_deref(),
        Some("A LONGER BODY NAME")
    );
}

#[test]
fn decoded_body_name_edit_writes_updated_property() {
    let mut ir = void_solid();
    ir.geometry.bodies[0].name = Some("FIRST NAME".into());
    let first = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).expect("first synthesis");
    let mut decoded = decode(first.bytes).ir().clone();
    decoded.geometry.bodies[0].name = Some("SECOND NAME".into());
    let updated =
        crate::writer::tests::synthesize(&decoded, IgesVersion::V5_3).expect("updated synthesis");
    let round_trip = decode(updated.bytes);
    assert_eq!(
        round_trip.ir().geometry.bodies[0].name.as_deref(),
        Some("SECOND NAME")
    );
}

#[test]
fn synthesized_solid_round_trips_iges_string_sensitive_name() {
    let mut ir = void_solid();
    ir.geometry.bodies[0].name = Some(" A,B;7H@R0@ ".into());
    let round_trip = reread(&ir, IgesVersion::V5_3);
    assert_eq!(
        round_trip.ir().geometry.bodies[0].name.as_deref(),
        Some(" A,B;7H@R0@ ")
    );
}

#[test]
fn synthesized_solid_round_trips_name_across_parameter_cards() {
    let mut ir = void_solid();
    let name = "NAME WITH PUNCTUATION,;H".repeat(12);
    ir.geometry.bodies[0].name = Some(name.clone());
    let round_trip = reread(&ir, IgesVersion::V5_3);
    assert_eq!(
        round_trip.ir().geometry.bodies[0].name.as_deref(),
        Some(name.as_str())
    );
}

#[test]
fn synthesized_solid_reports_unencodable_body_name() {
    let mut ir = void_solid();
    ir.geometry.bodies[0].name = Some("Café".into());
    let generated = synthesized(&ir);
    assert!(generated.losses.iter().any(|loss| {
        loss.code == crate::loss::IgesLossCode::WriterBodyNameNotRepresented.kind()
            && loss.message.contains("Type 406 Form 15")
    }));
    assert_eq!(generated.counts.get("406_name_property"), None);
}

/// A Type 144 has one Directory colour field for its face and the sheet body
/// a decode generates for it, so it states the face colour and charges a body
/// colour that differs.
#[test]
fn a_trimmed_face_colour_replaces_a_different_body_colour_with_a_charge() {
    let decoded = decode(trimmed_plane_file());
    let blue = cadmpeg_ir::topology::Color::new(0.0, 0.0, 1.0, 1.0);
    for (body_color, charged) in [
        (cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0), true),
        (blue, false),
    ] {
        let mut ir = decoded.ir().clone();
        ir.geometry.bodies[0].color = body_color;
        ir.geometry.faces[0].color = blue;
        let generated = synthesized(&ir);
        assert_eq!(generated.counts.get("144_trimmed_surface"), Some(&1));
        assert_eq!(
            generated.losses.iter().any(|loss| {
                loss.code == crate::loss::IgesLossCode::WriterBodyColorNotRepresented.kind()
                    && loss.message.contains(ir.geometry.bodies[0].id.as_str())
                    && loss.message.contains(ir.geometry.faces[0].id.as_str())
            }),
            charged
        );
        let round_trip = decode(generated.bytes);
        let read = round_trip.ir();
        assert_eq!(shown_color(read, &read.geometry.faces[0].id), blue);
        assert_eq!(shown_color(read, &read.geometry.bodies[0].id), blue);
    }
}

#[test]
fn synthesized_solid_writes_custom_rgb_and_reports_opacity() {
    let mut ir = void_solid();
    ir.geometry.bodies[0].color = cadmpeg_ir::topology::Color::new(0.2, 0.4, 0.6, 0.5);
    let generated = synthesized(&ir);
    assert!(!generated.losses.iter().any(|loss| {
        loss.code == crate::loss::IgesLossCode::WriterBodyColorNotRepresented.kind()
    }));
    assert!(generated.losses.iter().any(|loss| {
        loss.code == crate::loss::IgesLossCode::WriterBodyOpacityNotRepresented.kind()
            && loss.message.contains(ir.geometry.bodies[0].id.as_str())
    }));
    assert_eq!(generated.counts.get("314_color_definition"), Some(&1));
    let round_trip = decode(generated.bytes);
    assert_eq!(
        shown_color(round_trip.ir(), &round_trip.ir().geometry.bodies[0].id),
        cadmpeg_ir::topology::Color::new(0.2, 0.4, 0.6, 1.0)
    );
    assert!(!round_trip.report().losses.iter().any(|loss| {
        loss.message
            .contains("Directory color number or definition pointer is invalid")
            || loss
                .message
                .contains("color definition Directory fields are invalid")
    }));
}

#[test]
fn synthesized_trimmed_sheet_writes_custom_rgb_in_legacy_versions() {
    let decoded = decode(trimmed_plane_file());
    let mut ir = decoded.ir().clone();
    let body = sheet_body_mut(&mut ir);
    body.color = cadmpeg_ir::topology::Color::new(0.2, 0.4, 0.6, 1.0);
    for version in [IgesVersion::V4_0, IgesVersion::V5_0] {
        let generated = crate::writer::tests::synthesize(&ir, version).expect("synthesis");
        assert_eq!(generated.counts.get("314_color_definition"), Some(&1));
        let round_trip = decode(generated.bytes);
        let body = sheet_body(round_trip.ir());
        assert_eq!(
            shown_color(round_trip.ir(), &body.id),
            cadmpeg_ir::topology::Color::new(0.2, 0.4, 0.6, 1.0)
        );
    }
}

#[test]
fn synthesized_trimmed_sheet_round_trips_name_in_legacy_versions() {
    let decoded = decode(trimmed_plane_file());
    let mut ir = decoded.ir().clone();
    let body = sheet_body_mut(&mut ir);
    body.name = Some("LEGACY SHEET NAME".into());
    for version in [IgesVersion::V4_0, IgesVersion::V5_0] {
        let round_trip = reread(&ir, version);
        let body = sheet_body(round_trip.ir());
        assert_eq!(body.name.as_deref(), Some("LEGACY SHEET NAME"));
    }
}

#[test]
fn synthesized_trimmed_sheet_presents_owning_body() {
    let decoded = decode(trimmed_plane_file());
    let mut ir = decoded.ir().clone();
    let body = sheet_body_mut(&mut ir);
    body.name = Some("SHEET_A".into());
    body.color = cadmpeg_ir::topology::Color::new(0.0, 1.0, 0.0, 1.0);
    body.visible = Some(false);
    let round_trip = reread(&ir, IgesVersion::V5_3);
    assert_eq!(emitted_label(round_trip.ir(), 144), "SHEET_A");
    let body = sheet_body(round_trip.ir());
    assert_eq!(
        shown_color(round_trip.ir(), &body.id),
        sheet_body(&ir).color
    );
    assert_eq!(body.visible, Some(false));
    assert_eq!(body.name.as_deref(), Some("SHEET_A"));
}

#[test]
fn synthesized_brep_sheet_presents_owning_shell() {
    let decoded = decode(explicit_non_manifold_open_shell_file());
    let mut ir = decoded.ir().clone();
    let body = sheet_body_mut(&mut ir);
    body.name = Some("SHELL_A".into());
    body.color = cadmpeg_ir::topology::Color::new(0.0, 0.0, 1.0, 1.0);
    body.visible = Some(false);
    let round_trip = reread(&ir, IgesVersion::V5_3);
    assert_eq!(emitted_label(round_trip.ir(), 514), "SHELL_A");
    let body = sheet_body(round_trip.ir());
    assert_eq!(body.name.as_deref(), Some("SHELL_A"));
    assert_eq!(
        shown_color(round_trip.ir(), &body.id),
        sheet_body(&ir).color
    );
    assert_eq!(body.visible, Some(false));
}

#[test]
fn encode_type_186_uses_ordered_region_shell_roles() {
    let mut ir = void_solid();
    let region = &mut ir.geometry.regions[0];
    let source_outer = region.stated_shells().cloned().collect::<Vec<_>>()[0].clone();
    let source_void = region.stated_shells().cloned().collect::<Vec<_>>()[1].clone();
    let reversed = vec![source_void.clone(), source_outer.clone()];
    region.set_shells(reversed.clone());

    let (exterior, voids) = crate::writer::solid_shell_roles(region, &reversed).unwrap();
    assert_eq!(exterior, &source_void);
    assert_eq!(voids, std::slice::from_ref(&source_outer));

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let index = crate::writer::records::TopologyIndex::new(&ir);
    let ignored = crate::writer::ignored_carrier_geometry(&ctx, &index).unwrap();
    let topology = crate::writer::validate_brep_topology(
        &ctx,
        &index,
        &ignored,
        crate::IgesVersion::V5_3,
        &mut Vec::new(),
    )
    .unwrap();
    let entities = crate::writer::brep_entities(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
        topology,
        &ignored,
        &mut std::collections::BTreeMap::new(),
        &mut Vec::new(),
    )
    .unwrap();
    let shell_indices = entities
        .iter()
        .enumerate()
        .filter_map(|(index, entity)| (entity.type_code == 514).then_some(index))
        .collect::<Vec<_>>();
    assert_eq!(shell_indices.len(), 2);
    let solid = entities
        .iter()
        .find(|entity| entity.type_code == 186)
        .unwrap();
    let expected = format!(
        "186,{},1,1,{},1;",
        crate::writer::reference_marker(shell_indices[0]),
        crate::writer::reference_marker(shell_indices[1])
    );
    assert_eq!(String::from_utf8(solid.parameter_text()).unwrap(), expected);
}

/// `PROP1` and `PROP2` follow the Global minimum resolution that the written
/// file states: control points within it of one plane define that plane, and
/// ends closer than it coincide; ends exactly that far apart do not.
#[test]
fn type_126_claims_follow_the_written_minimum_resolution() {
    let resolution = 0.1;
    let cases = [
        (
            "planar-within-resolution",
            Point3::new(2.0, 1.0, 0.05),
            [1, 0],
        ),
        (
            "closed-within-resolution",
            Point3::new(0.05, 0.0, 0.0),
            [1, 1],
        ),
        ("ends-at-the-resolution", Point3::new(0.1, 0.0, 0.0), [1, 0]),
    ];
    for (name, last, expected) in cases {
        let nurbs = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0],
            vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
                last,
            ],
            None,
            false,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        let mut ir = CadIr::empty();
        ir.tolerances.linear =
            cadmpeg_ir::scalar::PositiveLength::new(resolution).expect("a positive resolution");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: CurveId::mint(format!("test:model:curve#{name}")).expect("identity grammar"),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
            source_object: None,
        });
        let plan =
            plan_at(IgesVersion::V5_3, &ir, None).unwrap_or_else(|error| panic!("{name}: {error}"));
        let mut written = Vec::new();
        plan.write_to(&mut written)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let decoded = IgesCodec
            .decode(&mut Cursor::new(written), &DecodeOptions::default())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(
            decoded.ir().tolerances.linear.get(),
            resolution,
            "{name}: Global minimum resolution"
        );
        let entity = decoded.ir().native.namespace_any("iges").unwrap().arenas()["entities"]
            .iter()
            .find(|record| {
                record.field("entity_type").and_then(|value| value.as_i64()) == Some(126)
            })
            .unwrap_or_else(|| panic!("{name}: missing Type 126 entity"));
        let parameters = crate::test_support::native_parameters(&decoded, entity);
        let parameters = parameters.as_array().unwrap();
        for (index, expected_value) in expected.into_iter().enumerate() {
            assert_eq!(
                parameters[index + 3]["value"]["value"].as_i64(),
                Some(expected_value),
                "{name}: Type 126 property {}",
                index + 1
            );
        }
        assert!(
            decoded.report().losses.is_empty(),
            "{name}: {:?}",
            decoded.report().losses
        );
    }
}

/// What the writer and the reader report on the written Type 128 entity.
#[derive(Clone, Copy)]
enum Type128ReadBack {
    /// No loss on write or read.
    Clean,
    /// No spline claim loss on write or read.
    Agrees,
    /// The writer states a closure flag that the boundary controls do not
    /// decide, with a message that holds each of these texts, and the reader
    /// reports only unchecked claims.
    Unchecked(&'static [&'static str]),
}

/// Writes `nurbs` alone at the Global minimum resolution `resolution`, reads
/// the file back, and checks Type 128 `PROP1` to `PROP3` against `expected`
/// and the losses against `read_back`.
fn assert_type_128_properties(
    name: &str,
    nurbs: NurbsSurface,
    resolution: f64,
    expected: [i64; 3],
    read_back: Type128ReadBack,
) {
    let mut ir = CadIr::empty();
    ir.tolerances.linear =
        cadmpeg_ir::scalar::PositiveLength::new(resolution).expect("a positive resolution");
    ir.geometry.surfaces.push(Surface {
        id: SurfaceId::mint(format!("test:model:surface#{name}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
        source_object: None,
    });
    let plan =
        plan_at(IgesVersion::V5_3, &ir, None).unwrap_or_else(|error| panic!("{name}: {error}"));
    let assumed = plan
        .report()
        .losses
        .iter()
        .filter(|loss| {
            [
                crate::loss::IgesLossCode::WriterSplineClaimSampled,
                crate::loss::IgesLossCode::WriterSplineClaimAssumed,
            ]
            .iter()
            .any(|code| loss.code == code.kind())
        })
        .map(|loss| loss.message.clone())
        .collect::<Vec<_>>();
    let mut written = Vec::new();
    plan.write_to(&mut written)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    let decoded = IgesCodec
        .decode(&mut Cursor::new(written), &DecodeOptions::default())
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    assert_eq!(
        decoded.ir().tolerances.linear.get(),
        resolution,
        "{name}: Global minimum resolution"
    );
    let entity = decoded.ir().native.namespace_any("iges").unwrap().arenas()["entities"]
        .iter()
        .find(|record| record.field("entity_type").and_then(|value| value.as_i64()) == Some(128))
        .unwrap_or_else(|| panic!("{name}: missing Type 128 entity"));
    let parameters = crate::test_support::native_parameters(&decoded, entity);
    let parameters = parameters.as_array().unwrap();
    for (index, expected_value) in expected.into_iter().enumerate() {
        assert_eq!(
            parameters[index + 5]["value"]["value"].as_i64(),
            Some(expected_value),
            "{name}: Type 128 property {}",
            index + 1
        );
    }
    let losses = &decoded.report().losses;
    let claims = losses
        .iter()
        .filter(|loss| loss.code == crate::loss::IgesLossCode::SplineClaimRecovered.kind())
        .collect::<Vec<_>>();
    match read_back {
        Type128ReadBack::Clean => {
            assert!(assumed.is_empty(), "{name}: {assumed:?}");
            assert!(losses.is_empty(), "{name}: {losses:?}");
        }
        Type128ReadBack::Agrees => {
            assert!(assumed.is_empty(), "{name}: {assumed:?}");
            assert!(claims.is_empty(), "{name}: {claims:?}");
        }
        Type128ReadBack::Unchecked(texts) => {
            for text in texts {
                assert!(
                    assumed.iter().any(|message| message.contains(text)),
                    "{name}: {text}: {assumed:?}"
                );
            }
            assert!(
                !claims.is_empty()
                    && claims
                        .iter()
                        .all(|loss| loss.message.contains("could not be checked")),
                "{name}: {claims:?}"
            );
        }
    }
}

/// Type 128 `PROP1` and `PROP2` state whether the boundary curves at the ends
/// of the stated `u` and `v` ranges coincide within the Global minimum
/// resolution that the written file states, and `PROP3` states whether the
/// weights are equal.
#[test]
fn type_128_claims_follow_the_written_minimum_resolution() {
    let resolution = 0.1;
    let cases = [
        ("closed-u-within-resolution", 0.05, 1.0, None, [1, 0, 1]),
        ("open", 0.2, 1.0, None, [0, 0, 1]),
        ("closed-v-within-resolution", 0.2, 0.05, None, [0, 1, 1]),
        ("equal-weights", 0.2, 1.0, Some(2.0), [0, 0, 1]),
    ];
    for (name, u_gap, v_gap, weight, expected) in cases {
        let rows = vec![
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, v_gap, 0.0)],
            vec![Point3::new(1.0, 0.0, 1.0), Point3::new(1.0, v_gap, 1.0)],
            vec![Point3::new(u_gap, 0.0, 0.0), Point3::new(u_gap, v_gap, 0.0)],
        ];
        let weights = weight.map(|weight| vec![vec![weight; 2]; 3]);
        let nurbs = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 2.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(rows, weights),
            false,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_type_128_properties(name, nurbs, resolution, expected, Type128ReadBack::Clean);
    }
}

/// The `u` boundaries differ by a cubic whose Bezier controls are
/// `[0, 1, -1, 0]`: they meet at both ends and at the middle of the `v` range,
/// and part by more than the Global minimum resolution elsewhere. `PROP1`
/// follows the reader's rule, which compares the boundary controls, and
/// states the surface open in `u`.
#[test]
fn a_type_128_boundary_that_meets_only_at_samples_is_stated_open() {
    let resolution = 0.01;
    let row = |x: f64, offsets: [f64; 4]| {
        [0.0, 1.0, 2.0, 3.0]
            .into_iter()
            .zip(offsets)
            .map(|(y, z)| Point3::new(x, y, z))
            .collect::<Vec<_>>()
    };
    let rows = vec![
        row(0.0, [0.0; 4]),
        row(1.0, [0.0; 4]),
        row(0.0, [0.0, 1.0, -1.0, 0.0]),
    ];
    let nurbs = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 2.0], false),
        NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(rows, None),
        false,
    )
    .expect("a valid surface");
    assert_type_128_properties(
        "cubic-gap",
        nurbs,
        resolution,
        [0, 0, 1],
        Type128ReadBack::Clean,
    );
}

/// The `u` boundaries carry a control point near the largest finite value,
/// with a weight that differs from the others. The reader's rule compares the
/// boundaries with normalized weights and decides; `PROP1` follows it, also
/// where the `u` axis is periodic and the boundaries part.
#[test]
fn a_type_128_closure_with_a_far_weighted_pole_follows_the_reader() {
    let resolution = 0.01;
    let far = 1.5e308;
    let row = |x: f64, last: f64| {
        (0..9u32)
            .map(|index| {
                let y = f64::from(index);
                if index == 2 {
                    Point3::new(x, far, 0.0)
                } else {
                    Point3::new(x, y, if index == 8 { last } else { 0.0 })
                }
            })
            .collect::<Vec<_>>()
    };
    let v_knots = vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 8.0];
    let weights = || {
        let mut lane = vec![1.0; 9];
        lane[2] = 2.0;
        Some(vec![lane; 3])
    };
    let cases = [
        ("closed", false, 0.0, [1, 0, 0]),
        ("open", false, 1.0, [0, 0, 0]),
        ("periodic-open", true, 1.0, [0, 0, 0]),
    ];
    for (name, periodic, gap, expected) in cases {
        let rows = vec![row(0.0, 0.0), row(1.0, 0.0), row(0.0, gap)];
        let nurbs = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 2.0], periodic),
            NurbsSurfaceAxis::new(1, v_knots.clone(), false),
            NurbsSurfaceLanes::new(rows, weights()),
            false,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_type_128_properties(name, nurbs, resolution, expected, Type128ReadBack::Agrees);
    }
}

/// A boundary control whose coordinate underflows to zero when scaled by its
/// normalized weight leaves the reader's rule without a decision. `PROP1`
/// then states whether the boundaries meet at three samples within the Global
/// minimum resolution, also where the `u` axis is periodic, and the writer and
/// the reader report the claims.
#[test]
fn a_type_128_closure_the_reader_cannot_decide_follows_the_samples() {
    let resolution = 0.01;
    let row = |x: f64, gap: f64| vec![Point3::new(x, 0.0, 0.0), Point3::new(x, 1.0, gap)];
    let cases = [
        ("meets-at-samples", false, 0.0, [1, 0, 0]),
        ("meets-within-resolution", false, 0.005, [1, 0, 0]),
        ("parted", false, 1.0, [0, 0, 0]),
        ("periodic-parted", true, 1.0, [0, 0, 0]),
    ];
    for (name, periodic, gap, expected) in cases {
        let rows = vec![row(1.0e-30, 0.0), row(1.0, 0.0), row(1.0e-30, gap)];
        let weights = vec![vec![1.0e-300, 1.0], vec![1.0; 2], vec![1.0e-300, 1.0]];
        let nurbs = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 2.0], periodic),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(rows, Some(weights)),
            false,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_type_128_properties(
            name,
            nurbs,
            resolution,
            expected,
            Type128ReadBack::Unchecked(&["U-closed flag", "from three boundary samples"]),
        );
    }
}

/// Where the boundary controls do not decide a Type 128 closure flag, the
/// flag follows the three boundary samples where they decide it, and the
/// periodic flag of that direction otherwise.
#[test]
fn an_undecided_type_128_closure_follows_its_samples_then_its_period() {
    use crate::loss::IgesLossCode::{WriterSplineClaimAssumed, WriterSplineClaimSampled};
    use cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::{U, V};
    let row = |x: f64| vec![Point3::new(x, 0.0, 0.0), Point3::new(x, 1.0, 0.0)];
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 2.0], true),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(vec![row(0.0), row(1.0), row(0.0)], None),
        false,
    )
    .expect("a valid surface");
    for (sampled, axis, closed, code) in [
        (Some(true), V, true, WriterSplineClaimSampled),
        (Some(false), U, false, WriterSplineClaimSampled),
        (None, U, true, WriterSplineClaimAssumed),
        (None, V, false, WriterSplineClaimAssumed),
    ] {
        let (stated, charged, _) = crate::writer::undecided_closure(sampled, &surface, axis);
        assert_eq!(
            (stated, charged.kind()),
            (closed, code.kind()),
            "{sampled:?} {axis:?}"
        );
    }
}

/// The boundary samples of a Type 128 closure flag part where the distance
/// between their points exceeds the Global minimum resolution, also where
/// each coordinate differs by less.
#[test]
fn type_128_boundary_samples_compare_by_distance() {
    let resolution = 0.01;
    for (offset, meets) in [
        (Point3::new(0.005, 0.005, 0.0), true),
        (Point3::new(0.007, 0.007, 0.007), false),
    ] {
        let row = |delta: Point3| {
            vec![
                Point3::new(delta.x, delta.y, delta.z),
                Point3::new(delta.x, 1.0 + delta.y, delta.z),
            ]
        };
        let surface = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 2.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceLanes::new(
                vec![
                    row(Point3::new(0.0, 0.0, 0.0)),
                    row(Point3::new(1.0, 0.0, 1.0)),
                    row(offset),
                ],
                None,
            ),
            false,
        )
        .expect("a valid surface");
        assert_eq!(
            crate::writer::nurbs_surface_boundaries_meet_at_samples(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &surface,
                cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis::U,
                [0.0, 2.0],
                [0.0, 1.0],
                resolution,
            )
            .expect("sampled"),
            Some(meets),
            "{offset:?}"
        );
    }
}

fn surface_entity(body: &str, surface: Option<NurbsSurface>) -> crate::writer::Entity {
    crate::writer::Entity {
        type_code: 128,
        form: 0,
        label: "NURBSSRF",
        status: crate::writer::EntityStatus::Independent,
        parameter_body: body.as_bytes().to_vec(),
        transform: None,
        restates: Vec::new(),
        spline_claims: surface.map(|surface| crate::writer::SplineClaims::Surface {
            surface,
            ranges: [[0.0, 2.0], [0.0, 1.0]],
        }),
    }
}

#[test]
fn an_unstated_type_128_claim_is_refused() {
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 2.0, 2.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 1.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("a valid surface");
    for (name, entity) in [
        (
            "missing claim",
            surface_entity("2,1,1,1,@CLOSED-U@,0,1,0,0;", Some(surface.clone())),
        ),
        (
            "repeated claim",
            surface_entity(
                "2,1,1,1,@CLOSED-U@,@CLOSED-U@,@CLOSED-V@,0,0;",
                Some(surface),
            ),
        ),
        (
            "claim without values",
            surface_entity("2,1,1,1,@CLOSED-U@,@CLOSED-V@,1,0,0;", None),
        ),
    ] {
        let mut entities = [entity];
        assert!(
            matches!(
                crate::writer::state_spline_claims(
                    &cadmpeg_core::decode::test_support::service_decode_context(),
                    &mut entities,
                    cadmpeg_ir::units::COINCIDENCE_TOLERANCE,
                    &mut Vec::new(),
                ),
                Err(cadmpeg_core::CodecError::Malformed(_))
            ),
            "{name}"
        );
    }
}

#[test]
fn encode_nurbs_declares_actual_planarity_and_closedness() {
    let cases = [
        (
            "planar-open",
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 2.0, 2.0],
                vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(2.0, 0.0, 0.0),
                ],
                None,
                false,
            )
            .expect("valid planar-open NURBS"),
            [0, 0, 1, 0],
        ),
        (
            "unique-planar-open",
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 2.0, 2.0],
                vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(1.0, 1.0, 0.0),
                ],
                None,
                false,
            )
            .expect("valid unique-planar-open NURBS"),
            [1, 0, 1, 0],
        ),
        (
            "nonplanar-open",
            NurbsCurve::from_lanes(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0],
                vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 0.0, 1.0),
                    Point3::new(2.0, 1.0, 0.0),
                    Point3::new(3.0, 0.0, 0.0),
                ],
                None,
                false,
            )
            .expect("valid nonplanar-open NURBS"),
            [0, 0, 1, 0],
        ),
        (
            "closed-planar",
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 2.0, 2.0],
                vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(0.0, 0.0, 0.0),
                ],
                None,
                false,
            )
            .expect("valid closed-planar NURBS"),
            [0, 1, 1, 0],
        ),
        (
            "planar-within-resolution",
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0],
                vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(1.0, 1.0, 0.0),
                    Point3::new(2.0, 1.0, 0.001),
                ],
                None,
                false,
            )
            .expect("valid planar-within-resolution NURBS"),
            [1, 0, 1, 0],
        ),
        (
            "closed-within-resolution",
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0],
                vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(1.0, 1.0, 0.0),
                    Point3::new(0.001, 0.0, 0.0),
                ],
                None,
                false,
            )
            .expect("valid closed-within-resolution NURBS"),
            [1, 1, 1, 0],
        ),
        (
            "equal-weight-rational",
            NurbsCurve::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
                Some(vec![2.0, 2.0]),
                false,
            )
            .expect("valid equal-weight rational NURBS"),
            [0, 0, 1, 0],
        ),
    ];
    for (name, nurbs, expected) in cases {
        let mut ir = CadIr::empty();
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: CurveId::mint(format!("test:model:curve#{name}")).expect("identity grammar"),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
            source_object: None,
        });
        let plan =
            plan_at(IgesVersion::V5_3, &ir, None).unwrap_or_else(|error| panic!("{name}: {error}"));
        let mut written = Vec::new();
        plan.write_to(&mut written)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let decoded = IgesCodec
            .decode(&mut Cursor::new(written), &DecodeOptions::default())
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let entity = decoded.ir().native.namespace_any("iges").unwrap().arenas()["entities"]
            .iter()
            .find(|record| {
                record.field("entity_type").and_then(|value| value.as_i64()) == Some(126)
            })
            .unwrap_or_else(|| panic!("{name}: missing Type 126 entity"));
        let parameters = crate::test_support::native_parameters(&decoded, entity);
        let parameters = parameters.as_array().unwrap();
        for (index, expected_value) in expected.into_iter().enumerate() {
            assert_eq!(
                parameters[index + 3]["value"]["value"].as_i64(),
                Some(i64::from(expected_value)),
                "{name}: Type 126 property {}",
                index + 1
            );
        }
        if expected[0] == 1 {
            let normal = parameters
                .get(parameters.len().saturating_sub(3)..)
                .unwrap_or_default()
                .iter()
                .map(|parameter| parameter["value"]["value"].as_f64())
                .collect::<Option<Vec<_>>>()
                .unwrap_or_else(|| panic!("{name}: missing Type 126 plane normal"));
            // Points off the plane by the resolution can tilt its normal by
            // that part of the extent of the curve, which is 1.
            assert!(
                normal
                    .iter()
                    .zip([0.0, 0.0, 1.0])
                    .all(|(stated, axis)| (stated - axis).abs() <= 1.0e-3),
                "{name}: Type 126 plane normal {normal:?}"
            );
        } else {
            let normal = parameters
                .get(parameters.len().saturating_sub(3)..)
                .unwrap_or_default()
                .iter()
                .map(|parameter| parameter["value"]["value"].as_f64())
                .collect::<Option<Vec<_>>>()
                .unwrap_or_else(|| panic!("{name}: missing Type 126 ignored normal fields"));
            assert_eq!(
                normal,
                vec![0.0, 0.0, 0.0],
                "{name}: Type 126 ignored normal"
            );
        }
        assert!(
            decoded.report().losses.is_empty(),
            "{name}: {:?}",
            decoded.report().losses
        );
    }
}

/// The names of the faces of `ir`, sorted.
fn face_names(ir: &CadIr) -> Vec<String> {
    let mut names = ir
        .geometry
        .faces
        .iter()
        .filter_map(|face| face.name.clone())
        .collect::<Vec<_>>();
    names.sort();
    names
}

#[test]
fn synthesized_solid_round_trips_a_face_name() {
    let mut ir = void_solid();
    ir.geometry.faces[0].name = Some("BORE FACE".into());
    let generated = synthesized(&ir);
    assert!(!generated.losses.iter().any(|loss| {
        loss.code == crate::loss::IgesLossCode::WriterFaceNameNotRepresented.kind()
    }));
    let round_trip = decode(generated.bytes);
    assert_eq!(face_names(round_trip.ir()), ["BORE FACE"]);
}

#[test]
fn a_face_name_that_no_name_property_encodes_is_charged() {
    let mut ir = void_solid();
    ir.geometry.faces[0].name = Some("TAB\tFACE".into());
    let face = ir.geometry.faces[0].id.as_str().to_owned();
    let generated = synthesized(&ir);
    let charged = generated
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::IgesLossCode::WriterFaceNameNotRepresented.kind())
        .map(|loss| loss.message.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        charged,
        [format!(
            "IGES face name \"TAB\\tFACE\" cannot be encoded as a Type 406 Form 15 name: {face}"
        )]
    );
    let round_trip = decode(generated.bytes);
    assert!(face_names(round_trip.ir()).is_empty());
}

/// The distinct Type 510 labels, sorted, and the face names that a write of
/// the void solid whose first face is named `name` reads back with. An
/// unnamed face takes the label `FACE`.
fn written_face(name: &str) -> (Vec<String>, Vec<String>) {
    let mut ir = void_solid();
    ir.geometry.faces[0].name = Some(name.into());
    let round_trip = reread(&ir, IgesVersion::V5_3);
    let mut labels = entity_labels(round_trip.ir(), 510);
    labels.sort();
    labels.dedup();
    (labels, face_names(round_trip.ir()))
}

#[test]
fn a_short_face_name_is_also_the_face_label() {
    assert_eq!(
        written_face("SHORT"),
        (
            vec!["FACE".to_owned(), "SHORT".to_owned()],
            vec!["SHORT".to_owned()]
        )
    );
}

#[test]
fn a_face_name_longer_than_a_label_writes_no_label() {
    assert_eq!(
        written_face("NINE CHAR"),
        (vec!["FACE".to_owned()], vec!["NINE CHAR".to_owned()])
    );
}

#[test]
fn a_face_name_with_a_leading_space_writes_no_label() {
    assert_eq!(
        written_face(" LEAD"),
        (vec!["FACE".to_owned()], vec![" LEAD".to_owned()])
    );
}
