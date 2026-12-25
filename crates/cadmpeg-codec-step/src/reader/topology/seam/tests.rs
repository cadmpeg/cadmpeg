// SPDX-License-Identifier: Apache-2.0
//! Seams whose edge a loop uses twice.

use cadmpeg_ir::CadIr;

use crate::loss::StepLossCode;
use crate::test_support::assert_valid;
use crate::test_support::exchange::decode_inline;

/// The ids of the two pcurves of the seam that the shapes share: at the start
/// and at the end of the period of the surface.
const LOW: &str = "step:data:pcurve#30";
const HIGH: &str = "step:data:pcurve#40";

const TURN: &str = "6.283185307179586";

/// An oriented edge: the edge number and its orientation.
type Use = (u64, bool);

/// The pcurve `#id` on surface `#20` with the line from `origin` in
/// `direction`.
fn line_pcurve(id: u64, origin: [&str; 2], direction: &str) -> String {
    format!(
        "#{id}=PCURVE('',#20,#{def});\n\
         #{def}=DEFINITIONAL_REPRESENTATION('',(#{line}),#9);\n\
         #{line}=LINE('',#{point},#{vector});\n\
         #{point}=CARTESIAN_POINT('',({u},{v}));\n\
         #{vector}=VECTOR('',#{along},1.);\n\
         #{along}=DIRECTION('',({direction}));\n",
        def = id + 1,
        line = id + 2,
        point = id + 3,
        vector = id + 4,
        along = id + 5,
        u = origin[0],
        v = origin[1],
    )
}

/// A face on `surface` with one loop of `uses`, over the `shape` records.
fn face(surface: &str, shape: &str, uses: &[Use]) -> String {
    let oriented: Vec<_> = (200_u64..)
        .zip(uses)
        .map(|(id, (edge, forward))| {
            let sense = if *forward { "T" } else { "F" };
            format!("#{id}=ORIENTED_EDGE('',*,*,#{edge},.{sense}.);\n")
        })
        .collect();
    let listed: Vec<_> = (200_u64..)
        .zip(uses)
        .map(|(id, _)| format!("#{id}"))
        .collect();
    format!(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #3=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('model','3D'));\n\
         #4=DIRECTION('',(0.,0.,1.));\n\
         #5=DIRECTION('',(1.,0.,0.));\n\
         #6=DIRECTION('',(0.,-1.,0.));\n\
         #7=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #8=AXIS2_PLACEMENT_3D('',#7,#4,#5);\n\
         #9=(GEOMETRIC_REPRESENTATION_CONTEXT(2) PARAMETRIC_REPRESENTATION_CONTEXT() REPRESENTATION_CONTEXT('uv','2D'));\n\
         #20={surface};\n\
         {shape}{oriented}\
         #300=EDGE_LOOP('',({listed}));\n\
         #301=FACE_OUTER_BOUND('',#300,.T.);\n\
         #302=ADVANCED_FACE('',(#301),#20,.T.);\n\
         #303=OPEN_SHELL('',(#302));\n\
         #304=SHELL_BASED_SURFACE_MODEL('',(#303));\n\
         #305=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#304),#3);\n",
        listed = listed.join(","),
        oriented = oriented.concat(),
    )
}

const BOTTOM: u64 = 100;
const TOP: u64 = 110;
const SEAM: u64 = 120;

/// A cylinder of radius 5 and height 10, with a circle at each end and the
/// seam edge `#120` from the bottom to the top.
fn tube() -> String {
    format!(
        "#50=CARTESIAN_POINT('',(5.,0.,0.));\n\
         #51=CARTESIAN_POINT('',(5.,0.,10.));\n\
         #52=CARTESIAN_POINT('',(0.,0.,10.));\n\
         #53=AXIS2_PLACEMENT_3D('',#52,#4,#5);\n\
         #54=VERTEX_POINT('',#50);\n\
         #55=VERTEX_POINT('',#51);\n\
         #56=CIRCLE('',#8,5.);\n\
         #57=CIRCLE('',#53,5.);\n\
         #58=VECTOR('',#4,1.);\n\
         #59=LINE('',#50,#58);\n\
         #100=EDGE_CURVE('',#54,#54,#101,.T.);\n\
         #101=SURFACE_CURVE('',#56,(#60),.PCURVE_S1.);\n\
         #110=EDGE_CURVE('',#55,#55,#111,.T.);\n\
         #111=SURFACE_CURVE('',#57,(#70),.PCURVE_S1.);\n\
         #120=EDGE_CURVE('',#54,#55,#121,.T.);\n\
         #121=SEAM_CURVE('',#59,(#30,#40),.PCURVE_S1.);\n\
         {}{}{}{}",
        line_pcurve(30, ["0.", "0."], "0.,1."),
        line_pcurve(40, [TURN, "0."], "0.,1."),
        line_pcurve(60, ["0.", "0."], "1.,0."),
        line_pcurve(70, ["0.", "10."], "1.,0."),
    )
}

const CYLINDER: &str = "CYLINDRICAL_SURFACE('',#8,5.)";

/// The pcurve of each use in the order of the loop, the number of uses that
/// are reported as ambiguous, and whether an unproved relation is reported.
fn associated(source: &str) -> (Vec<Option<String>>, usize, bool) {
    let result = decode_inline(source);
    let ir: &CadIr = result.ir();
    assert_valid(ir);
    let mut coedges: Vec<_> = ir.geometry.coedges.iter().collect();
    coedges.sort_by_key(|coedge| coedge.id.as_str().to_owned());
    let pcurves = coedges
        .iter()
        .map(|coedge| {
            coedge
                .pcurves
                .first()
                .map(|used| used.pcurve.as_str().to_owned())
        })
        .collect();
    let reported = |code: StepLossCode| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .count()
    };
    (
        pcurves,
        reported(StepLossCode::PcurveAssociationAmbiguous),
        reported(StepLossCode::PcurveGlobalFidelityUnproved) > 0,
    )
}

/// Fail unless the uses at `positions` have `expected` and nothing is
/// reported.
#[track_caller]
fn assert_seam(source: &str, positions: &[usize], expected: &[&str]) {
    let (pcurves, ambiguous, unproved) = associated(source);
    let seam: Vec<_> = positions
        .iter()
        .map(|&position| pcurves[position].as_deref())
        .collect();
    let expected: Vec<_> = expected.iter().copied().map(Some).collect();
    assert_eq!(seam, expected);
    assert!(pcurves.iter().all(Option::is_some), "{pcurves:?}");
    assert_eq!((ambiguous, unproved), (0, false));
}

#[test]
fn the_turn_of_a_loop_gives_each_use_of_a_seam_its_image() {
    let outward = [(BOTTOM, true), (SEAM, true), (TOP, false), (SEAM, false)];
    let source = face(CYLINDER, &tube(), &outward);
    assert_seam(&source, &[1, 3], &[HIGH, LOW]);

    // The other sense of the loop.
    let inward = [(SEAM, true), (TOP, true), (SEAM, false), (BOTTOM, false)];
    let source = face(CYLINDER, &tube(), &inward);
    assert_seam(&source, &[0, 2], &[LOW, HIGH]);
}

#[test]
fn neither_the_list_order_nor_the_bound_orientation_selects_the_image() {
    let outward = [(BOTTOM, true), (SEAM, true), (TOP, false), (SEAM, false)];
    let source = face(CYLINDER, &tube(), &outward).replace("#59,(#30,#40)", "#59,(#40,#30)");
    assert_seam(&source, &[1, 3], &[HIGH, LOW]);

    // The bound reverses the loop, which reverses every use of it as well.
    let source = face(CYLINDER, &tube(), &outward).replace(
        "FACE_OUTER_BOUND('',#300,.T.)",
        "FACE_OUTER_BOUND('',#300,.F.)",
    );
    assert_seam(&source, &[1, 3], &[HIGH, LOW]);
}

/// The steps along a circle this small are shorter than the coincidence
/// tolerance.
#[test]
fn a_small_circle_states_its_turn() {
    let outward = [(BOTTOM, true), (SEAM, true), (TOP, false), (SEAM, false)];
    let source = face(CYLINDER, &tube(), &outward)
        .replace("(5.,0.,", "(0.02,0.,")
        .replace("#8,5.)", "#8,0.02)")
        .replace("#53,5.)", "#53,0.02)");
    assert_seam(&source, &[1, 3], &[HIGH, LOW]);
}

#[test]
fn an_edge_against_its_curve_has_the_image_of_its_use() {
    let reversed = [(BOTTOM, true), (SEAM, false), (TOP, false), (SEAM, true)];
    let source = face(CYLINDER, &tube(), &reversed).replace(
        "#120=EDGE_CURVE('',#54,#55,#121,.T.)",
        "#120=EDGE_CURVE('',#55,#54,#121,.F.)",
    );
    assert_seam(&source, &[1, 3], &[HIGH, LOW]);
}

#[test]
fn one_side_of_the_loop_is_sufficient() {
    let outward = [(BOTTOM, true), (SEAM, true), (TOP, false), (SEAM, false)];
    let source = face(CYLINDER, &tube(), &outward).replace(
        "#110=EDGE_CURVE('',#55,#55,#111,.T.)",
        "#110=EDGE_CURVE('',#55,#55,#57,.T.)",
    );
    let (pcurves, ambiguous, _) = associated(&source);
    assert_eq!(pcurves[1].as_deref(), Some(HIGH));
    assert_eq!(pcurves[2], None);
    assert_eq!(pcurves[3].as_deref(), Some(LOW));
    assert_eq!(ambiguous, 0);
}

#[test]
fn a_loop_without_a_known_turn_leaves_the_seam_detached() {
    let outward = [(BOTTOM, true), (SEAM, true), (TOP, false), (SEAM, false)];
    let source = face(CYLINDER, &tube(), &outward)
        .replace(
            "#110=EDGE_CURVE('',#55,#55,#111,.T.)",
            "#110=EDGE_CURVE('',#55,#55,#57,.T.)",
        )
        .replace(
            "#100=EDGE_CURVE('',#54,#54,#101,.T.)",
            "#100=EDGE_CURVE('',#54,#54,#56,.T.)",
        );
    let (pcurves, ambiguous, _) = associated(&source);
    assert_eq!(pcurves, [None, None, None, None]);
    assert_eq!(ambiguous, 2);
}

#[test]
fn a_loop_whose_two_sides_disagree_leaves_the_seam_detached() {
    let outward = [(BOTTOM, true), (SEAM, true), (TOP, true), (SEAM, false)];
    let (pcurves, ambiguous, _) = associated(&face(CYLINDER, &tube(), &outward));
    assert_eq!([&pcurves[1], &pcurves[3]], [&None, &None]);
    assert_eq!(ambiguous, 2);
}

/// Each circle is listed at the end of the seam that it does not meet.
#[test]
fn a_loop_whose_uses_do_not_meet_leaves_the_seam_detached() {
    let apart = [(TOP, true), (SEAM, true), (BOTTOM, false), (SEAM, false)];
    let result = decode_inline(&face(CYLINDER, &tube(), &apart));
    let ambiguous = StepLossCode::PcurveAssociationAmbiguous.kind();
    let losses = &result.report().losses;
    assert_eq!(
        losses.iter().filter(|loss| loss.code == ambiguous).count(),
        2,
        "{losses:#?}"
    );
}

/// Half a cylinder: the seam bounds it once.
#[test]
fn one_use_of_a_seam_leaves_it_detached() {
    let half = "#80=CARTESIAN_POINT('',(-5.,0.,0.));\n\
         #81=CARTESIAN_POINT('',(-5.,0.,10.));\n\
         #82=VERTEX_POINT('',#80);\n\
         #83=VERTEX_POINT('',#81);\n\
         #84=LINE('',#80,#58);\n\
         #85=EDGE_CURVE('',#54,#82,#101,.T.);\n\
         #86=EDGE_CURVE('',#82,#83,#84,.T.);\n\
         #87=EDGE_CURVE('',#55,#83,#111,.T.);\n";
    let uses = [(85, true), (86, true), (87, false), (SEAM, false)];
    let source = face(CYLINDER, &format!("{}{half}", tube()), &uses);
    let (pcurves, ambiguous, _) = associated(&source);
    assert_eq!(pcurves[3], None);
    assert_eq!(ambiguous, 1);
}

/// A torus has a seam in each parameter, and its loop uses each of them twice.
#[test]
fn a_torus_loop_tells_both_seams_apart() {
    let shape = format!(
        "#50=CARTESIAN_POINT('',(13.,0.,0.));\n\
         #51=CARTESIAN_POINT('',(10.,0.,0.));\n\
         #52=AXIS2_PLACEMENT_3D('',#51,#6,#5);\n\
         #53=VERTEX_POINT('',#50);\n\
         #54=CIRCLE('',#8,13.);\n\
         #55=CIRCLE('',#52,3.);\n\
         #100=EDGE_CURVE('',#53,#53,#101,.T.);\n\
         #101=SEAM_CURVE('',#54,(#60,#70),.PCURVE_S1.);\n\
         #120=EDGE_CURVE('',#53,#53,#121,.T.);\n\
         #121=SEAM_CURVE('',#55,(#30,#40),.PCURVE_S1.);\n\
         {}{}{}{}",
        line_pcurve(30, ["0.", "0."], "0.,1."),
        line_pcurve(40, [TURN, "0."], "0.,1."),
        line_pcurve(60, ["0.", "0."], "1.,0."),
        line_pcurve(70, ["0.", TURN], "1.,0."),
    );
    let uses = [(100, true), (SEAM, true), (100, false), (SEAM, false)];
    let source = face("TOROIDAL_SURFACE('',#8,10.,3.)", &shape, &uses);
    assert_seam(
        &source,
        &[0, 1, 2, 3],
        &["step:data:pcurve#60", HIGH, "step:data:pcurve#70", LOW],
    );
}

/// The meridian edge `#120` of a sphere of radius 5 from the vertex at `start`
/// to the pole.
fn meridian(start: &str) -> String {
    format!(
        "#50=CARTESIAN_POINT('',{start});\n\
         #51=CARTESIAN_POINT('',(0.,0.,5.));\n\
         #52=AXIS2_PLACEMENT_3D('',#7,#6,#5);\n\
         #54=VERTEX_POINT('',#50);\n\
         #55=VERTEX_POINT('',#51);\n\
         #56=CIRCLE('',#8,5.);\n\
         #57=CIRCLE('',#52,5.);\n\
         #100=EDGE_CURVE('',#54,#54,#101,.T.);\n\
         #101=SURFACE_CURVE('',#56,(#60),.PCURVE_S1.);\n\
         #120=EDGE_CURVE('',#54,#55,#121,.T.);\n\
         #121=SEAM_CURVE('',#57,(#30,#40),.PCURVE_S1.);\n\
         {}{}{}",
        line_pcurve(30, ["0.", "0."], "0.,1."),
        line_pcurve(40, [TURN, "0."], "0.,1."),
        line_pcurve(60, ["0.", "0."], "1.,0."),
    )
}

const SPHERE: &str = "SPHERICAL_SURFACE('',#8,5.)";

/// The joint at the pole states nothing; the turn at the equator does.
#[test]
fn a_dome_takes_the_images_from_the_side_without_the_pole() {
    let uses = [(BOTTOM, true), (SEAM, true), (SEAM, false)];
    let source = face(SPHERE, &meridian("(5.,0.,0.)"), &uses);
    assert_seam(&source, &[1, 2], &[HIGH, LOW]);
}

#[test]
fn a_loop_from_pole_to_pole_leaves_the_seam_detached() {
    let uses = [(SEAM, true), (SEAM, false)];
    let (pcurves, ambiguous, _) = associated(&face(SPHERE, &meridian("(0.,0.,-5.)"), &uses));
    assert_eq!(pcurves, [None, None]);
    assert_eq!(ambiguous, 2);
}
