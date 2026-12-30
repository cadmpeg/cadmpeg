// SPDX-License-Identifier: Apache-2.0
//! Seam-edge invariance checks for periodic surfaces (cylinder, cone, torus,
//! sphere): inserting a seam edge to join two rim loops must leave area,
//! area centroid, volume, centroid, second moments, inertia, sweeps, and
//! declared/complement bounds unchanged.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::topology::{BodyKind, Sense};
use cadmpeg_ir::CadIr;

use crate::body::Density;
use crate::report::{BodyMeasures, FaceMeasures, MeasureReport};
use crate::select::Selection;
use crate::session::{MeasureInput, MeasureOptions, Measurer};
use crate::test_support::builders::{measure, service_context, Builder, Circle, Frame};
use crate::value::{BoxValue, Point, Quantity, Reading, Scalar, Sweep, Tensor};

const TOL_ABS: f64 = 1.0e-7;
const TOL_REL: f64 = 1.0e-8;
const TEST_DENSITY: f64 = 1000.0;

fn faces() -> Selection {
    Selection {
        all_faces: true,
        ..Selection::default()
    }
}

fn measure_with_density(ir: &CadIr, selection: &Selection) -> MeasureReport {
    let ctx = service_context();
    let input = MeasureInput {
        ir,
        fidelity: None,
        geometry_transferred: true,
    };
    let density = Density::new(TEST_DENSITY).expect("density");
    let options = MeasureOptions {
        density: Some(density),
        ..MeasureOptions::default()
    };
    let report = Measurer::new(input, options)
        .measure(&ctx, selection)
        .expect("measurement completes");
    ctx.finish_session().expect("session stays unrefused");
    report
}

fn only_face(report: &MeasureReport) -> &FaceMeasures {
    let [face] = report.faces().as_slice() else {
        panic!("expected one face row");
    };
    face
}

fn only_body(report: &MeasureReport) -> &BodyMeasures {
    let [body] = report.bodies().as_slice() else {
        panic!("expected one body row");
    };
    body
}

fn close(a: f64, b: f64, label: &str) {
    let tol = TOL_ABS + TOL_REL * a.abs().max(b.abs());
    assert!(
        (a - b).abs() <= tol,
        "{label}: {a} vs {b} (diff {}, tol {tol})",
        (a - b).abs()
    );
}

fn close_arr<const N: usize>(a: [f64; N], b: [f64; N], label: &str) {
    for i in 0..N {
        close(a[i], b[i], &format!("{label}[{i}]"));
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let n = dot(a, a).sqrt();
    scale(a, 1.0 / n)
}

fn frame_point(frame: Frame, x: f64, y: f64, z: f64) -> [f64; 3] {
    let e1 = unit(frame.reference);
    let axis = unit(frame.axis);
    let e2 = cross(axis, e1);
    add(
        add(frame.origin, scale(e1, x)),
        add(scale(e2, y), scale(axis, z)),
    )
}

fn frame_dir(frame: Frame, x: f64, y: f64, z: f64) -> [f64; 3] {
    let e1 = unit(frame.reference);
    let axis = unit(frame.axis);
    let e2 = cross(axis, e1);
    add(scale(e1, x), add(scale(e2, y), scale(axis, z)))
}

fn tilted_frame() -> Frame {
    let axis = unit([0.3, -0.5, 0.8]);
    let seed = [1.0, 0.0, 0.0];
    let proj = dot(seed, axis);
    let reference = unit([
        seed[0] - proj * axis[0],
        seed[1] - proj * axis[1],
        seed[2] - proj * axis[2],
    ]);
    Frame {
        origin: [7.0, -11.0, 5.0],
        axis,
        reference,
    }
}

fn first_scalar(q: &Quantity<Scalar>) -> f64 {
    match q {
        Quantity::Measured(m) => m.value().value.get(),
        Quantity::Unavailable(u) => u.candidates()[0].value().value.get(),
    }
}

fn first_point(q: &Quantity<Point>) -> [f64; 3] {
    let p = match q {
        Quantity::Measured(m) => m.value().value.get(),
        Quantity::Unavailable(u) => u.candidates()[0].value().value.get(),
    };
    [p.x, p.y, p.z]
}

fn tensor_vals(q: &Quantity<Tensor>) -> [f64; 6] {
    let t = q.measured().expect("measured tensor").value();
    [
        t.value.xx, t.value.yy, t.value.zz, t.value.xy, t.value.yz, t.value.zx,
    ]
    .map(cadmpeg_ir::scalar::FiniteReal::get)
}

type Bounds = ([f64; 3], [f64; 3]);

fn box_bounds(q: &Quantity<BoxValue>) -> (Bounds, Option<Bounds>) {
    let m = q.measured().expect("measured box");
    let to_arr = |v: &BoxValue| {
        let (lo, hi) = (v.min.get(), v.max.get());
        ([lo.x, lo.y, lo.z], [hi.x, hi.y, hi.z])
    };
    let bounds = to_arr(m.value());
    let comp = m
        .candidates()
        .iter()
        .find(|c| c.reading() == Reading::Complement)
        .map(|c| to_arr(c.value()));
    (bounds, comp)
}

fn sweep_vals(q: &Quantity<Sweep>) -> (f64, bool, Option<(f64, bool)>) {
    let m = q.measured().expect("measured sweep");
    let comp = m
        .candidates()
        .iter()
        .find(|c| c.reading() == Reading::Complement)
        .map(|c| (c.value().value.get(), c.value().full));
    (m.value().value.get(), m.value().full, comp)
}

fn assert_open_invariant(unseamed: &CadIr, seamed: &CadIr, label: &str) {
    let uf_rep = measure(unseamed, &faces());
    let sf_rep = measure(seamed, &faces());
    let ub_rep = measure(unseamed, &Selection::default());
    let sb_rep = measure(seamed, &Selection::default());
    let uf = only_face(&uf_rep).measures();
    let sf = only_face(&sf_rep).measures();
    let ub = only_body(&ub_rep);
    let sb = only_body(&sb_rep);

    close(
        first_scalar(uf.area()),
        first_scalar(sf.area()),
        &format!("{label} area"),
    );
    close_arr(
        first_point(ub.area_centroid().as_ref().expect("u area_centroid")),
        first_point(sb.area_centroid().as_ref().expect("s area_centroid")),
        &format!("{label} area_centroid"),
    );
    close(
        first_scalar(ub.volume().as_ref().expect("u volume")),
        first_scalar(sb.volume().as_ref().expect("s volume")),
        &format!("{label} volume.candidate"),
    );
    close_arr(
        first_point(ub.centroid().as_ref().expect("u centroid")),
        first_point(sb.centroid().as_ref().expect("s centroid")),
        &format!("{label} centroid.candidate"),
    );

    let ((ulo, uhi), ucomp) = box_bounds(uf.bbox());
    let ((slo, shi), scomp) = box_bounds(sf.bbox());
    close_arr(ulo, slo, &format!("{label} bbox.min"));
    close_arr(uhi, shi, &format!("{label} bbox.max"));
    assert_eq!(ucomp.is_some(), scomp.is_some(), "{label} comp presence");
    if let (Some((uclo, uchi)), Some((sclo, schi))) = (ucomp, scomp) {
        close_arr(uclo, sclo, &format!("{label} bbox.comp.min"));
        close_arr(uchi, schi, &format!("{label} bbox.comp.max"));
    }

    if let (Some(us), Some(ss)) = (uf.angular_sweep(), sf.angular_sweep()) {
        let (ua, ufull, uc) = sweep_vals(us);
        let (sa, sfull, sc) = sweep_vals(ss);
        assert_eq!(ufull, sfull, "{label} sweep.full");
        close(ua, sa, &format!("{label} sweep.value"));
        assert_eq!(uc.is_some(), sc.is_some(), "{label} sweep.comp presence");
        if let (Some((uca, ucfull)), Some((sca, scfull))) = (uc, sc) {
            assert_eq!(ucfull, scfull, "{label} sweep.comp.full");
            close(uca, sca, &format!("{label} sweep.comp.value"));
        }
    }
    if let (Some(ul), Some(sl)) = (uf.latitude_range(), sf.latitude_range()) {
        let um = ul.measured().expect("u lat");
        let sm = sl.measured().expect("s lat");
        close(
            um.value().min.get(),
            sm.value().min.get(),
            &format!("{label} lat.min"),
        );
        close(
            um.value().max.get(),
            sm.value().max.get(),
            &format!("{label} lat.max"),
        );
        let uc = um
            .candidates()
            .iter()
            .find(|c| c.reading() == Reading::Complement);
        let sc = sm
            .candidates()
            .iter()
            .find(|c| c.reading() == Reading::Complement);
        assert_eq!(uc.is_some(), sc.is_some(), "{label} lat.comp presence");
        if let (Some(uc), Some(sc)) = (uc, sc) {
            close(
                uc.value().min.get(),
                sc.value().min.get(),
                &format!("{label} lat.comp.min"),
            );
            close(
                uc.value().max.get(),
                sc.value().max.get(),
                &format!("{label} lat.comp.max"),
            );
        }
    }
}

fn assert_solid_invariant(unseamed: &CadIr, seamed: &CadIr, label: &str) {
    let ub_rep = measure_with_density(unseamed, &Selection::default());
    let sb_rep = measure_with_density(seamed, &Selection::default());
    let ub = only_body(&ub_rep);
    let sb = only_body(&sb_rep);

    close(
        first_scalar(ub.area().as_ref().expect("u area")),
        first_scalar(sb.area().as_ref().expect("s area")),
        &format!("{label} area"),
    );
    close(
        first_scalar(ub.volume().as_ref().expect("u volume")),
        first_scalar(sb.volume().as_ref().expect("s volume")),
        &format!("{label} volume"),
    );
    close_arr(
        first_point(ub.centroid().as_ref().expect("u centroid")),
        first_point(sb.centroid().as_ref().expect("s centroid")),
        &format!("{label} centroid"),
    );
    close_arr(
        tensor_vals(ub.second_moments().as_ref().expect("u second_moments")),
        tensor_vals(sb.second_moments().as_ref().expect("s second_moments")),
        &format!("{label} second_moments"),
    );
    close_arr(
        tensor_vals(ub.inertia().as_ref().expect("u inertia")),
        tensor_vals(sb.inertia().as_ref().expect("s inertia")),
        &format!("{label} inertia"),
    );
    let ((ulo, uhi), _) = box_bounds(ub.bbox());
    let ((slo, shi), _) = box_bounds(sb.bbox());
    close_arr(ulo, slo, &format!("{label} bbox.min"));
    close_arr(uhi, shi, &format!("{label} bbox.max"));
}

#[derive(Clone, Copy)]
struct BandSpec {
    frame: Frame,
    sense: Sense,
    seamed: bool,
    seam_u: f64,
    capped: bool,
}

fn torus_band(spec: BandSpec, major: f64, minor: f64, outer: bool) -> CadIr {
    let BandSpec {
        frame,
        sense,
        seamed,
        seam_u,
        capped,
    } = spec;
    let mut builder = Builder::new();
    let (su, cu) = seam_u.sin_cos();
    let low = builder.vertex(frame_point(frame, major * cu, major * su, -minor));
    let high = builder.vertex(frame_point(frame, major * cu, major * su, minor));
    let lower = builder.circle(
        frame_point(frame, 0.0, 0.0, -minor),
        frame.axis,
        frame_dir(frame, cu, su, 0.0),
        major,
        &low,
    );
    let upper = builder.circle(
        frame_point(frame, 0.0, 0.0, minor),
        frame.axis,
        frame_dir(frame, cu, su, 0.0),
        major,
        &high,
    );
    let torus = builder.torus(frame, major, minor);
    let seam_axis = if outer {
        frame_dir(frame, su, -cu, 0.0)
    } else {
        frame_dir(frame, -su, cu, 0.0)
    };
    let seam_ref = frame_dir(frame, 0.0, 0.0, -1.0);
    let (lower_sense, upper_sense) = if outer {
        (Sense::Forward, Sense::Reversed)
    } else {
        (Sense::Reversed, Sense::Forward)
    };
    if seamed {
        let seam_circle = Circle {
            frame: Frame {
                origin: frame_point(frame, major * cu, major * su, 0.0),
                axis: seam_axis,
                reference: seam_ref,
            },
            radius: minor,
        };
        let seam = builder.arc(seam_circle, [0.0, PI], &low, &high);
        builder.face(
            &torus,
            sense,
            &[vec![
                (lower.clone(), lower_sense),
                (seam.clone(), Sense::Forward),
                (upper.clone(), upper_sense),
                (seam, Sense::Reversed),
            ]],
            false,
        );
    } else {
        builder.face(
            &torus,
            sense,
            &[
                vec![(lower.clone(), lower_sense)],
                vec![(upper.clone(), upper_sense)],
            ],
            false,
        );
    }
    if capped {
        let bottom = builder.plane(
            frame_point(frame, 0.0, 0.0, -minor),
            scale(frame.axis, -1.0),
            frame.reference,
        );
        let top = builder.plane(
            frame_point(frame, 0.0, 0.0, minor),
            frame.axis,
            frame.reference,
        );
        builder.face(
            &bottom,
            Sense::Forward,
            &[vec![(lower, Sense::Reversed)]],
            true,
        );
        builder.face(&top, Sense::Forward, &[vec![(upper, Sense::Forward)]], true);
        return builder.finish(BodyKind::Solid);
    }
    builder.finish(BodyKind::Sheet)
}

fn torus_elbow(major: f64, minor: f64, sweep: f64, seamed: bool) -> CadIr {
    let mut builder = Builder::new();
    let frame = Frame::z_up([0.0; 3]);
    let (s0, c0) = 0.0_f64.sin_cos();
    let (s1, c1) = sweep.sin_cos();
    let v0 = builder.vertex([(major + minor) * c0, (major + minor) * s0, 0.0]);
    let v1 = builder.vertex([(major + minor) * c1, (major + minor) * s1, 0.0]);
    let m0 = builder.circle(
        [major * c0, major * s0, 0.0],
        [s0, -c0, 0.0],
        [c0, s0, 0.0],
        minor,
        &v0,
    );
    let m1 = builder.circle(
        [major * c1, major * s1, 0.0],
        [s1, -c1, 0.0],
        [c1, s1, 0.0],
        minor,
        &v1,
    );
    let torus = builder.torus(frame, major, minor);
    if seamed {
        let seam_circle = Circle {
            frame: Frame::z_up([0.0; 3]),
            radius: major + minor,
        };
        let seam = builder.arc(seam_circle, [0.0, sweep], &v0, &v1);
        builder.face(
            &torus,
            Sense::Forward,
            &[vec![
                (m0, Sense::Reversed),
                (seam.clone(), Sense::Forward),
                (m1, Sense::Forward),
                (seam, Sense::Reversed),
            ]],
            false,
        );
    } else {
        builder.face(
            &torus,
            Sense::Forward,
            &[vec![(m0, Sense::Reversed)], vec![(m1, Sense::Forward)]],
            false,
        );
    }
    builder.finish(BodyKind::Sheet)
}

fn whole_torus(major: f64, minor: f64, seamed: bool) -> CadIr {
    let mut builder = Builder::new();
    let torus = builder.torus(Frame::z_up([0.0; 3]), major, minor);
    if seamed {
        let vertex = builder.vertex([major + minor, 0.0, 0.0]);
        let parallel = builder.circle(
            [0.0; 3],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            major + minor,
            &vertex,
        );
        let meridian = builder.circle(
            [major, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [1.0, 0.0, 0.0],
            minor,
            &vertex,
        );
        builder.face(
            &torus,
            Sense::Forward,
            &[vec![
                (parallel.clone(), Sense::Forward),
                (meridian.clone(), Sense::Forward),
                (parallel, Sense::Reversed),
                (meridian, Sense::Reversed),
            ]],
            false,
        );
    } else {
        builder.face(&torus, Sense::Forward, &[], false);
    }
    builder.finish(BodyKind::Solid)
}

fn cylinder_band(
    frame: Frame,
    radius: f64,
    height: f64,
    sense: Sense,
    seamed: bool,
    seam_u: f64,
    capped: bool,
) -> CadIr {
    let mut builder = Builder::new();
    let (su, cu) = seam_u.sin_cos();
    let low = builder.vertex(frame_point(frame, radius * cu, radius * su, 0.0));
    let high = builder.vertex(frame_point(frame, radius * cu, radius * su, height));
    let bottom = builder.circle(
        frame.origin,
        frame.axis,
        frame_dir(frame, cu, su, 0.0),
        radius,
        &low,
    );
    let top = builder.circle(
        frame_point(frame, 0.0, 0.0, height),
        frame.axis,
        frame_dir(frame, cu, su, 0.0),
        radius,
        &high,
    );
    let cyl = builder.cylinder(frame, radius);
    if seamed {
        let seam = builder.line(&low, &high);
        builder.face(
            &cyl,
            sense,
            &[vec![
                (bottom.clone(), Sense::Forward),
                (seam.clone(), Sense::Forward),
                (top.clone(), Sense::Reversed),
                (seam, Sense::Reversed),
            ]],
            true,
        );
    } else {
        builder.face(
            &cyl,
            sense,
            &[
                vec![(bottom.clone(), Sense::Forward)],
                vec![(top.clone(), Sense::Reversed)],
            ],
            true,
        );
    }
    if capped {
        let cap_b = builder.plane(frame.origin, scale(frame.axis, -1.0), frame.reference);
        let cap_t = builder.plane(
            frame_point(frame, 0.0, 0.0, height),
            frame.axis,
            frame.reference,
        );
        builder.face(
            &cap_b,
            Sense::Forward,
            &[vec![(bottom, Sense::Reversed)]],
            true,
        );
        builder.face(&cap_t, Sense::Forward, &[vec![(top, Sense::Forward)]], true);
        return builder.finish(BodyKind::Solid);
    }
    builder.finish(BodyKind::Sheet)
}

fn cone_frustum(spec: BandSpec, r0: f64, r1: f64, height: f64) -> CadIr {
    let BandSpec {
        frame,
        sense,
        seamed,
        seam_u,
        capped,
    } = spec;
    let mut builder = Builder::new();
    let (su, cu) = seam_u.sin_cos();
    let low = builder.vertex(frame_point(frame, r0 * cu, r0 * su, 0.0));
    let high = builder.vertex(frame_point(frame, r1 * cu, r1 * su, height));
    let bottom = builder.circle(
        frame.origin,
        frame.axis,
        frame_dir(frame, cu, su, 0.0),
        r0,
        &low,
    );
    let top = builder.circle(
        frame_point(frame, 0.0, 0.0, height),
        frame.axis,
        frame_dir(frame, cu, su, 0.0),
        r1,
        &high,
    );
    let half_angle = ((r1 - r0) / height).atan();
    let cone = builder.cone(frame, r0, half_angle);
    if seamed {
        let seam = builder.line(&low, &high);
        builder.face(
            &cone,
            sense,
            &[vec![
                (bottom.clone(), Sense::Forward),
                (seam.clone(), Sense::Forward),
                (top.clone(), Sense::Reversed),
                (seam, Sense::Reversed),
            ]],
            true,
        );
    } else {
        builder.face(
            &cone,
            sense,
            &[
                vec![(bottom.clone(), Sense::Forward)],
                vec![(top.clone(), Sense::Reversed)],
            ],
            true,
        );
    }
    if capped {
        let cap_b = builder.plane(frame.origin, scale(frame.axis, -1.0), frame.reference);
        let cap_t = builder.plane(
            frame_point(frame, 0.0, 0.0, height),
            frame.axis,
            frame.reference,
        );
        builder.face(
            &cap_b,
            Sense::Forward,
            &[vec![(bottom, Sense::Reversed)]],
            true,
        );
        builder.face(&cap_t, Sense::Forward, &[vec![(top, Sense::Forward)]], true);
        return builder.finish(BodyKind::Solid);
    }
    builder.finish(BodyKind::Sheet)
}

fn sphere_band(
    frame: Frame,
    radius: f64,
    z: f64,
    sense: Sense,
    seamed: bool,
    seam_u: f64,
    capped: bool,
) -> CadIr {
    let mut builder = Builder::new();
    let rim = (radius * radius - z * z).sqrt();
    let lat = (z / radius).asin();
    let (su, cu) = seam_u.sin_cos();
    let low = builder.vertex(frame_point(frame, rim * cu, rim * su, -z));
    let high = builder.vertex(frame_point(frame, rim * cu, rim * su, z));
    let lower = builder.circle(
        frame_point(frame, 0.0, 0.0, -z),
        frame.axis,
        frame_dir(frame, cu, su, 0.0),
        rim,
        &low,
    );
    let upper = builder.circle(
        frame_point(frame, 0.0, 0.0, z),
        frame.axis,
        frame_dir(frame, cu, su, 0.0),
        rim,
        &high,
    );
    let sphere = builder.sphere(frame, radius);
    if seamed {
        let meridian = Circle {
            frame: Frame {
                origin: frame.origin,
                axis: frame_dir(frame, su, -cu, 0.0),
                reference: frame_dir(frame, cu, su, 0.0),
            },
            radius,
        };
        let seam = builder.arc(meridian, [-lat, lat], &low, &high);
        builder.face(
            &sphere,
            sense,
            &[vec![
                (lower.clone(), Sense::Forward),
                (seam.clone(), Sense::Forward),
                (upper.clone(), Sense::Reversed),
                (seam, Sense::Reversed),
            ]],
            false,
        );
    } else {
        builder.face(
            &sphere,
            sense,
            &[
                vec![(lower.clone(), Sense::Forward)],
                vec![(upper.clone(), Sense::Reversed)],
            ],
            false,
        );
    }
    if capped {
        let cap_b = builder.plane(
            frame_point(frame, 0.0, 0.0, -z),
            scale(frame.axis, -1.0),
            frame.reference,
        );
        let cap_t = builder.plane(frame_point(frame, 0.0, 0.0, z), frame.axis, frame.reference);
        builder.face(
            &cap_b,
            Sense::Forward,
            &[vec![(lower, Sense::Reversed)]],
            true,
        );
        builder.face(
            &cap_t,
            Sense::Forward,
            &[vec![(upper, Sense::Forward)]],
            true,
        );
        return builder.finish(BodyKind::Solid);
    }
    builder.finish(BodyKind::Sheet)
}

#[test]
fn torus_outer_band_seam_preserves_centroid_and_complement_box() {
    let major = 10.0;
    let minor = 3.0;
    let z_up = Frame::z_up([0.0; 3]);
    let expected_area = TAU * minor * (major * PI + 2.0 * minor);
    let expected_volume = (2.0 * PI * minor / 3.0)
        * (2.0 * major * major + 1.5 * PI * major * minor + 2.0 * minor * minor);

    for (frame_name, frame) in [("z_up", z_up), ("tilted", tilted_frame())] {
        for sense in [Sense::Forward, Sense::Reversed] {
            let unseamed = torus_band(
                BandSpec {
                    frame,
                    sense,
                    seamed: false,
                    seam_u: 0.0,
                    capped: false,
                },
                major,
                minor,
                true,
            );
            for seam_u in [0.0, 1.234, FRAC_PI_2, -0.789] {
                let seamed = torus_band(
                    BandSpec {
                        frame,
                        sense,
                        seamed: true,
                        seam_u,
                        capped: false,
                    },
                    major,
                    minor,
                    true,
                );
                assert_open_invariant(
                    &unseamed,
                    &seamed,
                    &format!("torus outer {frame_name} {sense:?} u={seam_u}"),
                );
                if frame_name == "z_up" && sense == Sense::Forward {
                    let f_rep = measure(&seamed, &faces());
                    let b_rep = measure(&seamed, &Selection::default());
                    let fm = only_face(&f_rep).measures();
                    let bm = only_body(&b_rep);
                    close(first_scalar(fm.area()), expected_area, "expected area");
                    close(
                        first_scalar(bm.volume().as_ref().expect("volume")),
                        expected_volume,
                        "expected volume",
                    );
                    close_arr(
                        first_point(bm.centroid().as_ref().expect("centroid")),
                        [0.0, 0.0, 0.0],
                        "expected centroid",
                    );
                    let ((lo, hi), comp) = box_bounds(fm.bbox());
                    close_arr(lo, [-13.0, -13.0, -3.0], "outer min");
                    close_arr(hi, [13.0, 13.0, 3.0], "outer max");
                    let (clo, chi) = comp.expect("complement box");
                    close_arr(clo, [-10.0, -10.0, -3.0], "inner comp min");
                    close_arr(chi, [10.0, 10.0, 3.0], "inner comp max");
                }
            }
        }
    }
}

#[test]
fn torus_inner_band_and_elbow_seam_invariance() {
    let major = 10.0;
    let minor = 3.0;
    let z_up = Frame::z_up([0.0; 3]);
    let unseamed = torus_band(
        BandSpec {
            frame: z_up,
            sense: Sense::Forward,
            seamed: false,
            seam_u: 0.0,
            capped: false,
        },
        major,
        minor,
        false,
    );
    for seam_u in [0.0, 1.234] {
        let seamed = torus_band(
            BandSpec {
                frame: z_up,
                sense: Sense::Forward,
                seamed: true,
                seam_u,
                capped: false,
            },
            major,
            minor,
            false,
        );
        assert_open_invariant(&unseamed, &seamed, &format!("torus inner u={seam_u}"));
        let f_rep = measure(&seamed, &faces());
        let ((lo, hi), comp) = box_bounds(only_face(&f_rep).measures().bbox());
        close_arr(lo, [-10.0, -10.0, -3.0], "inner min");
        close_arr(hi, [10.0, 10.0, 3.0], "inner max");
        let (clo, chi) = comp.expect("complement box");
        close_arr(clo, [-13.0, -13.0, -3.0], "outer comp min");
        close_arr(chi, [13.0, 13.0, 3.0], "outer comp max");
    }

    let elbow_u = torus_elbow(major, minor, 1.0, false);
    let elbow_s = torus_elbow(major, minor, 1.0, true);
    assert_open_invariant(&elbow_u, &elbow_s, "torus elbow parallel seam");

    let reverse_torus = |mut ir: CadIr| {
        for surface in &mut ir.geometry.surfaces {
            if let cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Torus(torus),
            ) = &surface.geometry
            {
                let reversed =
                    cadmpeg_ir::geometry::analytic::TorusSurface::with_parameter_frame_reversed(
                        torus.center(),
                        *torus.frame(),
                        torus.major_radius(),
                        torus.minor_radius(),
                        true,
                    );
                surface.geometry = cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Torus(reversed),
                );
            }
        }
        ir
    };
    let rev_u = reverse_torus(torus_band(
        BandSpec {
            frame: z_up,
            sense: Sense::Forward,
            seamed: false,
            seam_u: 0.0,
            capped: false,
        },
        major,
        minor,
        true,
    ));
    for seam_u in [0.0, 1.234] {
        let rev_s = reverse_torus(torus_band(
            BandSpec {
                frame: z_up,
                sense: Sense::Forward,
                seamed: true,
                seam_u,
                capped: false,
            },
            major,
            minor,
            true,
        ));
        assert_open_invariant(&rev_u, &rev_s, &format!("torus reversed u={seam_u}"));
    }
}

#[test]
fn torus_closed_solids_are_seam_invariant() {
    let major = 10.0;
    let minor = 3.0;
    let unseamed_capped = torus_band(
        BandSpec {
            frame: Frame::z_up([0.0; 3]),
            sense: Sense::Forward,
            seamed: false,
            seam_u: 0.0,
            capped: true,
        },
        major,
        minor,
        true,
    );
    for seam_u in [0.0, 1.234] {
        let seamed_capped = torus_band(
            BandSpec {
                frame: Frame::z_up([0.0; 3]),
                sense: Sense::Forward,
                seamed: true,
                seam_u,
                capped: true,
            },
            major,
            minor,
            true,
        );
        assert_solid_invariant(
            &unseamed_capped,
            &seamed_capped,
            &format!("torus capped u={seam_u}"),
        );
    }

    let whole_u = whole_torus(major, minor, false);
    let whole_s = whole_torus(major, minor, true);
    assert_solid_invariant(&whole_u, &whole_s, "whole torus seams");
}

#[test]
fn cylinder_cone_and_sphere_are_seam_invariant() {
    let z_up = Frame::z_up([0.0; 3]);
    let tilted = tilted_frame();
    for (frame_name, frame) in [("z_up", z_up), ("tilted", tilted)] {
        for sense in [Sense::Forward, Sense::Reversed] {
            let cyl_u = cylinder_band(frame, 8.0, 20.0, sense, false, 0.0, false);
            let cone_u = cone_frustum(
                BandSpec {
                    frame,
                    sense,
                    seamed: false,
                    seam_u: 0.0,
                    capped: false,
                },
                5.0,
                10.0,
                15.0,
            );
            let sph_u = sphere_band(frame, 10.0, 6.0, sense, false, 0.0, false);
            for seam_u in [0.0, 1.234] {
                let cyl_s = cylinder_band(frame, 8.0, 20.0, sense, true, seam_u, false);
                assert_open_invariant(
                    &cyl_u,
                    &cyl_s,
                    &format!("cylinder {frame_name} {sense:?} u={seam_u}"),
                );
                let cone_s = cone_frustum(
                    BandSpec {
                        frame,
                        sense,
                        seamed: true,
                        seam_u,
                        capped: false,
                    },
                    5.0,
                    10.0,
                    15.0,
                );
                assert_open_invariant(
                    &cone_u,
                    &cone_s,
                    &format!("cone {frame_name} {sense:?} u={seam_u}"),
                );
                let sph_s = sphere_band(frame, 10.0, 6.0, sense, true, seam_u, false);
                assert_open_invariant(
                    &sph_u,
                    &sph_s,
                    &format!("sphere {frame_name} {sense:?} u={seam_u}"),
                );
            }
        }
    }

    let cyl_su = cylinder_band(z_up, 8.0, 20.0, Sense::Forward, false, 0.0, true);
    let cone_su = cone_frustum(
        BandSpec {
            frame: z_up,
            sense: Sense::Forward,
            seamed: false,
            seam_u: 0.0,
            capped: true,
        },
        5.0,
        10.0,
        15.0,
    );
    let sph_su = sphere_band(z_up, 10.0, 6.0, Sense::Forward, false, 0.0, true);
    for seam_u in [0.0, 1.234] {
        let cyl_ss = cylinder_band(z_up, 8.0, 20.0, Sense::Forward, true, seam_u, true);
        assert_solid_invariant(&cyl_su, &cyl_ss, &format!("cylinder solid u={seam_u}"));
        let cone_ss = cone_frustum(
            BandSpec {
                frame: z_up,
                sense: Sense::Forward,
                seamed: true,
                seam_u,
                capped: true,
            },
            5.0,
            10.0,
            15.0,
        );
        assert_solid_invariant(&cone_su, &cone_ss, &format!("cone solid u={seam_u}"));
        let sph_ss = sphere_band(z_up, 10.0, 6.0, Sense::Forward, true, seam_u, true);
        assert_solid_invariant(&sph_su, &sph_ss, &format!("sphere solid u={seam_u}"));
    }

    let sph_f = measure(
        &sphere_band(z_up, 10.0, 6.0, Sense::Forward, true, 0.0, false),
        &faces(),
    );
    let ((lo, hi), comp) = box_bounds(only_face(&sph_f).measures().bbox());
    close_arr(lo, [-10.0, -10.0, -6.0], "sphere band min");
    close_arr(hi, [10.0, 10.0, 6.0], "sphere band max");
    let (clo, chi) = comp.expect("sphere complement box");
    close_arr(clo, [-8.0, -8.0, -10.0], "sphere comp min");
    close_arr(chi, [8.0, 8.0, 10.0], "sphere comp max");
}
