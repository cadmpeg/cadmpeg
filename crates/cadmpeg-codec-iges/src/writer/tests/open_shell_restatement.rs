// SPDX-License-Identifier: Apache-2.0
//! An open shell written for an IGES version that defines none, and an
//! analytic face written outside a B-rep.

use super::body_placement::{shared_cubes, TOPOLOGY_KINDS};
use super::face_coedges;
use super::pcurve_samples;
use super::written;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{LoopId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{
    BodyKind, FaceLoops, Loop, LoopBoundary, LoopRing, ParameterInterval, PcurveUse,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::appearance::shown_color;
use cadmpeg_test_support::losses::charged_kind;
use cadmpeg_test_support::solids::{CYLINDER_HEIGHT, CYLINDER_RADIUS};
use std::f64::consts::FRAC_1_SQRT_2;
use std::f64::consts::TAU;

use crate::loss::IgesLossCode;
use crate::test_support::decoded_with;
use crate::test_support::test_closed_cylinder::solid_cylinder;
use crate::IgesVersion;

#[track_caller]
fn written_stretched(mut ir: CadIr, version: IgesVersion) -> (Vec<LossNote>, Vec<u8>) {
    ir.geometry.bodies[0].transform = Transform::affine([
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    written(&ir, version)
}

fn keyed(id: &str, key: &str) -> bool {
    id.ends_with(&format!("#{key}"))
}

fn open_sheet() -> CadIr {
    let mut ir = solid_cylinder();
    let geometry = &mut ir.geometry;
    geometry
        .faces
        .retain(|face| !keyed(face.id.as_str(), "bottom"));
    geometry
        .loops
        .retain(|loop_| !keyed(loop_.id.as_str(), "bottom"));
    geometry
        .coedges
        .retain(|coedge| !keyed(coedge.id.as_str(), "bottom"));
    geometry
        .surfaces
        .retain(|surface| !keyed(surface.id.as_str(), "bottom"));
    geometry.bodies[0].kind = BodyKind::Sheet;
    let side_bottom = geometry
        .coedges
        .iter_mut()
        .find(|coedge| keyed(coedge.id.as_str(), "side-bottom"))
        .expect("the side coedge");
    side_bottom.radial_next = side_bottom.id.clone();
    ir.finalize();
    ir
}

fn open_cylinder(side_curves: [(&str, [f64; 2], [f64; 2], f64); 4]) -> CadIr {
    let mut ir = open_sheet();
    let geometry = &mut ir.geometry;
    for (key, origin, direction, length) in side_curves {
        let id = format!("test:model:pcurve#{key}");
        geometry.pcurves.push(Pcurve {
            id: id.as_str().try_into().expect("valid identity"),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(
                    Point2::new(origin[0], origin[1]),
                    Point2::new(direction[0], direction[1]),
                )
                .expect("a unit direction"),
            ),
            metadata: PcurveMetadata::general(None, FiniteVector::new([0.0, length]), None),
        });
        geometry
            .coedges
            .iter_mut()
            .find(|coedge| keyed(coedge.id.as_str(), key))
            .expect("the side coedge")
            .pcurves = vec![PcurveUse {
            pcurve: id.as_str().try_into().expect("valid identity"),
            isoparametric: Some(true),
            parameter_range: None,
        }];
    }
    ir.finalize();
    ir
}

fn isoparametric_side() -> [(&'static str, [f64; 2], [f64; 2], f64); 4] {
    let h = CYLINDER_HEIGHT;
    [
        ("side-bottom", [0.0, 0.0], [1.0, 0.0], TAU),
        ("side-seam-up", [TAU, 0.0], [0.0, 1.0], h),
        ("side-top", [TAU, h], [-1.0, 0.0], TAU),
        ("side-seam-down", [0.0, h], [0.0, -1.0], h),
    ]
}

#[test]
fn an_open_shell_before_5_3_writes_each_face_as_its_own_trimmed_surface() {
    let ir = open_cylinder(isoparametric_side());
    let body = ir.geometry.bodies[0].id.to_string();
    for version in [IgesVersion::V5_0, IgesVersion::V5_1] {
        let (losses, bytes) = written(&ir, version);
        assert!(
            charged_kind(&losses, &IgesLossCode::WriterFaceOmitted.kind()).is_empty(),
            "{losses:#?}"
        );
        let unjoined = charged_kind(&losses, &IgesLossCode::WriterOpenShellUnjoined.kind());
        assert_eq!(unjoined.len(), 1, "{losses:#?}");
        assert!(unjoined[0].contains(&body), "{unjoined:?}");
        let trimmed_surfaces = String::from_utf8(bytes.clone())
            .expect("an ASCII file")
            .lines()
            .filter(|line| line.starts_with("144,"))
            .count();
        assert_eq!(trimmed_surfaces, 2);
        let read = decoded_with(&bytes, &[]);
        assert_eq!(read.geometry.faces.len(), 2);
        assert_eq!(read.geometry.bodies.len(), 1);
    }
}

/// Before IGES 5.3 each face of an open sheet is written as a trimmed
/// surface of its own, whose one Directory colour field states the face
/// colour. A body colour that differs from the face colours is charged once
/// unless an uncharged binding of the whole body carries that colour; a
/// binding charged for its precedence leaves the body colour charged.
#[test]
fn a_body_colour_is_charged_unless_an_uncharged_binding_carries_it() {
    let mut ir = open_cylinder(isoparametric_side());
    let red = cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0);
    let blue = cadmpeg_ir::topology::Color::new(0.0, 0.0, 1.0, 1.0);
    ir.geometry.bodies[0].color = red;
    for face in &mut ir.geometry.faces {
        face.color = blue;
    }
    let body = ir.geometry.bodies[0].id.clone();
    let (losses, _) = written(&ir, IgesVersion::V5_0);
    let charges = charged_kind(&losses, &IgesLossCode::WriterBodyColorNotRepresented.kind());
    assert_eq!(charges.len(), 1, "{losses:#?}");
    assert!(
        charges[0].contains(body.as_str())
            && ir
                .geometry
                .faces
                .iter()
                .all(|face| charges[0].contains(face.id.as_str())),
        "{charges:#?}"
    );
    let binding = bind_the_body(&mut ir, red, None);
    let (losses, _) = written(&ir, IgesVersion::V5_0);
    assert!(
        charged_kind(&losses, &IgesLossCode::WriterBodyColorNotRepresented.kind()).is_empty(),
        "{losses:#?}"
    );
    assert!(
        charged_kind(
            &losses,
            &IgesLossCode::WriterAppearanceNotRepresented.kind()
        )
        .iter()
        .any(|loss| loss.contains(binding.as_str())),
        "{losses:#?}"
    );

    ir.model.appearance_bindings[0].precedence =
        Some(cadmpeg_ir::appearance::AppearancePrecedence::Outer);
    let (losses, _) = written(&ir, IgesVersion::V5_0);
    let charges = charged_kind(&losses, &IgesLossCode::WriterBodyColorNotRepresented.kind());
    assert_eq!(charges.len(), 1, "{losses:#?}");
    assert!(charges[0].contains(body.as_str()), "{charges:#?}");
    assert!(
        charged_kind(
            &losses,
            &IgesLossCode::WriterAppearanceNotRepresented.kind()
        )
        .iter()
        .any(|loss| loss.contains("precedence") && loss.contains(binding.as_str())),
        "{losses:#?}"
    );
}

#[test]
fn a_binding_alone_colours_and_blanks_its_body() {
    let mut ir = open_cylinder(isoparametric_side());
    let red = cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0);
    ir.geometry.bodies[0].color = None;
    ir.geometry.bodies[0].visible = None;
    let binding = bind_the_body(&mut ir, red, Some(false));
    let (losses, bytes) = written(&ir, IgesVersion::V5_3);
    assert!(
        charged_kind(
            &losses,
            &IgesLossCode::WriterAppearanceNotRepresented.kind()
        )
        .iter()
        .all(|loss| !loss.contains(binding.as_str())),
        "{losses:#?}"
    );
    let read = decoded_with(&bytes, &[]);
    let display = cadmpeg_ir::display::DisplayIndex::of(&read);
    assert_eq!(display.color(&read.geometry.bodies[0].id), red);
    assert!(!display.is_shown(&read.geometry.bodies[0].id));
}

/// Before IGES 5.3 each face of an open sheet is written as a trimmed
/// surface of its own, and each carries the body. A body name that a Type 406
/// Form 15 cannot state and a body opacity that a Directory colour cannot
/// state are each one fact of the body, charged once.
#[test]
fn a_body_name_and_opacity_that_unjoined_faces_carry_are_charged_once() {
    let mut ir = open_cylinder(isoparametric_side());
    ir.geometry.bodies[0].name = Some("Caf\u{e9}".to_owned());
    ir.geometry.bodies[0].color = cadmpeg_ir::topology::Color::new(0.2, 0.4, 0.6, 0.5);
    let body = ir.geometry.bodies[0].id.clone();
    let (losses, _) = written(&ir, IgesVersion::V5_0);
    for code in [
        IgesLossCode::WriterBodyNameNotRepresented,
        IgesLossCode::WriterBodyOpacityNotRepresented,
    ] {
        let charges = charged_kind(&losses, &code.kind());
        assert_eq!(charges.len(), 1, "{code:?} {losses:#?}");
        assert!(charges[0].contains(body.as_str()), "{charges:#?}");
    }
}

#[test]
fn a_translucent_appearance_is_charged_for_opacity_and_name() {
    let mut ir = open_cylinder(isoparametric_side());
    let translucent = cadmpeg_ir::topology::Color::new(0.2, 0.4, 0.6, 0.5);
    ir.geometry.bodies[0].color = translucent;
    let binding = bind_the_body(&mut ir, translucent, None);
    let (losses, bytes) = written(&ir, IgesVersion::V5_3);
    let charges = charged_kind(
        &losses,
        &IgesLossCode::WriterAppearanceNotRepresented.kind(),
    );
    assert_eq!(charges.len(), 1, "{losses:#?}");
    assert!(
        charges[0].contains("opacity")
            && charges[0].contains("test:model:appearance#red")
            && !charges[0].contains(binding.as_str()),
        "{charges:#?}"
    );
    let read = decoded_with(&bytes, &[]);
    assert_eq!(
        shown_color(&read, &read.geometry.bodies[0].id),
        cadmpeg_ir::topology::Color::new(0.2, 0.4, 0.6, 1.0)
    );

    ir.model.appearances[0].name = Some("Caf\u{e9}".to_owned());
    let (losses, _) = written(&ir, IgesVersion::V5_3);
    let charges = charged_kind(
        &losses,
        &IgesLossCode::WriterAppearanceNotRepresented.kind(),
    );
    assert_eq!(charges.len(), 1, "{losses:#?}");
    assert!(
        charges[0].contains("opacity")
            && charges[0].contains("name")
            && charges[0].contains("test:model:appearance#red"),
        "{charges:#?}"
    );
}

/// Before IGES 5.3 each face of an open sheet is written as a trimmed
/// surface whose one Directory colour field states the face colour. Where
/// every face has the translucent colour of the body, the entities state
/// the red, green, and blue of the body colour and no opacity, so the body
/// opacity is charged once, by the body. Where a face has another colour,
/// the one charge of the body colour names that face and the opacity.
#[test]
fn a_body_opacity_that_face_colours_restate_is_charged_once() {
    let translucent = cadmpeg_ir::topology::Color::new(0.2, 0.4, 0.6, 0.5);
    let mut ir = open_cylinder(isoparametric_side());
    ir.geometry.bodies[0].color = translucent;
    for face in &mut ir.geometry.faces {
        face.color = translucent;
    }
    let body = ir.geometry.bodies[0].id.clone();
    let (losses, _) = written(&ir, IgesVersion::V5_0);
    let charges = charged_kind(
        &losses,
        &IgesLossCode::WriterBodyOpacityNotRepresented.kind(),
    );
    assert_eq!(charges.len(), 1, "{losses:#?}");
    assert!(charges[0].contains(body.as_str()), "{charges:#?}");
    assert!(
        charged_kind(&losses, &IgesLossCode::WriterBodyColorNotRepresented.kind()).is_empty(),
        "{losses:#?}"
    );

    ir.geometry.faces[0].color = cadmpeg_ir::topology::Color::new(0.9, 0.1, 0.1, 1.0);
    let face = ir.geometry.faces[0].id.clone();
    let (losses, _) = written(&ir, IgesVersion::V5_0);
    assert!(
        charged_kind(
            &losses,
            &IgesLossCode::WriterBodyOpacityNotRepresented.kind()
        )
        .is_empty(),
        "{losses:#?}"
    );
    let charges = charged_kind(&losses, &IgesLossCode::WriterBodyColorNotRepresented.kind());
    assert_eq!(charges.len(), 1, "{losses:#?}");
    assert!(
        charges[0].contains(body.as_str())
            && charges[0].contains(face.as_str())
            && charges[0].contains("opacity")
            && charges[0].contains("0.5"),
        "{charges:#?}"
    );
}

#[test]
fn a_body_named_like_a_split_piece_carries_its_own_binding() {
    let mut ir = open_cylinder(isoparametric_side());
    let red = cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0);
    let source = ir.geometry.bodies[0].id.clone();
    let body =
        cadmpeg_ir::ids::BodyId::try_from(format!("{source}:unjoined.1")).expect("a body id");
    for region in &mut ir.geometry.regions {
        if region.body == source {
            region.body = body.clone();
        }
    }
    ir.geometry.bodies[0].id = body;
    ir.geometry.bodies[0].color = red;
    ir.finalize();
    let binding = bind_the_body(&mut ir, red, None);
    let (losses, _) = written(&ir, IgesVersion::V5_3);
    assert!(
        charged_kind(
            &losses,
            &IgesLossCode::WriterAppearanceNotRepresented.kind()
        )
        .iter()
        .all(|loss| !loss.contains(binding.as_str())),
        "{losses:#?}"
    );
}

fn bind_the_body(
    ir: &mut CadIr,
    color: Option<cadmpeg_ir::topology::Color>,
    visible: Option<bool>,
) -> cadmpeg_ir::ids::AppearanceBindingId {
    let appearance =
        cadmpeg_ir::ids::AppearanceId::try_from("test:model:appearance#red".to_owned())
            .expect("an appearance id");
    let binding = cadmpeg_ir::ids::AppearanceBindingId::try_from(
        "test:model:appearance-binding#body".to_owned(),
    )
    .expect("a binding id");
    ir.model
        .appearances
        .push(cadmpeg_ir::appearance::Appearance {
            id: appearance.clone(),
            name: None,
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: color,
            properties: std::collections::BTreeMap::new(),
            textures: Vec::new(),
        });
    ir.model
        .appearance_bindings
        .push(cadmpeg_ir::appearance::AppearanceBinding {
            id: binding.clone(),
            target: cadmpeg_ir::appearance::AppearanceTarget::Body(
                ir.geometry.bodies[0].id.clone(),
            )
            .into(),
            appearance,
            precedence: None,
            source_entity_id: None,
            visible,
            channels: std::collections::BTreeMap::new(),
            native_ref: None,
        });
    binding
}

#[test]
fn an_open_shell_at_5_3_keeps_its_joined_edges() {
    let (losses, bytes) = written(&open_cylinder(isoparametric_side()), IgesVersion::V5_3);
    assert!(charged_kind(&losses, &IgesLossCode::WriterOpenShellUnjoined.kind()).is_empty());
    assert!(
        charged_kind(&losses, &IgesLossCode::WriterFaceOmitted.kind()).is_empty(),
        "{losses:#?}"
    );
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.faces.len(), 2);
    assert_eq!(read.geometry.bodies.len(), 1);
}

fn curved_boundary_points(read: &CadIr) -> Vec<Point3> {
    let geometry = &read.geometry;
    let (face, surface) = geometry
        .faces
        .iter()
        .find_map(|face| {
            let surface = geometry
                .surfaces
                .iter()
                .find(|surface| surface.id == face.surface)?;
            match &surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => None,
                SurfaceGeometry::Solved(solved) => Some((face, solved)),
                SurfaceGeometry::Procedural { cache, .. } => {
                    cache.as_ref().map(|cache| (face, cache))
                }
            }
        })
        .expect("a face reads back on a solved curved support");
    let points = pcurve_samples(read, surface, &face_coedges(read, face), 8).0;
    assert!(
        !points.is_empty(),
        "the curved face boundary carries parameter curves"
    );
    points
}

fn assert_on_side(points: &[Point3], x_scale: f64) {
    for point in points {
        assert!(
            ((point.x / x_scale).hypot(point.y) - CYLINDER_RADIUS).abs() <= 1.0e-9,
            "{point:?} lies off the side surface"
        );
        assert!(
            (-1.0e-9..=CYLINDER_HEIGHT + 1.0e-9).contains(&point.z),
            "{point:?} lies outside the side face"
        );
    }
}

#[test]
fn an_analytic_face_outside_a_brep_writes_an_exact_rational_support() {
    let (losses, bytes) = written(&open_cylinder(isoparametric_side()), IgesVersion::V5_1);
    assert!(
        charged_kind(&losses, &IgesLossCode::WriterFaceOmitted.kind()).is_empty(),
        "{losses:#?}"
    );
    let text = std::str::from_utf8(&bytes).expect("IGES Fixed ASCII is UTF-8");
    assert!(
        text.lines()
            .any(|card| card.as_bytes().get(72) == Some(&b'D') && card[..8].trim() == "128"),
        "the side support is written as a Type 128"
    );
    assert_on_side(&curved_boundary_points(&decoded_with(&bytes, &[])), 1.0);
}

#[test]
fn a_cylinder_face_without_parameter_curves_writes_computed_ones() {
    let (losses, bytes) = written(&open_sheet(), IgesVersion::V5_1);
    assert!(
        charged_kind(&losses, &IgesLossCode::WriterFaceOmitted.kind()).is_empty(),
        "{losses:#?}"
    );
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.faces.len(), 2);
    let points = curved_boundary_points(&read);
    assert_on_side(&points, 1.0);
    for height in [0.0, CYLINDER_HEIGHT] {
        assert!(
            points
                .iter()
                .any(|point| (point.z - height).abs() <= 1.0e-9),
            "no boundary point lies on the circle at height {height}"
        );
    }
}

#[test]
fn a_cylinder_under_a_non_uniform_scale_writes_an_elliptic_rational_support() {
    let (losses, bytes) = written_stretched(open_cylinder(isoparametric_side()), IgesVersion::V5_1);
    assert!(
        charged_kind(&losses, &IgesLossCode::WriterFaceOmitted.kind()).is_empty(),
        "{losses:#?}"
    );
    assert!(
        charged_kind(&losses, &IgesLossCode::WriterBodyOmitted.kind()).is_empty(),
        "{losses:#?}"
    );
    let read = decoded_with(&bytes, &[]);
    assert!(read
        .geometry
        .bodies
        .iter()
        .all(|body| body.transform.is_none()));
    assert_on_side(&curved_boundary_points(&read), 2.0);
}

#[test]
fn a_solid_cylinder_under_a_non_uniform_scale_writes_an_elliptic_rational_support() {
    let (losses, bytes) = written_stretched(solid_cylinder(), IgesVersion::V5_3);
    assert!(
        charged_kind(&losses, &IgesLossCode::WriterBodyOmitted.kind()).is_empty(),
        "{losses:#?}"
    );
    assert!(
        charged_kind(&losses, &IgesLossCode::WriterFaceOmitted.kind()).is_empty(),
        "{losses:#?}"
    );
    let read = &decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.faces.len(), 3, "{losses:#?}");
    assert!(read
        .geometry
        .bodies
        .iter()
        .all(|body| body.transform.is_none()));
    assert_on_side(&curved_boundary_points(read), 2.0);
}

fn seamless_cylinder() -> CadIr {
    let mut ir = solid_cylinder();
    let geometry = &mut ir.geometry;
    geometry
        .coedges
        .retain(|coedge| !coedge.id.as_str().contains("#side-seam"));
    geometry
        .edges
        .retain(|edge| !keyed(edge.id.as_str(), "seam"));
    geometry
        .curves
        .retain(|curve| !keyed(curve.id.as_str(), "seam"));
    geometry
        .loops
        .retain(|loop_| !keyed(loop_.id.as_str(), "side"));
    let mut side_loops = Vec::new();
    for key in ["side-bottom", "side-top"] {
        let loop_id: LoopId = format!("test:model:loop#{key}")
            .try_into()
            .expect("valid identity");
        let coedge = geometry
            .coedges
            .iter_mut()
            .find(|coedge| keyed(coedge.id.as_str(), key))
            .expect("the side coedge");
        coedge.owner_loop = loop_id.clone();
        geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: "test:model:face#side".try_into().expect("valid identity"),
            boundary: LoopBoundary::Ring(
                LoopRing::new(vec![coedge.id.clone()], Vec::new()).expect("a ring"),
            ),
        });
        side_loops.push(loop_id);
    }
    geometry
        .faces
        .iter_mut()
        .find(|face| keyed(face.id.as_str(), "side"))
        .expect("the side face")
        .loops = FaceLoops::Unspecified { loops: side_loops };
    ir.finalize();
    ir
}

#[test]
fn a_seamless_cylinder_band_under_a_non_uniform_scale_writes_its_full_turn_face() {
    let (losses, bytes) = written_stretched(seamless_cylinder(), IgesVersion::V5_3);
    for code in [
        IgesLossCode::WriterBodyOmitted,
        IgesLossCode::WriterFaceOmitted,
        IgesLossCode::WriterPcurveOmitted,
    ] {
        assert!(
            charged_kind(&losses, &code.kind()).is_empty(),
            "{losses:#?}"
        );
    }
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.faces.len(), 3);
    let points = curved_boundary_points(&read);
    assert_on_side(&points, 2.0);
    for height in [0.0, CYLINDER_HEIGHT] {
        assert!(
            points
                .iter()
                .any(|point| (point.z - height).abs() <= 1.0e-9),
            "no boundary point lies on the ellipse at height {height}"
        );
    }
}

#[test]
fn a_cylinder_face_with_a_slanted_parameter_curve_keeps_its_model_space_boundary() {
    let mut curves = isoparametric_side();
    curves[0].2 = [FRAC_1_SQRT_2, FRAC_1_SQRT_2];
    let (losses, bytes) = written(&open_cylinder(curves), IgesVersion::V5_1);
    assert!(
        charged_kind(&losses, &IgesLossCode::WriterFaceOmitted.kind()).is_empty(),
        "{losses:#?}"
    );
    let omitted = charged_kind(&losses, &IgesLossCode::WriterPcurveOmitted.kind());
    assert_eq!(omitted.len(), 4, "{losses:#?}");
    let read = decoded_with(&bytes, &["iges/topology.boundary-winding-unresolved"]);
    assert_eq!(read.geometry.faces.len(), 2);
    let side = read
        .geometry
        .faces
        .iter()
        .find(|face| {
            read.geometry.surfaces.iter().any(|surface| {
                surface.id == face.surface
                    && !matches!(
                        surface.geometry,
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
                    )
            })
        })
        .expect("the side face reads back on its curved support");
    let side_loops = side.loops.stated().collect::<Vec<_>>();
    assert!(read
        .geometry
        .coedges
        .iter()
        .filter(|coedge| side_loops.contains(&&coedge.owner_loop))
        .all(|coedge| coedge.pcurves.is_empty()));
}

fn assert_seam_keeps_both_curves(read: &CadIr) {
    assert!(
        read.geometry.loops.iter().any(|loop_| {
            let uses = loop_
                .coedges()
                .iter()
                .filter_map(|id| read.geometry.coedges.iter().find(|coedge| coedge.id == *id))
                .collect::<Vec<_>>();
            uses.iter().enumerate().any(|(index, first)| {
                !first.pcurves.is_empty()
                    && uses[index + 1..]
                        .iter()
                        .any(|second| first.edge == second.edge && !second.pcurves.is_empty())
            })
        }),
        "the seam keeps both parameter-curve uses"
    );
}

#[test]
fn seam_pcurves_without_an_interval_run_with_their_edge() {
    let [bottom, up, top, (down, ..)] = isoparametric_side();
    let mut ir = open_cylinder([
        bottom,
        up,
        top,
        (down, [0.0, 0.0], [0.0, 1.0], CYLINDER_HEIGHT),
    ]);
    for pcurve in &mut ir.geometry.pcurves {
        if pcurve.id.as_str().contains("side-seam") {
            pcurve.metadata = PcurveMetadata::default();
        }
    }
    let (losses, bytes) = written(&ir, IgesVersion::V5_3);
    for code in [
        IgesLossCode::WriterFaceOmitted,
        IgesLossCode::WriterPcurveOmitted,
    ] {
        assert!(
            charged_kind(&losses, &code.kind()).is_empty(),
            "{losses:#?}"
        );
    }
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.faces.len(), 2);
    assert_seam_keeps_both_curves(&read);
}

#[test]
fn inline_pcurves_with_use_intervals_preserve_a_seamed_cylinder() {
    use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
    use cadmpeg_ir::geometry::pcurve::PcurveInlineForm;
    use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;

    let mut ir = open_cylinder(isoparametric_side());
    let mut sources = Vec::new();
    for key in ["side-bottom", "side-seam-up", "side-seam-down"] {
        let coedge = ir
            .geometry
            .coedges
            .iter_mut()
            .find(|item| keyed(item.id.as_str(), key))
            .expect("coedge");
        let use_ = &mut coedge.pcurves[0];
        let pcurve = ir
            .geometry
            .pcurves
            .iter_mut()
            .find(|item| item.id == use_.pcurve)
            .expect("pcurve");
        let range = pcurve.parameter_range().expect("range").get();
        use_.parameter_range = Some(DirectedParameterRange::new(range).expect("use interval"));
        sources.push(pcurve.id.to_string());
        pcurve.metadata = PcurveMetadata::AsmInline {
            form: PcurveInlineForm::new(
                true,
                [true, false, true, false],
                FiniteVector::new([0.25, -0.5]).expect("offset"),
                FitTolerance::try_new(0.001).expect("tolerance"),
            ),
        };
    }
    let (losses, bytes) = written(&ir, IgesVersion::V5_3);
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.faces.len(), 2);
    assert_eq!(read.geometry.bodies.len(), 1);
    assert_seam_keeps_both_curves(&read);
    assert!(
        charged_kind(&losses, &IgesLossCode::WriterFaceOmitted.kind()).is_empty(),
        "{losses:#?}"
    );
    assert!(
        charged_kind(&losses, &IgesLossCode::WriterPcurveOmitted.kind()).is_empty(),
        "{losses:#?}"
    );
    let metadata = charged_kind(
        &losses,
        &IgesLossCode::WriterPcurveMetadataNotRepresented.kind(),
    );
    for source in &sources {
        assert!(
            metadata
                .iter()
                .any(|message| message.contains(source) && message.contains("native tail flags")),
            "{metadata:#?}"
        );
    }
    assert!(
        metadata
            .iter()
            .all(|message| !message.contains("iges:writer:pcurve#")),
        "{metadata:#?}"
    );
}

fn side_surface(ir: &mut CadIr) -> &mut Surface {
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|surface| {
            matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
            )
        })
        .expect("the side support")
}

#[test]
fn two_analytic_supports_keep_the_parameter_curves_they_share() {
    let mut ir = shared_cubes(
        open_cylinder(isoparametric_side()),
        None,
        None,
        &TOPOLOGY_KINDS,
    );
    let mut second = side_surface(&mut ir).clone();
    let first = second.id.clone();
    second.id = "test:model:surface#second-side"
        .try_into()
        .expect("valid identity");
    ir.geometry
        .faces
        .iter_mut()
        .rfind(|face| face.surface == first)
        .expect("the side face of the second body")
        .surface = second.id.clone();
    ir.geometry.surfaces.push(second);
    let (losses, bytes) = written(&ir, IgesVersion::V5_1);
    for code in [
        IgesLossCode::WriterFaceOmitted,
        IgesLossCode::WriterPcurveOmitted,
    ] {
        assert!(
            charged_kind(&losses, &code.kind()).is_empty(),
            "{losses:#?}"
        );
    }
    let read = decoded_with(&bytes, &[]);
    assert_eq!(read.geometry.faces.len(), 4);
    assert_on_side(&curved_boundary_points(&read), 1.0);
}

#[test]
fn a_parameter_curve_that_bounds_a_surface_outlives_the_uses_of_its_face() {
    test_ctx!(ctx);
    let mut curves = isoparametric_side();
    curves[0].2 = [FRAC_1_SQRT_2, FRAC_1_SQRT_2];
    let mut ir = open_cylinder(curves);
    for edge in ir
        .geometry
        .edges
        .iter_mut()
        .filter(|edge| edge.param_range().is_none())
    {
        edge.set_param_range(Some(
            ParameterInterval::new([0.0, TAU]).expect("one turn of the circle"),
        ));
    }
    let used = ir.geometry.pcurves[0].id.clone();
    let mut bounded = side_surface(&mut ir).clone();
    let support = std::mem::replace(
        &mut bounded.id,
        "test:model:surface#bounded"
            .try_into()
            .expect("valid identity"),
    );
    let owner = bounded.id.clone();
    let construction =
        ProceduralSurfaceId::mint("test:model:procedural_surface#bounded").expect("valid identity");
    bounded.geometry = SurfaceGeometry::Procedural {
        construction: construction.clone(),
        cache: None,
    };
    ir.geometry.surfaces.push(bounded);
    ir.geometry
        .add_procedural_surface(
            &owner,
            ProceduralSurface::new(
                construction,
                ProceduralSurfaceDefinition::CurveBounded {
                    support,
                    boundaries: Vec::new(),
                    boundary_pcurves: vec![used.clone()],
                    implicit_outer: false,
                },
                None,
            ),
        )
        .expect("the construction defines the surface");
    let (restated, losses, _) =
        crate::writer::rational_support::rational_analytic_supports(&ctx, &ir, |_| true)
            .map_err(|_| ())
            .expect("the support is restated");
    assert_eq!(
        charged_kind(&losses, &IgesLossCode::WriterPcurveOmitted.kind()).len(),
        3,
        "{losses:#?}"
    );
    let kept = restated
        .geometry
        .pcurves
        .iter()
        .map(|pcurve| &pcurve.id)
        .collect::<Vec<_>>();
    assert_eq!(kept, [&used]);
}
