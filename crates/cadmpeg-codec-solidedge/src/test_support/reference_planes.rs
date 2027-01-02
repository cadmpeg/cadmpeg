// SPDX-License-Identifier: Apache-2.0

use super::{
    arc_body, cluster_and_map, document, navigator_body, profile_2d_body, profile_body, put_reals,
    put_words, type_table, Object, ProfileFrame,
};

pub(crate) fn reference_plane_document(normal: [f64; 3], length: usize) -> Vec<u8> {
    let mut bytes = vec![0; 526 - 8];
    put_reals(&mut bytes, 13, &[0.025, 0.0, 0.0]);
    put_reals(&mut bytes, 37, &normal);
    put_words(&mut bytes, 430, &[0x10, 0x8000_0000, 0]);
    put_words(&mut bytes, 466, &[1]);
    put_words(&mut bytes, 494, &[2]);
    put_words(&mut bytes, 522, &[3]);
    let mut objects: Vec<_> = (1..=3)
        .map(|id| Object {
            id,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        })
        .collect();
    objects.push(Object {
        id: 20,
        form: 0,
        flags: 0,
        body: bytes[..length - 8].to_vec(),
    });
    objects.push(Object {
        id: 5000,
        form: 1,
        flags: 0,
        body: navigator_body([1, 2, 3], &[20]),
    });
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", super::cluster_table(&[0])),
        (
            "PSMtypetable",
            type_table(&["ReferencePlaneObject", "CLSID_JMFeatureNavigator"], &[]),
        ),
    ])
}

const NAME_COUNT: usize = 371;
const NAME_END: usize = 398;

fn counted_function() -> Vec<u8> {
    let name = b"JMCreateReferencePlane\0";
    let mut bytes = 23_u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(name);
    bytes
}

/// One object of a document with driven reference planes.
pub(crate) enum PlanePart {
    /// A plane with its stored point in metres, normal and x axis, and its
    /// construction slots, each by its offset after the function name.
    Plane {
        point: [f64; 3],
        normal: [f64; 3],
        x_axis: [f64; 3],
        slots: Vec<(usize, u32)>,
    },
    Double(f64),
    Dimension(f64),
    /// A planar face: a point and the outward normal.
    Face([f64; 3], [f64; 3]),
    /// A straight edge of one metre: its start and direction.
    Edge([f64; 3], [f64; 3]),
    Vertex([f64; 3]),
    Profile(ProfileFrame, u32),
    ProfileList(Vec<u32>),
    Arc(f64, f64, f64),
    Line,
    /// An object that stands for an element of another document.
    ExternalSource,
    /// An offset record at distance zero from a projected `source` to `result`.
    Projection {
        source: u32,
        result: u32,
    },
    RawPlane(Vec<u8>),
    RawProxy(Vec<u8>),
}

pub(crate) fn plane_proxy_body(class: [u8; 6], kind: Option<u8>, reals: &[f64]) -> Vec<u8> {
    let mut body = vec![0; 16];
    put_words(&mut body, 15, &[1]);
    body.extend_from_slice(&class);
    body.extend_from_slice(&[0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
    body.extend(kind);
    for real in reals {
        body.extend_from_slice(&real.to_le_bytes());
    }
    body
}

fn plane_body(point: [f64; 3], normal: [f64; 3], x_axis: [f64; 3]) -> Vec<u8> {
    let mut body = vec![0; 85 - 8];
    put_reals(&mut body, 13, &point);
    put_reals(&mut body, 37, &normal);
    put_reals(&mut body, 61, &x_axis);
    body
}

/// A document whose base planes are the objects 1 (XY), 2 (YZ) and 3 (XZ), and
/// whose navigator lists the planes of `parts` in order.
pub(crate) fn driven_planes_document(parts: &[(u32, PlanePart)]) -> Vec<u8> {
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let mut objects: Vec<_> = [(z, x), (x, y), ([0.0, -1.0, 0.0], x)]
        .into_iter()
        .zip(1..)
        .map(|((normal, x_axis), id)| Object {
            id,
            form: 0,
            flags: 0,
            body: plane_body([0.0; 3], normal, x_axis),
        })
        .collect();
    let mut listed = Vec::new();
    for (id, part) in parts {
        let (form, body) = match part {
            PlanePart::Plane {
                point,
                normal,
                x_axis,
                slots,
            } => {
                listed.push(*id);
                let body = driven_plane_body(*point, *normal, *x_axis, slots);
                (0, body)
            }
            PlanePart::Double(value) => (2, value.to_le_bytes().to_vec()),
            PlanePart::Dimension(value) => {
                let mut body = vec![0; 466 - 8];
                put_words(&mut body, 144, &[1, 0x2a]);
                put_words(&mut body, 198, &[0x2a]);
                put_reals(&mut body, 202, &[*value]);
                (3, body)
            }
            PlanePart::Face(point, normal) => {
                let reference = if normal[0].abs() < 0.5 { x } else { y };
                let reals = [*point, *normal, reference].concat();
                let class = [0x76, 0xe3, 0xfe, 0x7c, 0x16, 0x3a];
                (4, plane_proxy_body(class, Some(14), &reals))
            }
            PlanePart::Edge(start, direction) => {
                let mut reals = [*start, *direction].concat();
                reals.extend([0.0, 1.0]);
                let class = [0x74, 0x0c, 0x54, 0x25, 0x15, 0x3a];
                (4, plane_proxy_body(class, Some(3), &reals))
            }
            PlanePart::Line => {
                let mut body = vec![0; 42 - 8];
                put_reals(&mut body, 10, &[0.0, 0.0, 0.008, 0.0]);
                (8, body)
            }
            PlanePart::ExternalSource => (10, vec![0; 64 - 8]),
            PlanePart::Projection { source, result } => {
                let mut body = vec![0; 54 - 8];
                put_words(&mut body, 8, &[1]);
                put_words(&mut body, 32, &[1]);
                put_words(&mut body, 40, &[*source, *result]);
                (9, body)
            }
            PlanePart::RawPlane(body) => {
                listed.push(*id);
                (0, body.clone())
            }
            PlanePart::RawProxy(body) => (4, body.clone()),
            PlanePart::Profile(frame, list) => {
                listed.push(*id);
                (5, profile_body(frame, *list, 0))
            }
            PlanePart::ProfileList(members) => (6, profile_2d_body(members)),
            PlanePart::Arc(radius, start, end) => {
                (7, arc_body(&[0.0, 0.0, *radius, *start, *end], 1))
            }
            PlanePart::Vertex(point) => (
                4,
                plane_proxy_body([0x72, 0xc7, 0xd4, 0x1d, 0x15, 0x3a], None, point),
            ),
        };
        objects.push(Object {
            id: *id,
            form,
            flags: 0,
            body,
        });
    }
    objects.push(Object {
        id: 5000,
        form: 1,
        flags: 0,
        body: navigator_body([1, 2, 3], &listed),
    });
    let (cluster, map) = cluster_and_map(&objects);
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMFeatureNavigator",
        "Double Value Object",
        "CLSID_JDim",
        "CLSID_JMTopologyProxy",
        "CLSID_JProfile",
        "CLSID_JProfile2d",
        "CLSID_JArc2d",
        "CLSID_JLine2d",
        "CLSID_JOffsetCns2d",
        "CLSID_JExtRefObject",
    ];
    document(&[
        ("PSMclustertable", super::cluster_table(&[0])),
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMtypetable", type_table(&classes, &[])),
    ])
}

pub(crate) fn driven_plane_body(
    point: [f64; 3],
    normal: [f64; 3],
    x_axis: [f64; 3],
    slots: &[(usize, u32)],
) -> Vec<u8> {
    let mut body = plane_body(point, normal, x_axis);
    body.resize(NAME_END + 336 - 8, 0);
    body[NAME_COUNT - 8..NAME_END - 8].copy_from_slice(&counted_function());
    for after in [12, 40, 68, 96, 124, 152, 180, 208, 236, 264] {
        put_words(&mut body, NAME_END + after - 8, &[0x10, 0x8000_0000, 0]);
    }
    for (after, value) in slots {
        put_words(&mut body, NAME_END + after, &[*value]);
    }
    body
}
