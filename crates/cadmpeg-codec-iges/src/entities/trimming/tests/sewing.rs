// SPDX-License-Identifier: Apache-2.0
//! Synthetic Type 144 trimmed-surface relaxation and solid sewing tests.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::{BodyKind, Face, Sense};
use cadmpeg_ir::validate::validate_neutral_for_decode;
use cadmpeg_measure::value::Quantity;
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};

use crate::loss::IgesLossCode;
use crate::test_support::decode;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};

fn entity(
    entity_type: i64,
    form: i64,
    label: &str,
    status: &'static str,
    parameters: String,
) -> OwnedTestEntity {
    OwnedTestEntity::new(entity_type, form, label, status, parameters)
}

fn dir_seq(index: usize) -> usize {
    index * 2 + 1
}

#[derive(Clone, Copy)]
struct BoxFaceConfig {
    child_status: &'static str,
    pcurve_status: &'static str,
    use_126_curves: bool,
    pcurve_only: bool,
}

/// Appends one planar Type 128 face whose 4 corners are `[p00, p10, p11, p01]`,
/// trimmed by Type 144 -> Type 142 -> Type 102 (4 Type 110 lines) in 3D and 2D `[0,1]^2`.
fn push_planar_128_trimmed_face(
    entities: &mut Vec<OwnedTestEntity>,
    corners: [[f64; 3]; 4], // p00, p10, p11, p01
    cfg: BoxFaceConfig,
) {
    let [p00, p10, p11, p01] = corners;
    let BoxFaceConfig {
        child_status,
        pcurve_status,
        use_126_curves,
        pcurve_only,
    } = cfg;

    let surf_seq = dir_seq(entities.len());
    // Type 128 bilinear surface: K1=1, K2=1, M1=1, M2=1, PROP1=0, PROP2=0, PROP3=0, PROP4=0, PROP5=0
    // Knots u=[0,0,1,1], v=[0,0,1,1], weights=[1,1,1,1], poles (v runs outer, u runs inner: p00, p10, p01, p11)
    entities.push(entity(
        128,
        0,
        "SURF",
        "00010000",
        format!(
            "128,1,1,1,1,0,0,0,0,0,0.0,0.0,1.0,1.0,0.0,0.0,1.0,1.0,1.0,1.0,1.0,1.0,\
             {},{},{},{},{},{},{},{},{},{},{},{},0.0,1.0,0.0,1.0;",
            p00[0],
            p00[1],
            p00[2],
            p10[0],
            p10[1],
            p10[2],
            p01[0],
            p01[1],
            p01[2],
            p11[0],
            p11[1],
            p11[2],
        ),
    ));

    let push_curve = |entities: &mut Vec<OwnedTestEntity>,
                      a: [f64; 3],
                      b: [f64; 3],
                      status: &'static str,
                      as_126: bool|
     -> usize {
        let seq = dir_seq(entities.len());
        if as_126 {
            entities.push(entity(
                126,
                0,
                "C126",
                status,
                format!(
                    "126,1,1,0,0,1,0,0.0,0.0,1.0,1.0,1.0,1.0,{},{},{},{},{},{},0.0,1.0,0.0,0.0,1.0;",
                    a[0], a[1], a[2], b[0], b[1], b[2]
                ),
            ));
        } else {
            entities.push(entity(
                110,
                0,
                "L110",
                status,
                format!("110,{},{},{},{},{},{};", a[0], a[1], a[2], b[0], b[1], b[2]),
            ));
        }
        seq
    };

    // 2D parameter-space boundary [0,0]->[1,0]->[1,1]->[0,1]->[0,0]
    let u_pts = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    let mut p_children = Vec::with_capacity(4);
    for i in 0..4 {
        let child_flag = if pcurve_only {
            "00010500"
        } else {
            pcurve_status
        };
        p_children.push(push_curve(
            entities,
            u_pts[i],
            u_pts[(i + 1) % 4],
            child_flag,
            use_126_curves,
        ));
    }
    let p_comp_seq = dir_seq(entities.len());
    entities.push(entity(
        102,
        0,
        "PCMP",
        pcurve_status,
        format!(
            "102,4,{},{},{},{};",
            p_children[0], p_children[1], p_children[2], p_children[3]
        ),
    ));

    let m_comp_seq = if pcurve_only {
        0
    } else {
        let mut m_children = Vec::with_capacity(4);
        for i in 0..4 {
            m_children.push(push_curve(
                entities,
                corners[i],
                corners[(i + 1) % 4],
                child_status,
                use_126_curves,
            ));
        }
        let seq = dir_seq(entities.len());
        entities.push(entity(
            102,
            0,
            "MCMP",
            "00010000",
            format!(
                "102,4,{},{},{},{};",
                m_children[0], m_children[1], m_children[2], m_children[3]
            ),
        ));
        seq
    };

    let c_on_s_seq = dir_seq(entities.len());
    let pref = i32::from(pcurve_only);
    entities.push(entity(
        142,
        0,
        "CONS",
        "00010000",
        format!("142,0,{surf_seq},{p_comp_seq},{m_comp_seq},{pref};"),
    ));

    entities.push(entity(
        144,
        0,
        "FACE",
        "00000000",
        format!("144,{surf_seq},1,0,{c_on_s_seq};"),
    ));
}

#[derive(Clone, Copy)]
struct BoxTestSpec {
    origin: [f64; 3],
    size: [f64; 3],
    child_status: &'static str,
    pcurve_status: &'static str,
    use_126_curves: bool,
    pcurve_only_face_zero: bool,
    omit_top_face: bool,
}

fn push_box_144(entities: &mut Vec<OwnedTestEntity>, spec: BoxTestSpec) {
    let [x0, y0, z0] = spec.origin;
    let [dx, dy, dz] = spec.size;
    let child_status = spec.child_status;
    let pcurve_status = spec.pcurve_status;
    let use_126_curves = spec.use_126_curves;
    let pcurve_only_face_zero = spec.pcurve_only_face_zero;
    let omit_top_face = spec.omit_top_face;
    let x1 = x0 + dx;
    let y1 = y0 + dy;
    let z1 = z0 + dz;

    // Deliberately vary surface normals (some inward, some outward) to exercise BFS shell orientation.
    let face_corners: Vec<[[f64; 3]; 4]> = vec![
        // bottom (z = z0)
        [[x0, y0, z0], [x1, y0, z0], [x1, y1, z0], [x0, y1, z0]],
        // top (z = z1) - omit when testing open 5-face sheet
        [[x0, y0, z1], [x0, y1, z1], [x1, y1, z1], [x1, y0, z1]],
        // front (y = y0)
        [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
        // back (y = y1)
        [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
        // left (x = x0)
        [[x0, y0, z0], [x0, y1, z0], [x0, y1, z1], [x0, y0, z1]],
        // right (x = x1)
        [[x1, y0, z0], [x1, y0, z1], [x1, y1, z1], [x1, y1, z0]],
    ];

    for (idx, corners) in face_corners.into_iter().enumerate() {
        if omit_top_face && idx == 1 {
            continue;
        }
        push_planar_128_trimmed_face(
            entities,
            corners,
            BoxFaceConfig {
                child_status,
                pcurve_status,
                use_126_curves,
                pcurve_only: pcurve_only_face_zero && idx == 0,
            },
        );
    }
}

fn validate_and_measure_volumes(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<f64> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).expect("decode context");

    let validation = validate_neutral_for_decode(&ctx, result.ir()).expect("validate neutral IR");
    assert!(
        validation.is_ok(),
        "neutral validation findings: {:#?}",
        validation.findings
    );

    let report = Measurer::new(
        MeasureInput {
            ir: result.ir(),
            fidelity: None,
            geometry_transferred: true,
        },
        MeasureOptions::default(),
    )
    .measure(&ctx, &Selection::default())
    .expect("measure bodies");
    ctx.finish_session().expect("measure session");

    report
        .bodies()
        .iter()
        .map(|row| {
            let measured = row
                .volume()
                .as_ref()
                .and_then(Quantity::measured)
                .expect("measured volume");
            measured.value().value.get()
        })
        .collect()
}

#[test]
fn two_boxes_type_144_with_relaxed_flags_sew_into_two_solids() {
    let mut entities = Vec::new();
    // Common-producer relaxed flags: non-physically-dependent 102 children ("00000000")
    // and pcurves missing entity-use flag 05 ("00000000").
    push_box_144(
        &mut entities,
        BoxTestSpec {
            origin: [0.0, 0.0, 0.0],
            size: [10.0, 10.0, 10.0],
            child_status: "00000000",
            pcurve_status: "00000000",
            use_126_curves: false,
            pcurve_only_face_zero: false,
            omit_top_face: false,
        },
    );
    push_box_144(
        &mut entities,
        BoxTestSpec {
            origin: [20.0, 0.0, 0.0],
            size: [10.0, 10.0, 10.0],
            child_status: "00000000",
            pcurve_status: "00000000",
            use_126_curves: false,
            pcurve_only_face_zero: false,
            omit_top_face: false,
        },
    );

    let result = decode(owned_test_file(&entities));

    assert_eq!(result.ir().geometry.faces.len(), 12);
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert!(
        result
            .ir()
            .geometry
            .bodies
            .iter()
            .all(|body| body.kind == BodyKind::Solid),
        "expected 2 BodyKind::Solid bodies, got {:?}",
        result.ir().geometry.bodies
    );

    // Every relaxed flag produces a warning-level DirectoryMetadataNoncanonical loss (no errors).
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| loss.severity == Severity::Error),
        "unexpected error losses: {:#?}",
        result.report().losses
    );
    assert!(result.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::DirectoryMetadataNoncanonical)
            && loss.message.contains("not marked physically dependent")
    }));
    assert!(result.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::DirectoryMetadataNoncanonical)
            && loss.message.contains("entity-use flag 05")
    }));

    let volumes = validate_and_measure_volumes(&result);
    assert_eq!(volumes.len(), 2);
    for volume in volumes {
        assert!(
            (volume - 1000.0).abs() <= 1.0e-3,
            "expected positive box volume 1000.0, got {volume}"
        );
    }
}

#[test]
fn single_box_type_144_with_102_126_curves_and_pcurve_only_face_sews_into_one_solid() {
    let mut entities = Vec::new();
    // Cube [0..2]^3 using Type 102 + Type 126 NURBS boundary curves, with face 0 having CPTR = 0.
    push_box_144(
        &mut entities,
        BoxTestSpec {
            origin: [0.0, 0.0, 0.0],
            size: [2.0, 2.0, 2.0],
            child_status: "00010000",
            pcurve_status: "00010500",
            use_126_curves: true,
            pcurve_only_face_zero: true,
            omit_top_face: false,
        },
    );

    let result = decode(owned_test_file(&entities));

    assert_eq!(result.ir().geometry.faces.len(), 6);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.bodies[0].kind, BodyKind::Solid);

    let volumes = validate_and_measure_volumes(&result);
    assert_eq!(volumes.len(), 1);
    assert!(
        (volumes[0] - 8.0).abs() <= 1.0e-4,
        "expected cube volume 8.0, got {}",
        volumes[0]
    );
}

/// A half disk and a half cone over it share an arc of 180 degrees. The arc has
/// its joint where it runs farthest along Y, and no scan sample is there.
#[test]
fn faces_that_share_an_arc_are_sewn_at_its_farthest_point() {
    let child = |entity_type, label, parameters: &str| {
        entity(entity_type, 0, label, "00010000", parameters.into())
    };
    let entities = [
        child(108, "PLANE", "108,0,0,1,0,0,0,0,0,0;"),
        child(100, "ARC", "100,0,0,0,20,0,-20,0;"),
        child(110, "CHORD", "110,-20,0,0,20,0,0;"),
        child(102, "DISKRIM", "102,2,3,5;"),
        child(142, "DISKBND", "142,0,1,0,7,2;"),
        entity(144, 0, "DISK", "00000000", "144,1,1,0,9;".into()),
        child(110, "AXIS", "110,0,0,0,0,0,1;"),
        child(110, "SIDE", "110,20,0,0,0,0,100;"),
        child(120, "CONE", "120,13,15,0,3.141592653589793;"),
        child(100, "ARC", "100,0,0,0,20,0,-20,0;"),
        child(110, "UP", "110,-20,0,0,0,0,100;"),
        child(110, "DOWN", "110,0,0,100,20,0,0;"),
        child(102, "CONERIM", "102,3,19,21,23;"),
        child(142, "CONEBND", "142,0,17,0,25,2;"),
        entity(144, 0, "SHELL", "00000000", "144,17,1,0,27;".into()),
    ];

    let result = decode(owned_test_file(&entities));

    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), 2, "{:#?}", result.report().losses);
    assert_eq!(geometry.bodies.len(), 1);
    let shared = geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.radial_next != coedge.id)
        .count();
    assert_eq!(shared, 4, "each half of the arc has two uses");
}

/// A rational spline over a quarter circle reaches its points at other parameters
/// than a circular arc.
#[test]
fn faces_that_state_one_arc_in_two_forms_are_sewn() {
    check_arc_as_spline(
        "126,2,2,1,0,0,0,0,0,0,1,1,1,1,0.7071067811865476,1,\
         20,0,0,20,20,0,0,20,0,0,1,0,0,1;",
    );
}

/// The first piece of a joined spline takes most of the parameters for a very
/// short way back to the start of the arc, and the second piece runs over the
/// arc. A search along the first piece leads away from the arc.
#[test]
fn an_arc_is_sewn_to_a_spline_whose_pieces_run_at_different_speeds() {
    let joint = 0.888;
    let back = 1.0e-5_f64;
    let quarter = std::f64::consts::FRAC_PI_2;
    let [first, second] = [back, quarter].map(|sweep| (0.5 * sweep).cos());
    let at = |angle: f64, weight: f64| {
        let radius = 20.0 / weight;
        format!("{},{},0", radius * angle.cos(), radius * angle.sin())
    };
    let poles = [
        at(back, 1.0),
        at(0.5 * back, first),
        at(0.0, 1.0),
        at(0.5 * quarter, second),
        at(quarter, 1.0),
    ]
    .join(",");
    check_arc_as_spline(&format!(
        "126,4,2,1,0,0,0,0,0,0,{joint},{joint},1,1,1,1,{first},1,{second},1,{poles},0,1,0,0,1;"
    ));
}

/// Decodes a quarter disk and a quarter cone over it, which share an arc of 90
/// degrees. The disk states it as a circular arc and the cone as `spline`.
fn check_arc_as_spline(spline: &str) {
    let child = |entity_type, label, parameters: &str| {
        entity(entity_type, 0, label, "00010000", parameters.into())
    };
    let entities = [
        child(108, "PLANE", "108,0,0,1,0,0,0,0,0,0;"),
        child(100, "ARC", "100,0,0,0,20,0,0,20;"),
        child(110, "BACK", "110,0,20,0,0,0,0;"),
        child(110, "OUT", "110,0,0,0,20,0,0;"),
        child(102, "DISKRIM", "102,3,3,5,7;"),
        child(142, "DISKBND", "142,0,1,0,9,2;"),
        entity(144, 0, "DISK", "00000000", "144,1,1,0,11;".into()),
        child(110, "AXIS", "110,0,0,0,0,0,1;"),
        child(110, "SIDE", "110,20,0,0,0,0,100;"),
        child(120, "CONE", "120,15,17,0,1.5707963267948966;"),
        child(126, "SPLINE", spline),
        child(110, "UP", "110,0,20,0,0,0,100;"),
        child(110, "DOWN", "110,0,0,100,20,0,0;"),
        child(102, "CONERIM", "102,3,21,23,25;"),
        child(142, "CONEBND", "142,0,19,0,27,2;"),
        entity(144, 0, "SHELL", "00000000", "144,19,1,0,29;".into()),
    ];

    let result = decode(owned_test_file(&entities));

    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), 2, "{:#?}", result.report().losses);
    assert_eq!(geometry.bodies.len(), 1);
}

/// A disk fills the round hole of a square. Both faces state the rim only in
/// parameter space, as one full circle in the same direction. The second pair of
/// rims has the first quarter and the last quarter over more than half of the
/// parameters.
#[test]
fn a_full_circle_is_shared_in_the_direction_it_runs() {
    let arc = "100,0,0.5,0.5,0.75,0.5,0.75,0.5;".to_owned();
    let spline = |[first, second, third]: [f64; 3]| {
        let root = std::f64::consts::FRAC_1_SQRT_2;
        format!(
            "126,8,2,1,1,0,0,0,0,0,{first},{first},{second},{second},{third},{third},1,1,1,\
             1,{root},1,{root},1,{root},1,{root},1,\
             0.75,0.5,0,0.75,0.75,0,0.5,0.75,0,0.25,0.75,0,0.25,0.5,0,\
             0.25,0.25,0,0.5,0.25,0,0.75,0.25,0,0.75,0.5,0,0,1,0,0,1;"
        )
    };
    let uneven = [spline([0.55, 0.7, 0.85]), spline([0.15, 0.3, 0.45])];
    for [of_disk, of_hole] in [[arc.clone(), arc], uneven] {
        check_disk_in_hole(&of_disk, &of_hole);
    }
}

/// Decodes the disk and the square plate with their rims in parameter space.
fn check_disk_in_hole(of_disk: &str, of_hole: &str) {
    let child = |entity_type, label, status, parameters: &str| {
        entity(entity_type, 0, label, status, parameters.into())
    };
    let rim = |parameters: &str| {
        let entity_type = parameters[..3].parse().expect("an entity type");
        child(entity_type, "RIM", "00010500", parameters)
    };
    let entities = [
        child(
            128,
            "SURF",
            "00010000",
            "128,1,1,1,1,0,0,0,0,0,0,0,1,1,0,0,1,1,1,1,1,1,\
             0,0,0,4,0,0,0,4,0,4,4,0,0,1,0,1;",
        ),
        rim(of_disk),
        child(142, "DISKBND", "00010000", "142,0,1,3,0,1;"),
        child(144, "DISK", "00000000", "144,1,1,0,5;"),
        child(110, "SOUTH", "00010500", "110,0,0,0,1,0,0;"),
        child(110, "EAST", "00010500", "110,1,0,0,1,1,0;"),
        child(110, "NORTH", "00010500", "110,1,1,0,0,1,0;"),
        child(110, "WEST", "00010500", "110,0,1,0,0,0,0;"),
        child(102, "SQUARE", "00010500", "102,4,9,11,13,15;"),
        child(142, "OUTER", "00010000", "142,0,1,17,0,1;"),
        rim(of_hole),
        child(142, "HOLE", "00010000", "142,0,1,21,0,1;"),
        child(144, "PLATE", "00000000", "144,1,1,1,19,23;"),
    ];

    assert_one_shared_rim(&decode(owned_test_file(&entities)));
}

/// A disk fills the round hole of a sheet that states no outer boundary, on a
/// hyperbolic cylinder that has no solved form. The two rims have different
/// speeds, so their match needs the derivatives of the surface of each face.
#[test]
fn a_hole_in_a_sheet_without_an_outer_boundary_is_filled() {
    let child = |entity_type, form, label, status, parameters: &str| {
        entity(entity_type, form, label, status, parameters.into())
    };
    let root = std::f64::consts::FRAC_1_SQRT_2;
    let spline = format!(
        "126,8,2,1,1,0,0,0,0,0,0.55,0.55,0.7,0.7,0.85,0.85,1,1,1,\
         1,{root},1,{root},1,{root},1,{root},1,\
         0.75,0.5,0,0.75,0.75,0,0.5,0.75,0,0.25,0.75,0,0.25,0.5,0,\
         0.25,0.25,0,0.5,0.25,0,0.75,0.25,0,0.75,0.5,0,0,1,0,0,1;"
    );
    let entities = [
        child(
            104,
            2,
            "HYPER",
            "00010000",
            "104,0.25,0,-0.1111111111111111,0,0,-1,0,2,0,3.086161269630487,3.525603580931404;",
        ),
        child(122, 0, "WALL", "00010000", "122,1,2,0,4;"),
        child(
            100,
            0,
            "RIM",
            "00010500",
            "100,0,0.5,0.5,0.75,0.5,0.75,0.5;",
        ),
        child(142, 0, "DISKBND", "00010000", "142,0,3,5,0,1;"),
        child(144, 0, "DISK", "00000000", "144,3,1,0,7;"),
        child(126, 0, "RIM", "00010500", &spline),
        child(142, 0, "HOLE", "00010000", "142,0,3,11,0,1;"),
        child(144, 0, "PLATE", "00000000", "144,3,0,1,0,13;"),
    ];

    assert_one_shared_rim(&decode(owned_test_file(&entities)));
}

/// Asserts that the two faces of the one body of `result` share one edge.
fn assert_one_shared_rim(result: &cadmpeg_ir::codec::DecodeResult) {
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.bodies.len(), 1, "{:#?}", result.report().losses);
    let shared: Vec<_> = geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.radial_next != coedge.id)
        .collect();
    let [disk, hole] = shared[..] else {
        panic!("one edge has two uses: {shared:#?}");
    };
    assert_ne!(disk.sense, hole.sense);
    // Both faces keep the side of the one surface that they lie on.
    assert_eq!(geometry.faces[0].sense, geometry.faces[1].sense);
}

/// Appends a spline surface with the `poles` of a grid of three or two in each
/// direction over the unit square, and the face on it that the lines between
/// `corners` bound. The face has no parameter curves.
fn push_face_in_model_space(
    entities: &mut Vec<OwnedTestEntity>,
    label: &'static str,
    poles: &[[f64; 3]],
    corners: [[f64; 3]; 4],
) {
    let first = dir_seq(entities.len());
    let grid = if poles.len() == 9 {
        "128,2,2,2,2,0,0,0,0,0,0,0,0,1,1,1,0,0,0,1,1,1,1,1,1,1,1,1,1,1,1"
    } else {
        "128,1,1,1,1,0,0,0,0,0,0,0,1,1,0,0,1,1,1,1,1,1"
    };
    let list = |points: &[[f64; 3]]| -> String {
        let values = points.iter().flatten().map(f64::to_string);
        format!(",{}", values.collect::<Vec<_>>().join(","))
    };
    let child = |entity_type, parameters| entity(entity_type, 0, "PART", "00010000", parameters);
    entities.push(child(128, format!("{grid}{},0,1,0,1;", list(poles))));
    for side in 0..4 {
        let line = [corners[side], corners[(side + 1) % 4]];
        entities.push(child(110, format!("110{};", list(&line))));
    }
    let [south, east, north, west, whole, bound] = [2, 4, 6, 8, 10, 12].map(|step| first + step);
    entities.push(child(102, format!("102,4,{south},{east},{north},{west};")));
    entities.push(child(142, format!("142,0,{first},0,{whole},2;")));
    entities.push(entity(
        144,
        0,
        label,
        "00000000",
        format!("144,{first},1,0,{bound};"),
    ));
}

/// The square from `low` to `high` at the height `z`, and the poles of a patch over
/// it whose middle pole is `middle`.
fn patch_over_square(
    low: f64,
    high: f64,
    z: f64,
    middle: [f64; 3],
) -> ([[f64; 3]; 9], [[f64; 3]; 4]) {
    let half = f64::midpoint(low, high);
    let [south, center, north] = [low, half, high].map(|y| [low, half, high].map(|x| [x, y, z]));
    let poles = [
        south[0], south[1], south[2], center[0], middle, center[2], north[0], north[1], north[2],
    ];
    (poles, [south[0], south[2], north[2], north[0]])
}

/// A dome over a flat square, both without parameter curves. The two faces share
/// their whole boundary, so only the way the dome bulges tells the inside.
#[test]
fn two_faces_on_one_boundary_enclose_the_space_between_them() {
    let (roof, square) = patch_over_square(0.0, 1.0, 0.0, [0.5, 0.5, 2.0]);
    let mut entities = Vec::new();
    let flat = [square[0], square[1], square[3], square[2]];
    push_face_in_model_space(&mut entities, "BASE", &flat, square);
    push_face_in_model_space(&mut entities, "ROOF", &roof, square);

    let result = decode(owned_test_file(&entities));

    let [base, roof] = senses_of_one_solid(&result)[..] else {
        panic!("two faces");
    };
    assert_eq!(roof, Sense::Forward, "the roof looks up");
    assert_eq!(base, Sense::Reversed, "the base looks down");
    let volumes = validate_and_measure_volumes(&result);
    assert!((volumes[0] - 2.0 / 9.0).abs() < 1.0e-3, "{volumes:?}");
}

/// The senses of the faces in the order of the file, all in one solid.
fn senses_of_one_solid(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<Sense> {
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.bodies.len(), 1, "{:#?}", result.report().losses);
    assert_eq!(geometry.bodies[0].kind, BodyKind::Solid);
    let sequence = |face: &Face| {
        let (_, sequence) = face.id.as_str().rsplit_once("#D").expect("a face identity");
        sequence.parse::<u32>().expect("a directory sequence")
    };
    let mut faces: Vec<_> = geometry.faces.iter().collect();
    faces.sort_by_key(|face| sequence(face));
    faces.into_iter().map(|face| face.sense).collect()
}

/// A square bowl without parameter curves whose rim slopes down to its inner
/// side. The mean of the boundary of each side of the bowl lies far above the
/// side, and with these means the bowl would be inside out.
#[test]
fn a_bowl_with_a_rim_that_slopes_inward_has_its_outside_out() {
    let (outside, outer) = patch_over_square(0.0, 20.0, 0.0, [10.0, 10.0, -40.0]);
    let (inside, inner) = patch_over_square(2.0, 18.0, -1.0, [10.0, 10.0, -33.0]);
    let mut entities = Vec::new();
    push_face_in_model_space(&mut entities, "OUTSIDE", &outside, outer);
    push_face_in_model_space(&mut entities, "INSIDE", &inside, inner);
    for side in 0..4 {
        let next = (side + 1) % 4;
        let corners = [outer[side], outer[next], inner[next], inner[side]];
        let poles = [corners[0], corners[1], corners[3], corners[2]];
        push_face_in_model_space(&mut entities, "RIM", &poles, corners);
    }

    let result = decode(owned_test_file(&entities));

    let senses = senses_of_one_solid(&result);
    assert_eq!(senses[0], Sense::Reversed, "the outside looks down");
    assert_eq!(senses[1..], [Sense::Forward; 5], "the others look up");
    // The space below the outer rim less that in the bowl and between the rims.
    let expected = 16000.0 / 9.0 - 8192.0 / 9.0 - 976.0 / 3.0;
    let volumes = validate_and_measure_volumes(&result);
    assert!((volumes[0] - expected).abs() < 0.5, "{volumes:?}");
}

/// The file holds one curved face twice. The two faces share their whole boundary
/// and enclose nothing.
#[test]
fn one_curved_face_twice_is_no_solid() {
    for middle in [[0.5, 0.52, 2.0], [0.47, 0.55, 2.0], [0.2, 0.3, 2.0]] {
        let (patch, square) = patch_over_square(0.0, 1.0, 0.0, middle);
        let mut entities = Vec::new();
        push_face_in_model_space(&mut entities, "FIRST", &patch, square);
        push_face_in_model_space(&mut entities, "SECOND", &patch, square);

        let result = decode(owned_test_file(&entities));

        let geometry = &result.ir().geometry;
        assert_eq!(geometry.faces.len(), 2, "{:#?}", result.report().losses);
        let kinds: Vec<_> = geometry.bodies.iter().map(|body| body.kind).collect();
        assert!(!kinds.contains(&BodyKind::Solid), "{middle:?}: {kinds:?}");
    }
}

/// Three faces lie along one edge of a fourth. The parameter curve of that edge
/// leaves the edge at the second vertex between them, so the edge can only be
/// split at the first one.
#[test]
fn a_vertex_off_the_parameter_curve_leaves_the_other_splits_in_place() {
    let config = BoxFaceConfig {
        child_status: "00010000",
        pcurve_status: "00010500",
        use_126_curves: false,
        pcurve_only: false,
    };
    let rectangle = |x: [f64; 2], y: [f64; 2]| {
        [[x[0], y[0]], [x[1], y[0]], [x[1], y[1]], [x[0], y[1]]].map(|[x, y]| [x, y, 0.0])
    };
    let mut entities = Vec::new();
    push_planar_128_trimmed_face(&mut entities, rectangle([0.0, 4.0], [0.0, 1.0]), config);
    // The first child after the surface is the parameter curve of the edge at y = 0.
    entities[1] = entity(
        126,
        0,
        "BENT",
        config.pcurve_status,
        "126,4,1,1,0,1,0,0.0,0.0,0.45,0.5,0.55,1.0,1.0,1.0,1.0,1.0,1.0,1.0,\
         0.0,0.0,0.0,0.45,0.0,0.0,0.5,0.02,0.0,0.55,0.0,0.0,1.0,0.0,0.0,\
         0.0,1.0,0.0,0.0,1.0;"
            .into(),
    );
    for x in [[0.0, 1.0], [1.0, 2.0], [2.0, 4.0]] {
        push_planar_128_trimmed_face(&mut entities, rectangle(x, [-1.0, 0.0]), config);
    }

    let result = decode(owned_test_file(&entities));

    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), 4, "{:#?}", result.report().losses);
    assert_eq!(
        geometry.bodies.len(),
        1,
        "the first face joins the long edge"
    );
}

/// One spline is the bottom and the right side of a square, with a corner between
/// them. Another square lies at each of the two sides, and no scan step meets the
/// corner.
#[test]
fn a_spline_with_a_corner_is_split_there() {
    let config = BoxFaceConfig {
        child_status: "00010000",
        pcurve_status: "00010500",
        use_126_curves: false,
        pcurve_only: false,
    };
    let square = |x: f64, y: f64| {
        [[x, y], [x + 1.0, y], [x + 1.0, y + 1.0], [x, y + 1.0]].map(|[x, y]| [x, y, 0.0])
    };
    let bent = |label, status| {
        let parameters = "126,2,1,1,0,1,0,0.0,0.0,0.39,1.0,1.0,1.0,1.0,1.0,\
             0.0,0.0,0.0,1.0,0.0,0.0,1.0,1.0,0.0,0.0,1.0,0.0,0.0,1.0;";
        entity(126, 0, label, status, parameters.into())
    };
    let mut entities = Vec::new();
    push_planar_128_trimmed_face(&mut entities, square(0.0, 0.0), config);
    // The children are the surface, four parameter curves with their composite, and
    // four model curves with theirs.
    entities[1] = bent("PBENT", config.pcurve_status);
    entities[5] = entity(102, 0, "PCMP", config.pcurve_status, "102,3,3,7,9;".into());
    entities[6] = bent("MBENT", config.child_status);
    entities[10] = entity(102, 0, "MCMP", "00010000", "102,3,13,17,19;".into());
    for (x, y) in [(0.0, -1.0), (1.0, 0.0)] {
        push_planar_128_trimmed_face(&mut entities, square(x, y), config);
    }

    let result = decode(owned_test_file(&entities));

    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), 3, "{:#?}", result.report().losses);
    assert_eq!(geometry.bodies.len(), 1);
    let ends_at_the_corner = geometry.edges.iter().any(|edge| {
        edge.param_range()
            .is_some_and(|range| (range.get()[1] - 0.39).abs() < 1.0e-12)
    });
    assert!(ends_at_the_corner, "{:#?}", geometry.edges);
}

#[test]
fn open_trimmed_surfaces_remain_sheet_bodies() {
    // Case A: single trimmed face remains 1 open sheet body.
    let mut single_face = Vec::new();
    push_planar_128_trimmed_face(
        &mut single_face,
        [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        BoxFaceConfig {
            child_status: "00010000",
            pcurve_status: "00010500",
            use_126_curves: false,
            pcurve_only: false,
        },
    );
    let single_result = decode(owned_test_file(&single_face));
    assert_eq!(single_result.ir().geometry.faces.len(), 1);
    assert_eq!(single_result.ir().geometry.bodies.len(), 1);
    assert_eq!(single_result.ir().geometry.bodies[0].kind, BodyKind::Sheet);

    // Case B: 5-face open box sews into 1 open Sheet body (NOT Solid).
    let mut open_box = Vec::new();
    push_box_144(
        &mut open_box,
        BoxTestSpec {
            origin: [0.0, 0.0, 0.0],
            size: [4.0, 4.0, 4.0],
            child_status: "00010000",
            pcurve_status: "00010500",
            use_126_curves: false,
            pcurve_only_face_zero: false,
            omit_top_face: true,
        },
    );
    let open_result = decode(owned_test_file(&open_box));
    assert_eq!(open_result.ir().geometry.faces.len(), 5);
    assert_eq!(open_result.ir().geometry.bodies.len(), 1);
    assert_eq!(open_result.ir().geometry.bodies[0].kind, BodyKind::Sheet);

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).expect("decode context");
    let validation =
        validate_neutral_for_decode(&ctx, open_result.ir()).expect("validate open sheet");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
    assert!(matches!(
        open_result.ir().geometry.surfaces[0].geometry.solved(),
        Some(SolvedSurfaceGeometry::Nurbs(_))
    ));
}

#[test]
fn trimmed_surface_with_missing_support_carrier_is_refused() {
    let entities = vec![
        entity(
            110,
            0,
            "LINE",
            "00010000",
            "110,0.0,0.0,0.0,1.0,0.0,0.0;".into(),
        ),
        entity(142, 0, "CONS", "00010000", "142,0,99,1,1,2;".into()),
        entity(144, 0, "FACE", "00000000", "144,99,1,0,3;".into()),
    ];

    let result = decode(owned_test_file(&entities));

    assert!(result.ir().geometry.faces.is_empty());
    assert!(result.ir().geometry.bodies.is_empty());
    assert!(
        result.report().losses.iter().any(|loss| {
            crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
                && loss
                    .message
                    .contains("trimmed-surface support carrier is missing")
        }),
        "losses={:#?}",
        result.report().losses
    );
}

#[test]
fn parallel_edge_sampling_matches_serial_over_large_open_sheet_count() {
    let cfg = BoxFaceConfig {
        child_status: "00010000",
        pcurve_status: "00010500",
        use_126_curves: false,
        pcurve_only: false,
    };
    // 18 disjoint 4-edge trimmed faces produce 72 edges, which are more than one sample chunk.
    let mut entities = Vec::new();
    for i in 0..18 {
        let z = f64::from(i) * 5.0;
        push_planar_128_trimmed_face(
            &mut entities,
            [[0.0, 0.0, z], [1.0, 0.0, z], [1.0, 1.0, z], [0.0, 1.0, z]],
            cfg,
        );
    }
    let result = decode(owned_test_file(&entities));
    assert_eq!(result.ir().geometry.faces.len(), 18);
    assert_eq!(result.ir().geometry.bodies.len(), 18);
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code == IgesLossCode::SplineClaimRecovered.kind()),
        "{:#?}",
        result.report().losses
    );
}
