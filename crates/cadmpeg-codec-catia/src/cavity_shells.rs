// SPDX-License-Identifier: Apache-2.0
//! Void shells of a solid, from the side that their display triangles face.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{RegionId, ShellId};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::Annotations;

use crate::closed_shell::{ClosedShell, Triangle};
use crate::families::standard::shell_gauge::face_triangle_map;

struct Component<'a> {
    shell: usize,
    region: usize,
    closed: ClosedShell<'a>,
}

pub(crate) fn nest(ir: &mut CadIr, annotations: &mut Annotations) -> Result<usize, CodecError> {
    let (voids, unresolved) = nested_voids(ir)?;
    if voids.is_empty() {
        return Ok(unresolved);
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
    Ok(unresolved)
}

type NestedVoids = (Vec<(usize, usize, usize)>, usize);

fn nested_voids(ir: &CadIr) -> Result<NestedVoids, CodecError> {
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
        return Ok((Vec::new(), 0));
    }
    let triangles = face_triangle_map(ir);
    let shells = geometry
        .shells
        .iter()
        .enumerate()
        .map(|(index, shell)| (&shell.id, index))
        .collect::<HashMap<_, _>>();
    let mut groups = HashMap::<&ShellId, Option<Vec<Cow<'_, [Triangle]>>>>::new();
    for face in &geometry.faces {
        let known = groups
            .entry(&face.shell)
            .or_insert_with(|| Some(Vec::new()));
        match triangles.get(&face.id) {
            Some(group) => {
                if let Some(known) = known {
                    known.push(Cow::Borrowed(group.as_slice()));
                }
            }
            None => *known = None,
        }
    }
    let mut voids = Vec::new();
    let mut unresolved = 0_usize;
    let mut overflow = false;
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
                let Some(faces) = groups.remove(id)? else {
                    match unresolved.checked_add(1) {
                        Some(next) => unresolved = next,
                        None => overflow = true,
                    }
                    return None;
                };
                Some(Component {
                    shell: *shells.get(id)?,
                    region,
                    closed: ClosedShell::new(faces)?,
                })
            })
            .collect::<Vec<_>>();
        if overflow {
            return Err(CodecError::malformed(
                "CATIA unresolved shell count overflow",
            ));
        }
        let (exteriors, inward): (Vec<_>, Vec<_>) = closed
            .iter()
            .partition(|component| component.closed.volume() > 0.0);
        for void in inward {
            let around = exteriors
                .iter()
                .map(|exterior| (&exterior.closed, exterior.region));
            if let Some(exterior) = void.closed.shells_around(around).next() {
                voids.push((void.shell, void.region, exterior));
            }
        }
    }
    Ok((voids, unresolved))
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

    fn nested(ir: &mut CadIr) -> (Vec<Vec<usize>>, usize) {
        let unresolved = super::nest(ir, &mut Annotations::default()).expect("nest shells");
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
        (
            ir.geometry
                .regions
                .iter()
                .map(|region| region.stated_shells().map(place).collect())
                .collect(),
            unresolved,
        )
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
        assert_eq!(nested(&mut ir), (vec![vec![1, 2], vec![3, 0], vec![4]], 0));
    }

    #[test]
    fn a_void_that_touches_the_box_of_its_exterior_within_the_rounding_joins_it() {
        let shapes = [
            ShellShape::Box {
                min: [0.0; 3],
                max: [20.0; 3],
                cavity: false,
            },
            ShellShape::Box {
                min: [4.0, 4.0, 4.0],
                max: [9.0, 9.0, 20.000_001],
                cavity: true,
            },
        ];
        let mut ir = component_regions(&shapes);
        attach_loop_mesh(&mut ir);
        assert_eq!(nested(&mut ir), (vec![vec![0, 1]], 0));
    }

    #[test]
    fn a_shell_without_an_exterior_or_triangles_keeps_its_region() {
        let apart = [cube(0.0, 2.0, false), cube(5.0, 6.0, true)];
        let mut ir = component_regions(&apart);
        attach_loop_mesh(&mut ir);
        assert_eq!(nested(&mut ir), (vec![vec![0], vec![1]], 0));

        let mut ir = component_regions(&[cube(0.0, 9.0, false), cube(5.0, 6.0, true)]);
        assert_eq!(nested(&mut ir), (vec![vec![0], vec![1]], 2));
    }

    #[test]
    fn bind_and_orient_reports_shell_without_triangles() {
        let mut ir = component_regions(&[cube(0.0, 9.0, false), cube(5.0, 6.0, true)]);
        let mut losses = Vec::new();
        crate::test_support::with_service_context(|ctx| {
            crate::mesh_owner::bind_and_orient(
                ctx,
                &mut ir,
                &mut Annotations::default(),
                &mut losses,
                &crate::face_family::FaceFamilies::default(),
            )
        })
        .expect("bind and orient");
        let loss = losses
            .iter()
            .find(|loss| {
                loss.code == crate::loss::CatiaLossCode::TopologyShellSideUnresolved.kind()
            })
            .expect("unresolved shell-side loss");
        assert_eq!(loss.count, Some(2));
    }
}
