// SPDX-License-Identifier: Apache-2.0
//! Body rows: counts, shells and closure, area, volume, centroid, length,
//! box and orientation.

mod volume;

use crate::FastMap;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{Body, Sense, Shell};

use crate::cached_values::Placement;
use crate::failure::Outcome;
use volume::{Member, VolumeInput};

use crate::aggregate::{BoxUnion, ReadingSum};
use crate::boundary::EdgeGeometry;
use crate::edges::box_value;
use crate::face::FaceResult;
use crate::geom::Aabb;
use crate::owners::Owners;
use crate::reason::{CaveatCode, UnavailableReason};
use crate::report::{
    BodyBox, BodyMeasures, BodyOrientation, CaveatCount, ShellMeasures, ShellRole, StatusTally,
};
use crate::tolerance::model_tolerance;
use crate::value::{
    measured, BoxKind, BoxValue, Candidate, Errors, Method, Quantity, Scalar, Unavailable, Unit,
};

const LISTED_OPEN_EDGES: usize = 16;

pub(crate) struct BodyInput<'a, 'ir> {
    pub(crate) owners: &'a Owners<'a, 'ir>,
    pub(crate) faces: &'a FastMap<&'ir str, FaceResult<'ir>>,
    pub(crate) edges: &'a FastMap<&'ir str, EdgeGeometry<'ir>>,
    pub(crate) origins: &'a FastMap<&'ir str, Point3>,
    pub(crate) placements: &'a FastMap<&'ir str, Outcome<Placement>>,
    pub(crate) density: Option<crate::body::Density>,
}

pub(crate) fn shell_closed<'ir>(
    owners: &Owners<'_, 'ir>,
    faces: &FastMap<&'ir str, FaceResult<'ir>>,
    edges: &FastMap<&'ir str, EdgeGeometry<'_>>,
    shell: &'ir Shell,
) -> bool {
    !owners.stated_shell_faces(&shell.id).is_empty()
        && closure(owners, faces, edges, shell).closed()
}

impl<'a> BodyInput<'a, '_> {
    pub(crate) fn row(&self, body: &Body) -> BodyMeasures {
        let id = body.id.as_str();
        let face_ids: Vec<&str> = self.owners.body_faces(id).collect();
        let edge_ids: Vec<&str> = self.owners.body_edges(id).collect();
        let mut surface_kinds = BTreeMap::new();
        let mut area = ReadingSum::new();
        let mut caveats: BTreeMap<CaveatCode, BTreeSet<&str>> = BTreeMap::new();
        for face in &face_ids {
            let Some(result) = self.faces.get(face) else {
                continue;
            };
            *surface_kinds.entry(result.row.carrier.kind).or_insert(0) += 1;
            area.add(face, "area", &result.row.measures.area);
            for caveat in &result.row.caveats {
                caveats.entry(caveat.code).or_default().insert(face);
            }
        }
        let area = (!face_ids.is_empty()).then(|| area.finish(Unit::SquareMillimeter, id));
        let length = (face_ids.is_empty() && !edge_ids.is_empty()).then(|| {
            let mut sum = ReadingSum::new();
            for edge in &edge_ids {
                let Some(geometry) = self.edges.get(edge) else {
                    continue;
                };
                let quantity = match &geometry.length {
                    Ok(length) => measured(
                        Scalar::new(length.value),
                        Unit::Millimeter,
                        length.method,
                        Errors::new(length.numeric_error, 2.0 * geometry.tau),
                        edge,
                    ),
                    Err(missing) => missing.quantity(),
                };
                sum.add(edge, "length", &quantity);
            }
            sum.finish(Unit::Millimeter, id)
        });
        let bbox = self.bbox(id, &face_ids, &edge_ids);
        let vertex_box = self.vertex_box(body);
        let mut shells = self.shells(body);
        let caveats = caveats
            .into_iter()
            .map(|(code, faces)| CaveatCount {
                code,
                category: code.category(),
                faces: faces.len(),
            })
            .collect();
        let complete = self.owners.complete_body_shells(&body.id).is_some();
        let volume = (!face_ids.is_empty() && complete).then(|| {
            let placement = self.placements.get(id);
            let handedness = handedness(placement);
            let placement_term = |dimension: u8, value: f64| match &placement {
                Some(Ok(placement)) => placement.model_term(dimension, value),
                _ => 0.0,
            };
            let diagonal = match &bbox {
                Quantity::Measured(bbox) => Ok(std::iter::once(bbox.value())
                    .chain(bbox.candidates().iter().map(Candidate::value))
                    .map(|value| value.min.get().distance(value.max.get()))
                    .fold(0.0, f64::max)),
                Quantity::Unavailable(unavailable) => self
                    .members(body)
                    .iter()
                    .map(|member| member.result.reading_boxes().copied().reduce(Aabb::union))
                    .collect::<Option<Vec<_>>>()
                    .and_then(|boxes| boxes.into_iter().reduce(Aabb::union))
                    .map(|union| union.diagonal())
                    .ok_or_else(|| {
                        Unavailable::aggregate(
                            unavailable.category(),
                            id,
                            format!(
                                "the body's box, which bounds its model uncertainty, is unavailable: {}",
                                unavailable.message()
                            ),
                        )
                    }),
            };
            let input = VolumeInput {
                id,
                members: self.members(body),
                shells: shells
                    .iter()
                    .map(|shell| (shell.closed, shell.role == ShellRole::Outer))
                    .collect(),
                origin: self
                    .origins
                    .get(id)
                    .copied()
                    .unwrap_or(Point3::new(0.0, 0.0, 0.0)),
                handedness,
                diagonal,
                placement: &placement_term,
                density: self.density,
            };
            input.measure()
        });
        let (volume, centroid, area_centroid, mass, orientation) = match volume {
            Some(volume) => {
                for (shell, value) in shells.iter_mut().zip(volume.shell_volumes) {
                    shell.volume = value;
                }
                (
                    Some(volume.volume),
                    Some(volume.centroid),
                    volume.area_centroid,
                    Some(volume.mass),
                    volume.orientation,
                )
            }
            None => (
                None,
                None,
                None,
                None,
                BodyOrientation {
                    consistent: None,
                    inconsistent: Vec::new(),
                    mixed: Vec::new(),
                    unconfirmed: Vec::new(),
                    conflict: Vec::new(),
                    closure_flux: None,
                },
            ),
        };
        let mut row = BodyMeasures {
            body: id.to_owned(),
            placement: crate::report::RowPlacement::Model {},
            name: body.name.clone(),
            kind: body.kind,
            visible: body.visible,
            faces: face_ids.len(),
            surface_kinds,
            edges: edge_ids.len(),
            vertices: self.owners.body_vertex_count(id),
            shells,
            area,
            volume,
            centroid,
            second_moments: mass.as_ref().map(|mass| mass.second_moments.clone()),
            principal_moments: mass.as_ref().map(|mass| mass.principal_moments.clone()),
            principal_axes: mass.as_ref().map(|mass| mass.principal_axes.clone()),
            mass: mass.as_ref().and_then(|mass| mass.mass.clone()),
            inertia: mass.and_then(|mass| mass.inertia),
            area_centroid,
            length,
            bbox,
            vertex_box,
            orientation,
            caveats,
            status: crate::report::RowStatus::Measured,
        };
        let mut tally = StatusTally::default();
        row.visit(&mut tally);
        row.status = tally.status();
        row
    }

    pub(crate) fn volume_conflict(&self, body: &Body) -> Option<VolumeConflict> {
        let shells = self.shells(body);
        if shells.is_empty() {
            return None;
        }
        let id = body.id.as_str();
        let placement = self.placements.get(id);
        let no_term = |_: u8, _: f64| 0.0;
        let input = VolumeInput {
            id,
            members: self.members(body),
            shells: shells
                .iter()
                .map(|shell| (shell.closed, shell.role == ShellRole::Outer))
                .collect(),
            origin: self
                .origins
                .get(id)
                .copied()
                .unwrap_or(Point3::new(0.0, 0.0, 0.0)),
            handedness: handedness(placement),
            diagonal: Err(Unavailable::new(
                UnavailableReason::AggregateMemberUnavailable,
                Some(id),
                "the conflict check reads no model uncertainty",
            )),
            placement: &no_term,
            density: None,
        };
        let failure = input.conflict()?;
        let mut related = failure.related;
        if let Some(shell) = failure.shell.and_then(|position| shells.get(position)) {
            related.push(shell.shell.clone());
        }
        Some(VolumeConflict {
            reason: failure.reason,
            message: failure.message,
            related,
        })
    }

    pub(crate) fn boxes(&self, body: &Body) -> BodyBox {
        let id = body.id.as_str();
        let face_ids: Vec<&str> = self.owners.body_faces(id).collect();
        let edge_ids: Vec<&str> = self.owners.body_edges(id).collect();
        BodyBox {
            body: id.to_owned(),
            bbox: self.bbox(id, &face_ids, &edge_ids),
            vertex_box: self.vertex_box(body),
        }
    }

    fn bbox(&self, id: &str, faces: &[&str], edges: &[&str]) -> Quantity<BoxValue> {
        let mut union = BoxUnion::new();
        if faces.is_empty() {
            for edge in edges {
                let Some(geometry) = self.edges.get(edge) else {
                    continue;
                };
                match &geometry.bbox {
                    Ok(curve_box) => union.include(
                        curve_box.aabb,
                        BoxKind::Tight,
                        Some(curve_box.aabb),
                        Errors::new(curve_box.numeric_error, geometry.tau),
                    ),
                    Err(missing) => {
                        let unavailable: Unavailable<BoxValue> = missing.unavailable();
                        union.miss(edge, &unavailable);
                    }
                }
            }
        } else {
            for face in faces {
                if let Some(result) = self.faces.get(face) {
                    union.add(face, &result.row.measures.bbox);
                }
            }
        }
        union.finish(Some(id), "the body has no bounded member")
    }

    fn vertex_box(&self, body: &Body) -> Option<Quantity<BoxValue>> {
        let id = body.id.as_str();
        let points = self.owners.body_vertex_points(id);
        let (first, rest) = points.split_first()?;
        let placement = match self.placements.get(id) {
            Some(Ok(placement)) => *placement,
            Some(Err(missing)) => return Some(missing.quantity()),
            None => Placement::identity(),
        };
        let mut aabb = Aabb::of_point(placement.point(*first));
        for point in rest {
            aabb.include(placement.point(*point));
        }
        let tau = model_tolerance(
            self.owners.ir.tolerances.linear.get(),
            self.owners.body_vertex_tolerance(id),
        );
        Some(measured(
            box_value(aabb, BoxKind::Tight, None),
            Unit::Millimeter,
            Method::ClosedForm,
            Errors::new(0.0, tau),
            id,
        ))
    }

    fn members(&self, body: &Body) -> Vec<Member<'a>> {
        let mut members = Vec::new();
        let mut position = 0;
        let Some(regions) = self.owners.complete_body_shells(&body.id) else {
            return members;
        };
        for shells in regions {
            for shell_id in shells {
                let Some(shell) = self.owners.shell(shell_id.as_str()) else {
                    continue;
                };
                for face in self.owners.stated_shell_faces(&shell.id) {
                    if let Some((id, result)) = self.faces.get_key_value(face.id.as_str()) {
                        members.push(Member {
                            id,
                            shell: position,
                            result,
                        });
                    }
                }
                position += 1;
            }
        }
        members
    }

    fn shells(&self, body: &Body) -> Vec<ShellMeasures> {
        let mut rows = Vec::new();
        let Some(regions) = self.owners.complete_body_shells(&body.id) else {
            return rows;
        };
        for shells in regions {
            for (position, shell_id) in shells.iter().enumerate() {
                let Some(shell) = self.owners.shell(shell_id.as_str()) else {
                    continue;
                };
                let Closure {
                    open,
                    natural_edge_faces,
                } = closure(self.owners, self.faces, self.edges, shell);
                rows.push(ShellMeasures {
                    shell: shell_id.as_str().to_owned(),
                    role: if position == 0 {
                        ShellRole::Outer
                    } else {
                        ShellRole::Void
                    },
                    closed: !self.owners.stated_shell_faces(&shell.id).is_empty()
                        && open.is_empty()
                        && natural_edge_faces.is_empty(),
                    open_edges: open
                        .iter()
                        .take(LISTED_OPEN_EDGES)
                        .map(|edge| (*edge).to_owned())
                        .collect(),
                    open_edge_count: open.len(),
                    natural_edge_faces,
                    volume: None,
                });
            }
        }
        rows
    }
}

pub(crate) struct VolumeConflict {
    pub(crate) reason: crate::reason::UnavailableReason,
    pub(crate) message: String,
    pub(crate) related: Vec<String>,
}

fn handedness<E>(placement: Option<&Result<Placement, E>>) -> f64 {
    match placement {
        Some(Ok(placement)) if placement.reflection => -1.0,
        _ => 1.0,
    }
}

pub(crate) struct Closure<'ir> {
    pub(crate) open: Vec<&'ir str>,
    pub(crate) natural_edge_faces: Vec<String>,
}

impl Closure<'_> {
    pub(crate) fn closed(&self) -> bool {
        self.open.is_empty() && self.natural_edge_faces.is_empty()
    }
}

/// The edges with several uses in one sense that bound a face the shell states
/// twice: two faces on one surface with the same edges in the same senses.
fn repeated_face_edges<'ir>(
    owners: &Owners<'_, 'ir>,
    uses: &BTreeMap<&'ir str, (usize, usize)>,
    mut boundaries: Vec<(Vec<(&'ir str, bool)>, &'ir str)>,
) -> BTreeSet<&'ir str> {
    let several = |edge: &str| {
        uses.get(edge)
            .is_some_and(|(forward, reversed)| *forward > 1 || *reversed > 1)
    };
    boundaries.retain(|(boundary, _)| boundary.iter().any(|(edge, _)| several(edge)));
    boundaries.sort_unstable();
    let same_surface = |a: &str, b: &str| {
        a == b
            || matches!(
                (owners.surface(a), owners.surface(b)),
                (Some(a), Some(b)) if a.geometry == b.geometry
            )
    };
    boundaries
        .chunk_by(|(a, _), (b, _)| a == b)
        .filter(|faces| {
            faces.iter().enumerate().any(|(index, (_, surface))| {
                faces[index + 1..]
                    .iter()
                    .any(|(_, other)| same_surface(surface, other))
            })
        })
        .flat_map(|faces| faces[0].0.iter().map(|(edge, _)| *edge))
        .filter(|edge| several(edge))
        .collect()
}

/// The closure of a shell: every edge its coedges use, except degenerate
/// edges, is used by as many of them in each sense, and no face's region
/// reaches a natural domain edge. A solid that touches itself along an edge
/// uses it twice in each sense; a shell that states a face twice does so too,
/// and its edges stay open.
pub(crate) fn closure<'ir>(
    owners: &Owners<'_, 'ir>,
    faces: &FastMap<&'ir str, FaceResult<'_>>,
    edges: &FastMap<&'ir str, EdgeGeometry<'_>>,
    shell: &Shell,
) -> Closure<'ir> {
    let mut uses: BTreeMap<&'ir str, (usize, usize)> = BTreeMap::new();
    let mut boundaries = Vec::new();
    let mut natural_edge_faces = Vec::new();
    for face in owners.stated_shell_faces(&shell.id) {
        if faces
            .get(face.id.as_str())
            .is_some_and(|result| result.natural)
        {
            natural_edge_faces.push(face.id.as_str().to_owned());
        }
        let mut boundary = Vec::new();
        for loop_id in face.loops.stated() {
            let Some(face_loop) = owners.loop_(loop_id.as_str()) else {
                continue;
            };
            for coedge in face_loop.coedges() {
                let Some(coedge) = owners.coedge(coedge.as_str()) else {
                    continue;
                };
                boundary.push((coedge.edge.as_str(), coedge.sense == Sense::Forward));
                let entry = uses.entry(coedge.edge.as_str()).or_insert((0, 0));
                match coedge.sense {
                    Sense::Forward => entry.0 += 1,
                    Sense::Reversed => entry.1 += 1,
                }
            }
        }
        boundary.sort_unstable();
        boundaries.push((boundary, face.surface.as_str()));
    }
    let repeated = repeated_face_edges(owners, &uses, boundaries);
    let open = uses
        .iter()
        .filter(|(edge, (forward, reversed))| {
            let degenerate = edges.get(*edge).is_some_and(|geometry| geometry.degenerate);
            !degenerate && (forward != reversed || repeated.contains(*edge))
        })
        .map(|(edge, _)| *edge)
        .collect();
    Closure {
        open,
        natural_edge_faces,
    }
}

/// A material density in kilograms per cubic metre: finite and positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Density(f64);

impl Density {
    /// The density `kilograms_per_cubic_metre`, absent unless it is finite
    /// and positive.
    #[must_use]
    pub fn new(kilograms_per_cubic_metre: f64) -> Option<Self> {
        (kilograms_per_cubic_metre.is_finite() && kilograms_per_cubic_metre > 0.0)
            .then_some(Self(kilograms_per_cubic_metre))
    }

    /// The density in kilograms per cubic metre.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}
