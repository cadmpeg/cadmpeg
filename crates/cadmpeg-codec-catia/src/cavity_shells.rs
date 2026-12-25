// SPDX-License-Identifier: Apache-2.0
//! Void shells of a solid, from the side that their display triangles face.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{RegionId, ShellId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::shell_volume::ShellVolume;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::Annotations;

use crate::families::standard::shell_gauge::{face_triangle_map, Triangle};

/// Part of a full turn that the triangles of a closed shell cover, seen from a
/// point inside it. From a point outside it they cover nothing.
const INSIDE_TURN: f64 = 0.5;

struct ClosedShell<'a> {
    shell: usize,
    region: usize,
    groups: Vec<&'a [Triangle]>,
    volume: f64,
    bounds: [[f64; 3]; 2],
}

/// Give each void shell to the region whose exterior encloses it.
///
/// A family that joins faces by their edges states one region for each closed
/// shell. A shell of a solid whose display triangles enclose a negative volume
/// bounds a void, and the smallest exterior around it is the boundary of its
/// material.
pub(crate) fn nest(ir: &mut CadIr, annotations: &mut Annotations) {
    let voids = nested_voids(ir);
    if voids.is_empty() {
        return;
    }
    let mut removed = HashSet::new();
    for (void, own, exterior) in voids {
        let region = ir.geometry.regions[exterior].id.clone();
        let shell = &mut ir.geometry.shells[void];
        shell.region = region;
        let id = shell.id.clone();
        ir.geometry.regions[exterior].push_shell(id);
        removed.insert(ir.geometry.regions[own].id.clone());
    }
    ir.geometry
        .regions
        .retain(|region| !removed.contains(&region.id));
    let removed = removed.iter().map(RegionId::as_str).collect::<HashSet<_>>();
    annotations.retain_entities(|id| !removed.contains(id));
}

/// The shell, its region, and the region of its exterior, for each void shell
/// that is the only shell of its region.
fn nested_voids(ir: &CadIr) -> Vec<(usize, usize, usize)> {
    let geometry = &ir.geometry;
    let mut regions = HashMap::<_, Vec<usize>>::new();
    for (index, region) in geometry.regions.iter().enumerate() {
        regions.entry(&region.body).or_default().push(index);
    }
    let bodies = geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .filter_map(|body| regions.remove(&body.id))
        .filter(|regions| regions.len() > 1)
        .collect::<Vec<_>>();
    if bodies.is_empty() {
        return Vec::new();
    }
    let triangles = face_triangle_map(ir);
    let shells = geometry
        .shells
        .iter()
        .enumerate()
        .map(|(index, shell)| (&shell.id, index))
        .collect::<HashMap<_, _>>();
    let mut groups = HashMap::<&ShellId, Option<Vec<&[Triangle]>>>::new();
    for face in &geometry.faces {
        let known = groups
            .entry(&face.shell)
            .or_insert_with(|| Some(Vec::new()));
        match triangles.get(&face.id) {
            Some(group) => {
                if let Some(known) = known {
                    known.push(group);
                }
            }
            None => *known = None,
        }
    }
    let mut voids = Vec::new();
    for body in bodies {
        let closed = body
            .into_iter()
            .filter_map(|region| {
                let stated = &geometry.regions[region];
                let mut listed = stated.stated_shells();
                let (Some(id), None, None) = (listed.next(), listed.next(), &stated.unstated)
                else {
                    return None;
                };
                closed_shell(*shells.get(id)?, region, groups.remove(id)??)
            })
            .collect::<Vec<_>>();
        for void in closed.iter().filter(|shell| shell.volume < 0.0) {
            let Some(point) = void.point() else {
                continue;
            };
            let exterior = closed
                .iter()
                .filter(|shell| shell.volume > 0.0 && shell.encloses(void, point))
                .min_by(|left, right| left.volume.total_cmp(&right.volume));
            if let Some(exterior) = exterior {
                voids.push((void.shell, void.region, exterior.region));
            }
        }
    }
    voids
}

fn closed_shell<'a>(
    shell: usize,
    region: usize,
    groups: Vec<&'a [Triangle]>,
) -> Option<ClosedShell<'a>> {
    let mut volume = ShellVolume::default();
    let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    for triangle in groups.iter().copied().flatten() {
        let ring = triangle.map(|[x, y, z]| Point3::new(x, y, z)).to_vec();
        volume.add_face(&[ring], None)?;
        for corner in triangle {
            for axis in 0..3 {
                bounds[0][axis] = bounds[0][axis].min(corner[axis]);
                bounds[1][axis] = bounds[1][axis].max(corner[axis]);
            }
        }
    }
    (!volume.is_flat()).then_some(ClosedShell {
        shell,
        region,
        groups,
        volume: volume.signed()?,
        bounds,
    })
}

impl ClosedShell<'_> {
    fn triangles(&self) -> impl Iterator<Item = &Triangle> {
        self.groups.iter().copied().flatten()
    }

    /// The middle of the largest triangle: a cavity can touch the exterior at
    /// a corner or an edge.
    fn point(&self) -> Option<Point3> {
        self.triangles()
            .map(|triangle| {
                let [a, b, c] = triangle.map(|[x, y, z]| Point3::new(x, y, z));
                let area = b.vector_from(a).cross(c.vector_from(a)).norm();
                (area, triangle)
            })
            .max_by(|left, right| left.0.total_cmp(&right.0))
            .map(|(_, [a, b, c])| {
                let [x, y, z] = [0, 1, 2].map(|axis| (a[axis] + b[axis] + c[axis]) / 3.0);
                Point3::new(x, y, z)
            })
    }

    fn encloses(&self, inner: &Self, point: Point3) -> bool {
        let boxed = (0..3).all(|axis| {
            self.bounds[0][axis] <= inner.bounds[0][axis]
                && self.bounds[1][axis] >= inner.bounds[1][axis]
        });
        boxed && self.turn_about(point) > INSIDE_TURN
    }

    /// The solid angle of the shell at `point`, in full turns.
    fn turn_about(&self, point: Point3) -> f64 {
        let half = self
            .triangles()
            .map(|triangle| {
                let [a, b, c] = triangle.map(|[x, y, z]| Point3::new(x, y, z).vector_from(point));
                let [la, lb, lc] = [a.norm(), b.norm(), c.norm()];
                a.dot(b.cross(c))
                    .atan2(la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb)
            })
            .sum::<f64>();
        half / (2.0 * std::f64::consts::PI)
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::ids::{RegionId, ShellId};
    use cadmpeg_ir::topology::Region;
    use cadmpeg_ir::Annotations;
    use cadmpeg_test_support::polyhedron::{solids_of_shells, ShellShape};

    use crate::families::standard::shell_gauge::attach_loop_mesh;

    fn cube(low: f64, high: f64, cavity: bool) -> ShellShape {
        ShellShape::Box {
            min: [low; 3],
            max: [high; 3],
            cavity,
        }
    }

    /// One solid with one region for each shell, as a component walk states it.
    fn component_regions(shapes: &[ShellShape]) -> CadIr {
        let mut ir = solids_of_shells(&[shapes]).expect("solid");
        let body = ir.geometry.bodies[0].id.clone();
        ir.geometry.regions.clear();
        for (index, shell) in ir.geometry.shells.iter_mut().enumerate() {
            let region =
                RegionId::mint(format!("catia:test:region#{index}")).expect("region identity");
            shell.region = region.clone();
            ir.geometry
                .regions
                .push(Region::new(region, body.clone(), vec![shell.id.clone()]));
        }
        ir
    }

    /// The shells of each region after the pass, as their places in `shapes`.
    fn nested(ir: &mut CadIr) -> Vec<Vec<usize>> {
        super::nest(ir, &mut Annotations::default());
        let place = |id: &ShellId| {
            ir.geometry
                .shells
                .iter()
                .position(|shell| shell.id == *id)
                .expect("shell")
        };
        for region in &ir.geometry.regions {
            for shell in region.stated_shells() {
                assert_eq!(ir.geometry.shells[place(shell)].region, region.id);
            }
        }
        ir.geometry
            .regions
            .iter()
            .map(|region| region.stated_shells().map(place).collect())
            .collect()
    }

    #[test]
    fn a_void_joins_the_smallest_exterior_around_it() {
        let shapes = [
            cube(4.0, 5.0, true),
            cube(0.0, 20.0, false),
            cube(1.0, 9.0, true),
            cube(3.0, 7.0, false),
            cube(30.0, 40.0, false),
        ];
        let mut ir = component_regions(&shapes);
        attach_loop_mesh(&mut ir);
        assert_eq!(nested(&mut ir), [vec![1, 2], vec![3, 0], vec![4]]);
    }

    #[test]
    fn a_shell_without_an_exterior_or_triangles_keeps_its_region() {
        let apart = [cube(0.0, 2.0, false), cube(5.0, 6.0, true)];
        let mut ir = component_regions(&apart);
        attach_loop_mesh(&mut ir);
        assert_eq!(nested(&mut ir), [[0], [1]]);

        let mut ir = component_regions(&[cube(0.0, 9.0, false), cube(5.0, 6.0, true)]);
        assert_eq!(nested(&mut ir), [[0], [1]]);
    }
}
