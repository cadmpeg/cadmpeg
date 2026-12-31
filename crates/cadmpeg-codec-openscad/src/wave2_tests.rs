// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests covering `OS-001`, `OS-002`, and `OS-003` Wave 2
//! lowering in `cadmpeg-codec-openscad`.

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeDepth, DecodePolicy};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::tessellation::TessellationMesh;

use crate::hull::signed_volume;
use crate::loss::OpenScadLossCode;
use crate::OpenScadCodec;

fn assert_neutral_valid(ir: &cadmpeg_ir::CadIr) {
    let report = validate_neutral(ir).expect("validate_neutral");
    let bad: Vec<_> = report
        .findings
        .iter()
        .filter(|f| {
            matches!(
                f.severity,
                cadmpeg_ir::report::Severity::Error | cadmpeg_ir::report::Severity::Warning
            )
        })
        .collect();
    assert!(
        bad.is_empty(),
        "expected clean neutral CADIR (0 errors, 0 warnings), got: {bad:#?}"
    );
}

fn decode_design(bytes: &[u8]) -> DecodeResult {
    let codec = OpenScadCodec;
    let opts = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    codec
        .decode(&mut Cursor::new(bytes), &opts)
        .expect("decode succeeds")
}

fn find_param(res: &DecodeResult, name: &str) -> ParameterValue {
    let p = res
        .ir()
        .design
        .parameters
        .iter()
        .find(|p| p.name.as_ref().map(NonBlankString::as_str) == Some(name))
        .unwrap_or_else(|| panic!("missing parameter {name}"));
    p.value.clone().expect("parameter value")
}

fn assert_no_pending_or_uneval(res: &DecodeResult) {
    assert!(
        !res.report()
            .losses
            .iter()
            .any(|n| OpenScadLossCode::OperationPending.matches(n)),
        "unexpected OperationPending: {:#?}",
        res.report().losses
    );
    assert!(
        !res.report()
            .losses
            .iter()
            .any(|n| OpenScadLossCode::ProceduralUnevaluated.matches(n)),
        "unexpected ProceduralUnevaluated: {:#?}",
        res.report().losses
    );
}

fn assert_mesh_closed_and_outward(
    mesh: &TessellationMesh<cadmpeg_ir::scalar::FinitePoint3, cadmpeg_ir::scalar::FiniteVector3>,
) {
    let (verts, tris): (Vec<cadmpeg_ir::math::Point3>, Vec<[u32; 3]>) = match mesh {
        TessellationMesh::CornerShadedList {
            vertices,
            triangles,
        } => {
            for tri in triangles {
                for n in &tri.normals {
                    let v = n.get();
                    let len = Vector3::new(v.x, v.y, v.z).norm();
                    assert!((len - 1.0).abs() < 1e-6, "non-unit normal len={len}");
                }
            }
            (
                vertices.iter().map(|v| v.get()).collect(),
                triangles.iter().map(|t| t.corners).collect(),
            )
        }
        TessellationMesh::List {
            vertices,
            triangles,
        } => (
            vertices.iter().map(|v| v.get()).collect(),
            triangles.clone(),
        ),
        _ => panic!("expected CornerShadedList or List"),
    };

    assert!(!verts.is_empty() && !tris.is_empty());
    let mut directed: BTreeMap<(u32, u32), usize> = BTreeMap::new();
    for &[a, b, c] in &tris {
        assert!(a != b && b != c && c != a, "degenerate triangle");
        for edge in [(a, b), (b, c), (c, a)] {
            *directed.entry(edge).or_insert(0) += 1;
        }
    }
    for (&(u, v), &count) in &directed {
        assert_eq!(count, 1, "non-manifold duplicate directed edge ({u}, {v})");
        assert_eq!(
            directed.get(&(v, u)).copied(),
            Some(1),
            "open boundary edge ({u}, {v}) missing opposite twin"
        );
    }
    let vol = signed_volume(&verts, &tris);
    assert!(vol > 1e-6, "expected positive outward volume, got {vol}");
}

#[test]
fn os001_wave2_intersection_for_closures_builtins_and_render() {
    let src = br#"
base = 3;
adder = function(x) x + base;
make_mul = function(k) function(x) x * k;
triple = make_mul(3);

v_add = adder(7);
v_mul = triple(adder(2));
v_undef = is_undef(undef);
v_bool = is_bool(true);
v_num = is_num(42);
v_str = is_string("ok");
v_list = is_list([1, 2]);
v_fn = is_function(adder);
v_text = str("w=", v_add, ":", chr(65, 66));
v_ord = ord("B");
v_lut = lookup(5, [[0, 0], [10, 100]]);
v_srch = len(search("a", "abaca", 0));
v_vnum = version_num();
v_vlen = len(version());

echo("debug", v_text);
render() {
  intersection_for(n = [0 : 1]) {
    translate([n * 4, 0, 0]) cube([10, 10, 10]);
  }
}
"#;
    let res = decode_design(src);
    assert_neutral_valid(res.ir());
    assert_no_pending_or_uneval(&res);

    let num = |k: &str| match find_param(&res, k) {
        ParameterValue::Number(v) => v.get(),
        other => panic!("expected number for {k}, got {other:?}"),
    };
    let flag = |k: &str| match find_param(&res, k) {
        ParameterValue::Boolean(b) => b,
        other => panic!("expected bool for {k}, got {other:?}"),
    };
    let text = |k: &str| match find_param(&res, k) {
        ParameterValue::Text(s) => s,
        other => panic!("expected text for {k}, got {other:?}"),
    };

    assert!((num("v_add") - 10.0).abs() < 1e-12);
    assert!((num("v_mul") - 15.0).abs() < 1e-12);
    assert!(flag("v_undef"));
    assert!(flag("v_bool"));
    assert!(flag("v_num"));
    assert!(flag("v_str"));
    assert!(flag("v_list"));
    assert!(flag("v_fn"));
    assert_eq!(text("v_text"), "w=10:AB");
    assert!((num("v_ord") - 66.0).abs() < 1e-12);
    assert!((num("v_lut") - 50.0).abs() < 1e-12);
    assert!((num("v_srch") - 1.0).abs() < 1e-12);
    assert!(num("v_vnum") >= 20_210_100.0);
    assert!((num("v_vlen") - 3.0).abs() < 1e-12);

    // intersection_for wrapped two cubes in a BooleanOp::Intersect Combine.
    let combine = res
        .ir()
        .design
        .features
        .iter()
        .find_map(|f| match &f.definition.operation {
            FeatureOperation::Combine(c) => Some(c),
            _ => None,
        })
        .expect("intersection_for combine");
    assert_eq!(combine.op, Some(BooleanOp::Intersect));
}

#[test]
fn os002_wave2_anisotropic_circle_lowers_to_exact_ellipse() {
    let src = br"
linear_extrude(height = 5) {
  scale([2, 1]) circle(r = 5);
}
";
    let res = decode_design(src);
    assert_neutral_valid(res.ir());
    assert_no_pending_or_uneval(&res);

    let ir = res.ir();
    assert_eq!(ir.design.sketches.len(), 1);
    let ellipse = ir
        .design
        .sketch_entities
        .iter()
        .find_map(|e| match e.definition.solved_curve() {
            Some(PlanarCurve::Ellipse { radii, .. }) => Some(radii),
            _ => None,
        })
        .expect("expected exact PlanarCurve::Ellipse");
    assert!((ellipse[0].get() - 10.0).abs() < 1e-9);
    assert!((ellipse[1].get() - 5.0).abs() < 1e-9);
}

#[test]
fn os002_wave2_difference_hole_offset_hull_and_polygon_booleans() {
    let src = br"
linear_extrude(height = 6) {
  difference() {
    square(20, center = true);
    circle(r = 5);
  }
}
linear_extrude(height = 4) {
  translate([40, 0])
    difference() {
      square([12, 12], center = false);
      translate([6, 0]) square([12, 12], center = false);
    }
}
linear_extrude(height = 4) {
  translate([80, 0])
    union() {
      square([10, 10], center = false);
      translate([5, 0]) square([10, 10], center = false);
    }
}
linear_extrude(height = 4) {
  translate([120, 0])
    intersection() {
      square([10, 10], center = false);
      translate([5, 5]) square([10, 10], center = false);
    }
}
linear_extrude(height = 4) {
  translate([160, 0]) offset(delta = 2) square([10, 10], center = true);
}
linear_extrude(height = 4) {
  translate([200, 0]) offset(r = 2, $fn = 16) square([10, 10], center = true);
}
linear_extrude(height = 4) {
  translate([240, 0]) hull() {
    circle(r = 4, $fn = 16);
    translate([12, 0]) circle(r = 4, $fn = 16);
  }
}
";
    let res = decode_design(src);
    assert_neutral_valid(res.ir());
    assert_no_pending_or_uneval(&res);

    let ir = res.ir();
    assert_eq!(ir.design.sketches.len(), 7);

    // First extrude: exact square outer loop + exact Circle hole loop!
    let FeatureOperation::Extrude(ext0) = &ir.design.features[1].definition.operation else {
        panic!("expected first extrude");
    };
    let Picks::Named(members) = &ext0.profile.picks else {
        panic!("expected named picks");
    };
    assert_eq!(members.as_slice().len(), 1);
    let PickTarget::SketchLoopRegion { holes, .. } = &members.as_slice()[0].target else {
        panic!("expected SketchLoopRegion");
    };
    assert_eq!(holes.len(), 1);
    assert!(
        ir.design.sketch_entities.iter().any(|e| matches!(
            e.definition.solved_curve(),
            Some(PlanarCurve::Circle { radius, .. })
            if (radius.get() - 5.0).abs() < 1e-9
        )),
        "expected exact Circle hole entity preserved"
    );
}

#[test]
fn os002_wave2_twisted_and_scaled_linear_extrude_mesh_is_watertight() {
    let src = br"
linear_extrude(height = 20, twist = 90, scale = [0.5, 1.5], slices = 16) {
  difference() {
    square(16, center = true);
    circle(r = 3, $fn = 16);
  }
}
linear_extrude(height = 10, scale = 0) {
  square(8, center = true);
}
";
    let res = decode_design(src);
    assert_neutral_valid(res.ir());
    assert_no_pending_or_uneval(&res);
    assert_eq!(res.ir().model.tessellations.len(), 2);
    for tess in &res.ir().model.tessellations {
        assert_mesh_closed_and_outward(tess.mesh());
    }
}

#[test]
fn os003_wave2_sheared_cube_ellipsoid_elliptical_cylinder_and_hull_3d() {
    let src = br"
multmatrix([[1, 0.5, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]])
  cube([8, 6, 4]);
scale([2, 1, 0.5]) sphere(r = 6, $fn = 16);
scale([2, 1, 1.5]) cylinder(h = 10, r1 = 4, r2 = 2, $fn = 16);
hull() {
  sphere(r = 4, $fn = 12);
  translate([15, 0, 0]) sphere(r = 4, $fn = 12);
}
hull() {
  cube([4, 4, 4]);
  translate([12, 6, 8]) cube([4, 4, 4]);
}
";
    let res = decode_design(src);
    assert_neutral_valid(res.ir());
    assert_no_pending_or_uneval(&res);
    assert_eq!(res.ir().model.tessellations.len(), 5);
    for tess in &res.ir().model.tessellations {
        assert_mesh_closed_and_outward(tess.mesh());
    }
}
