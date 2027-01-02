// SPDX-License-Identifier: Apache-2.0
//! Body rows: counts, shells and closure, area, volume, centroid, length,
//! box and orientation.

mod volume;

use crate::FastMap;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_ir::geometry::{Curve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{Body, Coedge, Edge, EdgeCarrier, Face, Loop, Sense, Shell};
use cadmpeg_ir::CadIr;

use crate::cached_values::Placement;
use crate::canonical::Carrier;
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
use crate::tolerance::{model_tolerance, TANGENT_WITNESS_ANGLE};
use crate::value::{
    measured, BoxKind, BoxValue, Candidate, Errors, Method, Quantity, Scalar, Unavailable, Unit,
};

type FastSet<T> = std::collections::HashSet<T, FastBuildHasher>;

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

pub(crate) fn body_shells_open<'ir>(
    owners: &Owners<'_, 'ir>,
    edges: &FastMap<&'ir str, EdgeGeometry<'_>>,
    body: &Body,
) -> Option<(Vec<&'ir Shell>, BTreeSet<&'ir str>)> {
    let regions = owners.complete_body_shells(&body.id)?;
    let no_faces = crate::fast_map();
    let shells: Vec<&'ir Shell> = regions
        .into_iter()
        .flatten()
        .filter_map(|id| owners.shell(id.as_str()))
        .collect();
    let open = shells
        .iter()
        .filter(|shell| !shell_closed(owners, &no_faces, edges, shell))
        .map(|shell| shell.id.as_str())
        .collect();
    Some((shells, open))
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
                    .map(Aabb::diagonal)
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
                let shell_closure = closure(self.owners, self.faces, self.edges, shell);
                let closed =
                    !self.owners.stated_shell_faces(&shell.id).is_empty() && shell_closure.closed();
                let Closure {
                    open,
                    natural_edge_faces,
                } = shell_closure;
                rows.push(ShellMeasures {
                    shell: shell_id.as_str().to_owned(),
                    role: if position == 0 {
                        ShellRole::Outer
                    } else {
                        ShellRole::Void
                    },
                    closed,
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

/// Where along an edge the order of its faces is read, as parts of its range.
/// The ends are left out: surfaces that cross along the edge can be tangent
/// there.
const ORDER_SAMPLES: [f64; 3] = [0.25, 0.5, 0.75];

/// Whether material and empty space alternate around an edge that several
/// faces use: at each of `ORDER_SAMPLES` the faces leave it in different
/// directions, their coedge senses alternate from each to the next, and their
/// order is the same.
///
/// A face stated twice and faces tangent to each other on the same side leave
/// in one direction. Of two solids that overlap from the edge on, the senses do
/// not alternate or two faces leave in one direction. `false` also where a
/// direction has no closed form.
fn sectors_alternate<'ir>(
    owners: &Owners<'_, 'ir>,
    edge: &EdgeGeometry<'_>,
    uses: &[(&'ir Face, Sense)],
) -> bool {
    let mut orders = ORDER_SAMPLES
        .iter()
        .map(|&at| alternating_order(owners, edge, uses, at));
    let Some(Some(order)) = orders.next() else {
        return false;
    };
    orders.all(|other| other.as_ref() == Some(&order))
}

/// The positions in `uses` in the order in which the faces follow each other
/// around the edge, from the first use on. `None` unless they alternate.
fn alternating_order<'ir>(
    owners: &Owners<'_, 'ir>,
    edge: &EdgeGeometry<'_>,
    uses: &[(&'ir Face, Sense)],
    at: f64,
) -> Option<Vec<usize>> {
    let mut directions: Vec<_> = directions_around(owners, edge, uses, at)?
        .into_iter()
        .enumerate()
        .collect();
    directions.sort_by(|(_, (a, _)), (_, (b, _))| a.total_cmp(b));
    let &(_, (first, sense)) = directions.first()?;
    let next = directions
        .iter()
        .map(|&(_, direction)| direction)
        .skip(1)
        .chain([(first + TAU, sense)]);
    let alternate = directions
        .iter()
        .zip(next)
        .all(|(&(_, (angle, sense)), next)| {
            next.0 - angle > TANGENT_WITNESS_ANGLE && next.1 != sense
        });
    if !alternate {
        return None;
    }
    let start = directions.iter().position(|&(index, _)| index == 0)?;
    directions.rotate_left(start);
    Some(directions.into_iter().map(|(index, _)| index).collect())
}

/// The direction in which each face leaves the edge at the part `at` of its
/// range, as an angle around the edge, with the sense of the face's coedge.
fn directions_around<'ir>(
    owners: &Owners<'_, 'ir>,
    edge: &EdgeGeometry<'_>,
    uses: &[(&'ir Face, Sense)],
    at: f64,
) -> Option<Vec<(f64, Sense)>> {
    let curve = edge.curve.as_ref().ok()?;
    let [start, end] = *edge.interval.as_ref().ok()?;
    let (point, tangent) = curve.closed_point_and_tangent(at.mul_add(end - start, start))?;
    let tangent = tangent.unit()?;
    let mut axes = None;
    uses.iter()
        .map(|&(face, sense)| {
            let surface = owners.surface(face.surface.as_str())?;
            // Resolving any other carrier reads all of its control points.
            if !is_analytic(surface) {
                return None;
            }
            let carrier = Carrier::resolve(surface, curve.body).ok()?;
            let chart = carrier.chart().ok()?;
            let [u, v] = chart.closed_invert(point)?;
            let partials = chart.closed_partials(u, v)?;
            // An edge off the surface says nothing about its normal there.
            if partials.point.vector_from(point).norm() > edge.tau {
                return None;
            }
            let normal = partials.du.cross(partials.dv).unit()?;
            if normal.dot(tangent).abs() > TANGENT_WITNESS_ANGLE {
                return None;
            }
            // A loop runs counterclockwise around the face normal, so the face
            // lies to the left of its coedge.
            let left = normal.cross(tangent).unit()?;
            let inward = if face.sense == sense {
                left
            } else {
                left.scale(-1.0)
            };
            let (x, y) = *axes.get_or_insert((inward, tangent.cross(inward)));
            Some((inward.dot(y).atan2(inward.dot(x)), sense))
        })
        .collect()
}

fn is_analytic(surface: &Surface) -> bool {
    matches!(
        surface
            .geometry
            .solved()
            .map(SolvedSurfaceGeometry::unplaced),
        Some(
            SolvedSurfaceGeometry::Plane(_)
                | SolvedSurfaceGeometry::Cylinder(_)
                | SolvedSurfaceGeometry::Cone(_)
                | SolvedSurfaceGeometry::Sphere(_)
                | SolvedSurfaceGeometry::Torus(_)
        )
    )
}

/// The closure of a shell: every edge its coedges use, except degenerate
/// edges, is used by as many of them in each sense, and no face's region
/// reaches a natural domain edge. Around an edge with several uses in each
/// sense, along which a solid touches itself, material and empty space
/// alternate. Parts of a shell that overlap away from such an edge are not
/// looked for.
pub(crate) fn closure<'ir>(
    owners: &Owners<'_, 'ir>,
    faces: &FastMap<&'ir str, FaceResult<'_>>,
    edges: &FastMap<&'ir str, EdgeGeometry<'_>>,
    shell: &Shell,
) -> Closure<'ir> {
    let mut uses: BTreeMap<&'ir str, Vec<(&'ir Face, Sense)>> = BTreeMap::new();
    let mut natural_edge_faces = Vec::new();
    for &face in owners.stated_shell_faces(&shell.id) {
        if faces
            .get(face.id.as_str())
            .is_some_and(|result| result.natural)
        {
            natural_edge_faces.push(face.id.as_str().to_owned());
        }
        for loop_id in face.loops.stated() {
            let Some(face_loop) = owners.loop_(loop_id.as_str()) else {
                continue;
            };
            for coedge in face_loop.coedges() {
                let Some(coedge) = owners.coedge(coedge.as_str()) else {
                    continue;
                };
                uses.entry(coedge.edge.as_str())
                    .or_default()
                    .push((face, coedge.sense));
            }
        }
    }
    let open = uses
        .iter()
        .filter(|(edge, uses)| {
            let geometry = edges.get(*edge);
            let forward = uses
                .iter()
                .filter(|(_, sense)| *sense == Sense::Forward)
                .count();
            !geometry.is_some_and(|geometry| geometry.degenerate)
                && (2 * forward != uses.len()
                    || (forward > 1
                        && !geometry
                            .is_some_and(|geometry| sectors_alternate(owners, geometry, uses))))
        })
        .map(|(edge, _)| *edge)
        .collect();
    Closure {
        open,
        natural_edge_faces,
    }
}

/// Whether [`closure`] can pass over `edge` as degenerate: an edge without a
/// curve between one vertex, or a curve collapsed to a point or traversed over
/// an empty range.
fn can_be_degenerate(curves: &FastMap<&str, &Curve>, edge: &Edge) -> bool {
    let Some(curve) = edge.carrier.curve() else {
        return edge.ends.as_ref().is_none_or(|ends| ends.start == ends.end);
    };
    let empty_range = matches!(&edge.carrier, EdgeCarrier::Bounded(_, range)
        if range.endpoints()[0] == range.endpoints()[1]);
    empty_range
        || curves
            .get(curve.as_str())
            .and_then(|curve| curve.geometry.solved())
            .is_some_and(|geometry| {
                matches!(geometry.unplaced(), SolvedCurveGeometry::Degenerate(_))
            })
}

/// The shells of `shells` that topology alone shows to be open, each once, in
/// the order of their first mention: an edge that cannot be degenerate is used more often in one sense than in
/// the other. The measurement reports each of them as open, and can find more.
#[must_use]
pub fn open_shells<'ir>(
    ir: &'ir CadIr,
    shells: impl IntoIterator<Item = &'ir ShellId>,
) -> Vec<&'ir ShellId> {
    let geometry = &ir.geometry;
    let children = geometry.child_lists();
    let loops: FastMap<&str, &Loop> = geometry
        .loops
        .iter()
        .map(|lp| (lp.id.as_str(), lp))
        .collect();
    let coedges: FastMap<&str, &Coedge> = geometry
        .coedges
        .iter()
        .map(|coedge| (coedge.id.as_str(), coedge))
        .collect();
    let edges: FastMap<&str, &Edge> = geometry
        .edges
        .iter()
        .map(|edge| (edge.id.as_str(), edge))
        .collect();
    let curves: FastMap<&str, &Curve> = geometry
        .curves
        .iter()
        .map(|curve| (curve.id.as_str(), curve))
        .collect();
    let records: FastSet<&ShellId> = geometry.shells.iter().map(|shell| &shell.id).collect();
    let mut asked = FastSet::default();
    shells
        .into_iter()
        .filter(|&shell| records.contains(shell) && asked.insert(shell))
        .filter(|shell| {
            // The uses in the forward sense less those in the reversed sense.
            let mut balance: FastMap<&str, isize> = crate::fast_map();
            for coedge in children
                .stated_shell_faces(shell)
                .iter()
                .flat_map(|face| face.loops.stated())
                .filter_map(|id| loops.get(id.as_str()))
                .flat_map(|lp| lp.coedges())
                .filter_map(|id| coedges.get(id.as_str()))
            {
                *balance.entry(coedge.edge.as_str()).or_default() +=
                    if coedge.sense == Sense::Forward {
                        1
                    } else {
                        -1
                    };
            }
            balance.into_iter().any(|(id, balance)| {
                balance != 0
                    && edges
                        .get(id)
                        .is_some_and(|edge| !can_be_degenerate(&curves, edge))
            })
        })
        .collect()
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
