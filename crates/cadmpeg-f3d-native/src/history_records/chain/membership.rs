// SPDX-License-Identifier: Apache-2.0
//! Validate transition membership without materializing geometry rows.
use super::{
    any_retained_row_nonempty, check_delta_order, check_entity_membership,
    check_persistent_tags_order, check_row_delta_order, EntityMembership,
};
use crate::history_records::fast_map::FastSet;
use crate::history_records::{
    AsmHistoricalEntityDelta, AsmHistoricalRow, AsmHistoricalRowDelta, AsmHistoricalTransition,
    AsmTransitionError,
};

#[derive(Default)]
pub(super) struct Memberships {
    bodies: FastSet<i64>,
    regions: FastSet<i64>,
    shells: FastSet<i64>,
    faces: FastSet<i64>,
    loops: FastSet<i64>,
    coedges: FastSet<i64>,
    edges: FastSet<i64>,
    vertices: FastSet<i64>,
    points: FastSet<i64>,
    surfaces: FastSet<i64>,
    curves: FastSet<i64>,
    pcurves: FastSet<i64>,
    surface_repeats: FastSet<i64>,
    curve_repeats: FastSet<i64>,
    surface_radii: FastSet<i64>,
    surface_cylinders: FastSet<i64>,
    surface_planes: FastSet<i64>,
    surface_axes: FastSet<i64>,
    surface_cones: FastSet<i64>,
    curve_axes: FastSet<i64>,
    persistent_subentity_tags: FastSet<i64>,
    pick_tags: FastSet<i64>,
    body_regions: FastSet<i64>,
    body_design_links: FastSet<i64>,
    region_shells: FastSet<i64>,
    shell_faces: FastSet<i64>,
    shell_wire_edges: FastSet<i64>,
    shell_free_vertices: FastSet<i64>,
    face_loops: FastSet<i64>,
    face_envelopes: FastSet<i64>,
    edge_envelopes: FastSet<i64>,
    loop_coedges: FastSet<i64>,
    coedge_topology: FastSet<i64>,
    edge_vertices: FastSet<i64>,
    face_surfaces: FastSet<i64>,
    face_senses: FastSet<i64>,
    vertex_points: FastSet<i64>,
    edge_curves: FastSet<i64>,
    coedge_pcurves: FastSet<i64>,
    point_positions: FastSet<i64>,
    edge_samples: FastSet<i64>,
    face_samples: FastSet<i64>,
}

impl EntityMembership for FastSet<i64> {
    fn updates_match(&self, delta: &AsmHistoricalEntityDelta, updated: &[i64]) -> bool {
        updated
            .iter()
            .copied()
            .filter(|slot| self.contains(slot) && delta.deleted.binary_search(slot).is_err())
            .eq(delta.updated.iter().copied())
    }

    fn first_present(&self, keys: &[i64]) -> Option<i64> {
        keys.iter().copied().find(|slot| self.contains(slot))
    }

    fn first_absent(&self, keys: &[i64]) -> Option<i64> {
        keys.iter().copied().find(|slot| !self.contains(slot))
    }

    fn has_between(&self, low: i64, high: i64) -> bool {
        self.iter().any(|&slot| slot > low && slot < high)
    }
}

fn apply_entities(
    current: &mut FastSet<i64>,
    delta: &AsmHistoricalEntityDelta,
    updated: &[i64],
) -> Result<(), AsmTransitionError> {
    if delta.inserted.is_empty() && delta.deleted.is_empty() && delta.updated.is_empty() {
        return Ok(());
    }
    check_delta_order(delta)?;
    check_entity_membership(delta, current, updated)?;
    for slot in &delta.deleted {
        current.remove(slot);
    }
    current.extend(&delta.inserted);
    Ok(())
}

fn apply_rows<R: AsmHistoricalRow>(
    current: &mut FastSet<i64>,
    delta: &AsmHistoricalRowDelta<R>,
) -> Result<(), AsmTransitionError> {
    check_row_delta_order(delta)?;
    for key in &delta.removed {
        if !current.remove(key) {
            return Err(AsmTransitionError::RemovedRowAbsent);
        }
    }
    current.extend(delta.set.iter().map(R::key));
    Ok(())
}

impl Memberships {
    pub(super) fn has_retained_rows(&self) -> bool {
        any_retained_row_nonempty!(self)
    }
    pub(super) fn apply(
        &mut self,
        transition: &AsmHistoricalTransition,
    ) -> Result<(), AsmTransitionError> {
        let topology = &transition.topology;
        apply_entities(
            &mut self.bodies,
            &topology.bodies,
            &transition.records.updated,
        )?;
        apply_entities(
            &mut self.regions,
            &topology.regions,
            &transition.records.updated,
        )?;
        apply_entities(
            &mut self.shells,
            &topology.shells,
            &transition.records.updated,
        )?;
        apply_entities(
            &mut self.faces,
            &topology.faces,
            &transition.records.updated,
        )?;
        apply_entities(
            &mut self.loops,
            &topology.loops,
            &transition.records.updated,
        )?;
        apply_entities(
            &mut self.coedges,
            &topology.coedges,
            &transition.records.updated,
        )?;
        apply_entities(
            &mut self.edges,
            &topology.edges,
            &transition.records.updated,
        )?;
        apply_entities(
            &mut self.vertices,
            &topology.vertices,
            &transition.records.updated,
        )?;
        apply_entities(
            &mut self.points,
            &topology.points,
            &transition.records.updated,
        )?;
        apply_entities(
            &mut self.surfaces,
            &topology.surfaces,
            &transition.records.updated,
        )?;
        apply_entities(
            &mut self.curves,
            &topology.curves,
            &transition.records.updated,
        )?;
        apply_entities(
            &mut self.pcurves,
            &topology.pcurves,
            &transition.records.updated,
        )?;
        let rows = &transition.rows;
        apply_rows(&mut self.surface_repeats, &rows.surface_repeats)?;
        apply_rows(&mut self.curve_repeats, &rows.curve_repeats)?;
        apply_rows(&mut self.surface_radii, &rows.surface_radii)?;
        apply_rows(&mut self.surface_cylinders, &rows.surface_cylinders)?;
        apply_rows(&mut self.surface_planes, &rows.surface_planes)?;
        apply_rows(&mut self.surface_axes, &rows.surface_axes)?;
        apply_rows(&mut self.surface_cones, &rows.surface_cones)?;
        apply_rows(&mut self.curve_axes, &rows.curve_axes)?;
        apply_rows(
            &mut self.persistent_subentity_tags,
            &rows.persistent_subentity_tags,
        )?;
        apply_rows(&mut self.pick_tags, &rows.pick_tags)?;
        apply_rows(&mut self.body_regions, &rows.body_regions)?;
        apply_rows(&mut self.body_design_links, &rows.body_design_links)?;
        apply_rows(&mut self.region_shells, &rows.region_shells)?;
        apply_rows(&mut self.shell_faces, &rows.shell_faces)?;
        apply_rows(&mut self.shell_wire_edges, &rows.shell_wire_edges)?;
        apply_rows(&mut self.shell_free_vertices, &rows.shell_free_vertices)?;
        apply_rows(&mut self.face_loops, &rows.face_loops)?;
        apply_rows(&mut self.face_envelopes, &rows.face_envelopes)?;
        apply_rows(&mut self.edge_envelopes, &rows.edge_envelopes)?;
        apply_rows(&mut self.loop_coedges, &rows.loop_coedges)?;
        apply_rows(&mut self.coedge_topology, &rows.coedge_topology)?;
        apply_rows(&mut self.edge_vertices, &rows.edge_vertices)?;
        apply_rows(&mut self.face_surfaces, &rows.face_surfaces)?;
        apply_rows(&mut self.face_senses, &rows.face_senses)?;
        apply_rows(&mut self.vertex_points, &rows.vertex_points)?;
        apply_rows(&mut self.edge_curves, &rows.edge_curves)?;
        apply_rows(&mut self.coedge_pcurves, &rows.coedge_pcurves)?;
        apply_rows(&mut self.point_positions, &rows.point_positions)?;
        apply_rows(&mut self.edge_samples, &rows.edge_samples)?;
        apply_rows(&mut self.face_samples, &rows.face_samples)?;

        for (members, repeats, delta, changes) in [
            (
                &self.surfaces,
                &self.surface_repeats,
                &rows.surface_repeats,
                &topology.surfaces,
            ),
            (
                &self.curves,
                &self.curve_repeats,
                &rows.curve_repeats,
                &topology.curves,
            ),
        ] {
            if delta
                .set
                .iter()
                .any(|row| row.count < 2 || !members.contains(&row.slot))
                || changes.deleted.iter().any(|slot| repeats.contains(slot))
            {
                return Err(AsmTransitionError::MembershipCoverage);
            }
        }
        check_persistent_tags_order(&rows.persistent_subentity_tags)?;
        Ok(())
    }
}
