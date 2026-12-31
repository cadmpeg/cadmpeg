// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic ISO 14739-1 `FileStructureGeometry` (`306`) bitstream
//! builders for Wave 305 exact B-rep unit and integration tests.

use crate::geometry::{
    PRC_TYPE_ASM_FILE_STRUCTURE_EXTRA_GEOMETRY, PRC_TYPE_ASM_FILE_STRUCTURE_GEOMETRY,
    PRC_TYPE_CRV_CIRCLE, PRC_TYPE_CRV_ELLIPSE, PRC_TYPE_CRV_LINE, PRC_TYPE_CRV_NURBS,
    PRC_TYPE_CRV_POLY_LINE, PRC_TYPE_SURF_CONE, PRC_TYPE_SURF_CYLINDER, PRC_TYPE_SURF_NURBS,
    PRC_TYPE_SURF_PLANE, PRC_TYPE_SURF_SPHERE, PRC_TYPE_SURF_TORUS, PRC_TYPE_TOPO_BREP_DATA,
    PRC_TYPE_TOPO_BREP_DATA_COMPRESS, PRC_TYPE_TOPO_COEDGE, PRC_TYPE_TOPO_CONNEX,
    PRC_TYPE_TOPO_CONTEXT, PRC_TYPE_TOPO_EDGE, PRC_TYPE_TOPO_FACE, PRC_TYPE_TOPO_LOOP,
    PRC_TYPE_TOPO_MULTIPLE_VERTEX, PRC_TYPE_TOPO_SHELL, PRC_TYPE_TOPO_SINGLE_WIRE_BODY,
    PRC_TYPE_TOPO_UNIQUE_VERTEX, PRC_TYPE_TOPO_WIRE_EDGE,
};
use crate::globals::PRC_TYPE_MISC_CARTESIAN_TRANSFORMATION_3D;
use crate::test_support::BitWriter;

pub(crate) fn write_geom_header(w: &mut BitWriter, schema_entries: &[(u32, &[u32])]) {
    w.write_schema_entries(schema_entries);
    w.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_GEOMETRY);
}

pub(crate) fn build_non_empty_extra_geom() -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_u32(0); // schema_entry_count
    w.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_EXTRA_GEOMETRY);
    w.write_u32(1); // supplemental payload count
    w.write_u32(PRC_TYPE_TOPO_CONTEXT);
    w.finish()
}

pub(crate) fn write_cartesian_transform(
    w: &mut BitWriter,
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    scale: [f64; 3],
) {
    w.write_u32(PRC_TYPE_MISC_CARTESIAN_TRANSFORMATION_3D);
    w.write_u32(0); // behaviour
    w.write_vec3(origin);
    w.write_vec3(x_axis);
    w.write_vec3(y_axis);
    w.write_vec3(scale);
}

pub(crate) fn write_uv_domain(w: &mut BitWriter, u_min: f64, u_max: f64, v_min: f64, v_max: f64) {
    w.write_double(u_min);
    w.write_double(u_max);
    w.write_double(v_min);
    w.write_double(v_max);
}

pub(crate) fn write_topo_context_header(
    w: &mut BitWriter,
    tolerance: f64,
    scale: f64,
    body_count: u32,
) {
    w.write_u32(PRC_TYPE_TOPO_CONTEXT);
    w.write_u32(0); // behaviour
    w.write_double(tolerance); // granularity
    w.write_double(tolerance); // tolerance
    w.write_bit(false); // have_smallest_face_thickness
    w.write_double(scale);
    w.write_u32(body_count);
}

pub(crate) fn write_unique_vertex(w: &mut BitWriter, p: [f64; 3], tol: Option<f64>) {
    w.write_u32(PRC_TYPE_TOPO_UNIQUE_VERTEX);
    w.write_vec3(p);
    match tol {
        Some(t) => {
            w.write_bit(true);
            w.write_double(t);
        }
        None => w.write_bit(false),
    }
}

pub(crate) fn write_multiple_vertex(w: &mut BitWriter, pts: &[[f64; 3]], tol: Option<f64>) {
    w.write_u32(PRC_TYPE_TOPO_MULTIPLE_VERTEX);
    w.write_u32(u32::try_from(pts.len()).unwrap());
    for &p in pts {
        w.write_vec3(p);
    }
    match tol {
        Some(t) => {
            w.write_bit(true);
            w.write_double(t);
        }
        None => w.write_bit(false),
    }
}

pub(crate) fn write_line_curve_3d(w: &mut BitWriter, p0: [f64; 3], p1: [f64; 3]) -> f64 {
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let dz = p1[2] - p0[2];
    let len = (dx * dx + dy * dy + dz * dz).sqrt();
    let dir = [dx / len, dy / len, dz / len];
    // Pick an arbitrary orthogonal y_axis.
    let ref_up = if dir[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let y_raw = [
        ref_up[1] * dir[2] - ref_up[2] * dir[1],
        ref_up[2] * dir[0] - ref_up[0] * dir[2],
        ref_up[0] * dir[1] - ref_up[1] * dir[0],
    ];
    let y_len = (y_raw[0] * y_raw[0] + y_raw[1] * y_raw[1] + y_raw[2] * y_raw[2]).sqrt();
    let y_axis = [y_raw[0] / y_len, y_raw[1] / y_len, y_raw[2] / y_len];
    w.write_u32(PRC_TYPE_CRV_LINE);
    w.write_double(0.0);
    w.write_double(len);
    w.write_bit(true);
    write_cartesian_transform(w, p0, dir, y_axis, [1.0, 1.0, 1.0]);
    len
}

pub(crate) fn write_circle_curve_3d(
    w: &mut BitWriter,
    center: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    radius: f64,
    interval: [f64; 2],
) {
    w.write_u32(PRC_TYPE_CRV_CIRCLE);
    w.write_double(interval[0]);
    w.write_double(interval[1]);
    w.write_bit(true);
    write_cartesian_transform(w, center, x_axis, y_axis, [1.0, 1.0, 1.0]);
    w.write_double(radius);
}

pub(crate) fn write_line_curve_2d(
    w: &mut BitWriter,
    origin: [f64; 2],
    direction: [f64; 2],
    interval: [f64; 2],
) {
    w.write_u32(PRC_TYPE_CRV_LINE);
    w.write_double(interval[0]);
    w.write_double(interval[1]);
    w.write_double(origin[0]);
    w.write_double(origin[1]);
    w.write_double(direction[0]);
    w.write_double(direction[1]);
}

pub(crate) fn write_plane_surface(
    w: &mut BitWriter,
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    domain: [f64; 4],
) {
    w.write_u32(PRC_TYPE_SURF_PLANE);
    write_uv_domain(w, domain[0], domain[1], domain[2], domain[3]);
    w.write_bit(true);
    write_cartesian_transform(w, origin, x_axis, y_axis, [1.0, 1.0, 1.0]);
}

pub(crate) fn write_line_edge_coedge(
    w: &mut BitWriter,
    p0: [f64; 3],
    p1: [f64; 3],
    orientation_with_loop: bool,
) {
    w.write_u32(PRC_TYPE_TOPO_COEDGE);
    w.write_u32(PRC_TYPE_TOPO_EDGE);
    w.write_bit(true); // curve_3d
    let _len = write_line_curve_3d(w, p0, p1);
    w.write_bit(true); // vertex_start
    write_unique_vertex(w, p0, None);
    w.write_bit(true); // vertex_end
    write_unique_vertex(w, p1, None);
    w.write_bit(false); // edge tolerance
    w.write_bit(false); // no explicit uv_curve (analytic projection fallback)
    w.write_bit(orientation_with_loop);
    w.write_bit(orientation_with_loop);
}

/// Writes an exact closed 6-face planar `BrepData` box `[0, w] × [0, d] × [0, h]`.
type BoxFaceDef = ([f64; 3], [f64; 3], [f64; 3], [usize; 4]);

pub(crate) fn write_box_solid_body(writer: &mut BitWriter, width: f64, depth: f64, height: f64) {
    let c = [
        [0.0, 0.0, 0.0],
        [width, 0.0, 0.0],
        [width, depth, 0.0],
        [0.0, depth, 0.0],
        [0.0, 0.0, height],
        [width, 0.0, height],
        [width, depth, height],
        [0.0, depth, height],
    ];
    let faces: [BoxFaceDef; 6] = [
        // Bottom (-Z)
        (
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [0, 3, 2, 1],
        ),
        // Top (+Z)
        (
            [0.0, 0.0, height],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [4, 5, 6, 7],
        ),
        // Front (-Y)
        (
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0, 1, 5, 4],
        ),
        // Back (+Y)
        (
            [0.0, depth, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [2, 3, 7, 6],
        ),
        // Left (-X)
        (
            [0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [3, 0, 4, 7],
        ),
        // Right (+X)
        (
            [width, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1, 2, 6, 5],
        ),
    ];

    writer.write_u32(PRC_TYPE_TOPO_BREP_DATA);
    writer.write_u32(1); // 1 connex
    writer.write_u32(PRC_TYPE_TOPO_CONNEX);
    writer.write_u32(1); // 1 shell
    writer.write_u32(PRC_TYPE_TOPO_SHELL);
    writer.write_bit(true); // shell_is_closed
    writer.write_u32(6); // 6 faces

    for (origin, x_axis, y_axis, corners) in faces {
        writer.write_u32(PRC_TYPE_TOPO_FACE);
        write_plane_surface(writer, origin, x_axis, y_axis, [-10.0, 10.0, -10.0, 10.0]);
        writer.write_bit(false); // have_surface_trim_domain
        writer.write_bit(true); // orientation_surface_with_shell
        writer.write_optional_u32(Some(0)); // outer_loop_index
        writer.write_u32(1); // 1 loop
        writer.write_u32(PRC_TYPE_TOPO_LOOP);
        writer.write_bit(true); // orientation_with_surface
        writer.write_u32(4); // 4 coedges
        for i in 0..4 {
            let p0 = c[corners[i]];
            let p1 = c[corners[(i + 1) % 4]];
            write_line_edge_coedge(writer, p0, p1, true);
        }
    }
}

/// Writes an exact closed 3-face analytic `BrepData` cylinder solid along `+Z`.
pub(crate) fn write_cylinder_solid_body(writer: &mut BitWriter, radius: f64, height: f64) {
    let tau = std::f64::consts::TAU;
    let p_bot = [radius, 0.0, 0.0];
    let p_top = [radius, 0.0, height];

    writer.write_u32(PRC_TYPE_TOPO_BREP_DATA);
    writer.write_u32(1);
    writer.write_u32(PRC_TYPE_TOPO_CONNEX);
    writer.write_u32(1);
    writer.write_u32(PRC_TYPE_TOPO_SHELL);
    writer.write_bit(true); // closed solid
    writer.write_u32(3); // bottom cap, top cap, cylinder side

    // Face 0: Bottom planar cap (z = 0, outward normal -Z)
    writer.write_u32(PRC_TYPE_TOPO_FACE);
    write_plane_surface(
        writer,
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, -1.0, 0.0],
        [-radius, radius, -radius, radius],
    );
    writer.write_bit(false);
    writer.write_bit(true);
    writer.write_optional_u32(Some(0));
    writer.write_u32(1);
    writer.write_u32(PRC_TYPE_TOPO_LOOP);
    writer.write_bit(true);
    writer.write_u32(1);
    writer.write_u32(PRC_TYPE_TOPO_COEDGE);
    writer.write_u32(PRC_TYPE_TOPO_EDGE);
    writer.write_bit(true);
    write_circle_curve_3d(
        writer,
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, -1.0, 0.0],
        radius,
        [0.0, tau],
    );
    writer.write_bit(true);
    write_unique_vertex(writer, p_bot, None);
    writer.write_bit(true);
    write_unique_vertex(writer, p_bot, None);
    writer.write_bit(false);
    writer.write_bit(false); // analytic projection onto bottom plane
    writer.write_bit(true);
    writer.write_bit(true);

    // Face 1: Top planar cap (z = height, outward normal +Z)
    writer.write_u32(PRC_TYPE_TOPO_FACE);
    write_plane_surface(
        writer,
        [0.0, 0.0, height],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [-radius, radius, -radius, radius],
    );
    writer.write_bit(false);
    writer.write_bit(true);
    writer.write_optional_u32(Some(0));
    writer.write_u32(1);
    writer.write_u32(PRC_TYPE_TOPO_LOOP);
    writer.write_bit(true);
    writer.write_u32(1);
    writer.write_u32(PRC_TYPE_TOPO_COEDGE);
    writer.write_u32(PRC_TYPE_TOPO_EDGE);
    writer.write_bit(true);
    write_circle_curve_3d(
        writer,
        [0.0, 0.0, height],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        radius,
        [0.0, tau],
    );
    writer.write_bit(true);
    write_unique_vertex(writer, p_top, None);
    writer.write_bit(true);
    write_unique_vertex(writer, p_top, None);
    writer.write_bit(false);
    writer.write_bit(false);
    writer.write_bit(true);
    writer.write_bit(true);

    // Face 2: Cylindrical side surface with explicit UV pcurves
    writer.write_u32(PRC_TYPE_TOPO_FACE);
    writer.write_u32(PRC_TYPE_SURF_CYLINDER);
    write_uv_domain(writer, 0.0, tau, 0.0, height);
    writer.write_bit(true);
    write_cartesian_transform(
        writer,
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    writer.write_double(radius);
    writer.write_bit(false);
    writer.write_bit(true);
    writer.write_optional_u32(Some(0));
    writer.write_u32(1);
    writer.write_u32(PRC_TYPE_TOPO_LOOP);
    writer.write_bit(true);
    writer.write_u32(4);

    // Coedge 0: bottom circle CCW (0 -> tau, v = 0)
    writer.write_u32(PRC_TYPE_TOPO_COEDGE);
    writer.write_u32(PRC_TYPE_TOPO_EDGE);
    writer.write_bit(true);
    write_circle_curve_3d(
        writer,
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        radius,
        [0.0, tau],
    );
    writer.write_bit(true);
    write_unique_vertex(writer, p_bot, None);
    writer.write_bit(true);
    write_unique_vertex(writer, p_bot, None);
    writer.write_bit(false);
    writer.write_bit(true); // explicit UV line
    write_line_curve_2d(writer, [0.0, 0.0], [1.0, 0.0], [0.0, tau]);
    writer.write_bit(true);
    writer.write_bit(true);

    // Coedge 1: seam line up (u = tau, v = 0 -> height)
    writer.write_u32(PRC_TYPE_TOPO_COEDGE);
    writer.write_u32(PRC_TYPE_TOPO_EDGE);
    writer.write_bit(true);
    write_line_curve_3d(writer, p_bot, p_top);
    writer.write_bit(true);
    write_unique_vertex(writer, p_bot, None);
    writer.write_bit(true);
    write_unique_vertex(writer, p_top, None);
    writer.write_bit(false);
    writer.write_bit(true);
    write_line_curve_2d(writer, [tau, 0.0], [0.0, 1.0], [0.0, height]);
    writer.write_bit(true);
    writer.write_bit(true);

    // Coedge 2: top circle CW (tau -> 0, v = height)
    writer.write_u32(PRC_TYPE_TOPO_COEDGE);
    writer.write_u32(PRC_TYPE_TOPO_EDGE);
    writer.write_bit(true);
    write_circle_curve_3d(
        writer,
        [0.0, 0.0, height],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        radius,
        [0.0, tau],
    );
    writer.write_bit(true);
    write_unique_vertex(writer, p_top, None);
    writer.write_bit(true);
    write_unique_vertex(writer, p_top, None);
    writer.write_bit(false);
    writer.write_bit(true);
    write_line_curve_2d(writer, [0.0, height], [1.0, 0.0], [0.0, tau]);
    writer.write_bit(false);
    writer.write_bit(false);

    // Coedge 3: seam line down (u = 0, v = height -> 0)
    writer.write_u32(PRC_TYPE_TOPO_COEDGE);
    writer.write_u32(PRC_TYPE_TOPO_EDGE);
    writer.write_bit(true);
    write_line_curve_3d(writer, p_bot, p_top);
    writer.write_bit(true);
    write_unique_vertex(writer, p_bot, None);
    writer.write_bit(true);
    write_unique_vertex(writer, p_top, None);
    writer.write_bit(false);
    writer.write_bit(true);
    write_line_curve_2d(writer, [0.0, 0.0], [0.0, 1.0], [0.0, height]);
    writer.write_bit(false);
    writer.write_bit(false);
}

/// Writes an open sheet body containing one face on the caller-supplied surface.
pub(crate) fn write_single_face_sheet_header(
    writer: &mut BitWriter,
    write_surface: impl FnOnce(&mut BitWriter),
    write_loop_coedges: impl FnOnce(&mut BitWriter),
    coedge_count: u32,
) {
    writer.write_u32(PRC_TYPE_TOPO_BREP_DATA);
    writer.write_u32(1);
    writer.write_u32(PRC_TYPE_TOPO_CONNEX);
    writer.write_u32(1);
    writer.write_u32(PRC_TYPE_TOPO_SHELL);
    writer.write_bit(false); // open sheet
    writer.write_u32(1);
    writer.write_u32(PRC_TYPE_TOPO_FACE);
    write_surface(writer);
    writer.write_bit(false);
    writer.write_bit(true);
    writer.write_optional_u32(Some(0));
    writer.write_u32(1);
    writer.write_u32(PRC_TYPE_TOPO_LOOP);
    writer.write_bit(true);
    writer.write_u32(coedge_count);
    write_loop_coedges(writer);
}

pub(crate) fn write_cone_sheet_body(writer: &mut BitWriter, r0: f64, semi_angle: f64, h: f64) {
    let tau = std::f64::consts::TAU;
    let r1 = r0 + h * semi_angle.tan();
    write_single_face_sheet_header(
        writer,
        |w| {
            w.write_u32(PRC_TYPE_SURF_CONE);
            write_uv_domain(w, 0.0, tau, 0.0, h);
            w.write_bit(true);
            write_cartesian_transform(
                w,
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 1.0],
            );
            w.write_double(semi_angle);
            w.write_double(r0);
        },
        |w| {
            w.write_u32(PRC_TYPE_TOPO_COEDGE);
            w.write_u32(PRC_TYPE_TOPO_EDGE);
            w.write_bit(true);
            write_circle_curve_3d(
                w,
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                r0,
                [0.0, tau],
            );
            w.write_bit(true);
            write_multiple_vertex(w, &[[r0, 0.0, 0.0], [r0, 0.0, 0.0]], Some(1.0e-5));
            w.write_bit(true);
            write_unique_vertex(w, [r0, 0.0, 0.0], None);
            w.write_bit(false);
            w.write_bit(false);
            w.write_bit(true);
            w.write_bit(true);

            w.write_u32(PRC_TYPE_TOPO_COEDGE);
            w.write_u32(PRC_TYPE_TOPO_EDGE);
            w.write_bit(true);
            write_circle_curve_3d(
                w,
                [0.0, 0.0, h],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                r1,
                [0.0, tau],
            );
            w.write_bit(true);
            write_unique_vertex(w, [r1, 0.0, h], None);
            w.write_bit(true);
            write_unique_vertex(w, [r1, 0.0, h], None);
            w.write_bit(false);
            w.write_bit(false);
            w.write_bit(false);
            w.write_bit(false);
        },
        2,
    );
}

pub(crate) fn write_sphere_sheet_body(writer: &mut BitWriter, radius: f64) {
    let tau = std::f64::consts::TAU;
    let frac = std::f64::consts::FRAC_PI_4;
    let r_eq = radius * frac.cos();
    let z_eq = radius * frac.sin();
    write_single_face_sheet_header(
        writer,
        |w| {
            w.write_u32(PRC_TYPE_SURF_SPHERE);
            write_uv_domain(w, 0.0, tau, -frac, frac);
            w.write_bit(false);
            w.write_double(radius);
        },
        |w| {
            w.write_u32(PRC_TYPE_TOPO_COEDGE);
            w.write_u32(PRC_TYPE_TOPO_EDGE);
            w.write_bit(true);
            write_circle_curve_3d(
                w,
                [0.0, 0.0, z_eq],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                r_eq,
                [0.0, tau],
            );
            w.write_bit(true);
            write_unique_vertex(w, [r_eq, 0.0, z_eq], None);
            w.write_bit(true);
            write_unique_vertex(w, [r_eq, 0.0, z_eq], None);
            w.write_bit(false);
            w.write_bit(false);
            w.write_bit(true);
            w.write_bit(true);
        },
        1,
    );
}

pub(crate) fn write_torus_sheet_body(writer: &mut BitWriter, major: f64, minor: f64) {
    let tau = std::f64::consts::TAU;
    write_single_face_sheet_header(
        writer,
        |w| {
            w.write_u32(PRC_TYPE_SURF_TORUS);
            write_uv_domain(w, 0.0, tau, 0.0, tau);
            w.write_bit(false);
            w.write_double(major);
            w.write_double(minor);
        },
        |w| {
            w.write_u32(PRC_TYPE_TOPO_COEDGE);
            w.write_u32(PRC_TYPE_TOPO_EDGE);
            w.write_bit(true);
            write_circle_curve_3d(
                w,
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                major + minor,
                [0.0, tau],
            );
            w.write_bit(true);
            write_unique_vertex(w, [major + minor, 0.0, 0.0], None);
            w.write_bit(true);
            write_unique_vertex(w, [major + minor, 0.0, 0.0], None);
            w.write_bit(false);
            w.write_bit(false);
            w.write_bit(true);
            w.write_bit(true);
        },
        1,
    );
}

pub(crate) fn write_nurbs_sheet_body(writer: &mut BitWriter, rational: bool) {
    let poles = [
        [[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]],
        [[10.0, 0.0, 0.0], [10.0, 10.0, 2.0]],
    ];
    let knots = [0.0, 0.0, 1.0, 1.0];
    let weights = [[1.0, 1.0], [1.0, 2.0]];

    write_single_face_sheet_header(
        writer,
        |w| {
            w.write_u32(PRC_TYPE_SURF_NURBS);
            write_uv_domain(w, 0.0, 1.0, 0.0, 1.0);
            w.write_bit(false);
            w.write_bit(rational);
            w.write_u32(1); // u_degree
            w.write_u32(1); // v_degree
            w.write_u32(2); // u_count
            w.write_u32(2); // v_count
            w.write_u32(4); // u_knots
            for k in knots {
                w.write_double(k);
            }
            w.write_u32(4); // v_knots
            for k in knots {
                w.write_double(k);
            }
            for (ui, row) in poles.iter().enumerate() {
                for (vi, &p) in row.iter().enumerate() {
                    w.write_vec3(p);
                    if rational {
                        w.write_double(weights[ui][vi]);
                    }
                }
            }
        },
        |w| {
            // Single rational/polynomial 3D NURBS curve edge + 2D NURBS pcurve
            w.write_u32(PRC_TYPE_TOPO_COEDGE);
            w.write_u32(PRC_TYPE_TOPO_EDGE);
            w.write_bit(true);
            w.write_u32(PRC_TYPE_CRV_NURBS);
            w.write_double(0.0);
            w.write_double(1.0);
            w.write_bit(false);
            w.write_bit(rational);
            w.write_u32(1);
            w.write_u32(2);
            w.write_u32(4);
            for k in knots {
                w.write_double(k);
            }
            w.write_vec3([0.0, 0.0, 0.0]);
            if rational {
                w.write_double(1.0);
            }
            w.write_vec3([10.0, 0.0, 0.0]);
            if rational {
                w.write_double(1.0);
            }
            w.write_bit(true);
            write_unique_vertex(w, [0.0, 0.0, 0.0], None);
            w.write_bit(true);
            write_unique_vertex(w, [10.0, 0.0, 0.0], None);
            w.write_bit(false);
            w.write_bit(true); // explicit 2D NURBS pcurve
            w.write_u32(PRC_TYPE_CRV_NURBS);
            w.write_double(0.0);
            w.write_double(1.0);
            w.write_bit(rational);
            w.write_u32(1);
            w.write_u32(2);
            w.write_u32(4);
            for k in knots {
                w.write_double(k);
            }
            w.write_double(0.0);
            w.write_double(0.0);
            if rational {
                w.write_double(1.0);
            }
            w.write_double(1.0);
            w.write_double(0.0);
            if rational {
                w.write_double(1.0);
            }
            w.write_bit(true);
            w.write_bit(true);
        },
        1,
    );
}

pub(crate) fn write_single_wire_body(writer: &mut BitWriter) {
    writer.write_u32(PRC_TYPE_TOPO_SINGLE_WIRE_BODY);
    writer.write_u32(3); // line, ellipse, polyline
                         // Wire 0: line
    writer.write_u32(PRC_TYPE_TOPO_WIRE_EDGE);
    let _len = write_line_curve_3d(writer, [0.0, 0.0, 0.0], [5.0, 0.0, 0.0]);
    writer.write_bit(false);
    // Wire 1: ellipse
    writer.write_u32(PRC_TYPE_TOPO_WIRE_EDGE);
    writer.write_u32(PRC_TYPE_CRV_ELLIPSE);
    writer.write_double(0.0);
    writer.write_double(std::f64::consts::PI);
    writer.write_bit(true);
    write_cartesian_transform(
        writer,
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 1.0, 1.0],
    );
    writer.write_double(4.0);
    writer.write_double(2.0);
    writer.write_bit(false);
    // Wire 2: polyline
    writer.write_u32(PRC_TYPE_TOPO_WIRE_EDGE);
    writer.write_u32(PRC_TYPE_CRV_POLY_LINE);
    writer.write_double(0.0);
    writer.write_double(1.0);
    writer.write_bit(false);
    writer.write_u32(3);
    for p in [[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [3.0, 2.0, 1.0]] {
        writer.write_vec3(p);
    }
    writer.write_bit(true);
    writer.write_double(0.0);
    writer.write_double(1.0);
}

pub(crate) fn write_compressed_brep_body(writer: &mut BitWriter) {
    writer.write_u32(PRC_TYPE_TOPO_BREP_DATA_COMPRESS);
}
