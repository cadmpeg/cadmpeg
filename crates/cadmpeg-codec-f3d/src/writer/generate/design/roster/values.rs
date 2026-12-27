// SPDX-License-Identifier: Apache-2.0
//! The values a Base Feature design stores that Fusion's files vary: record
//! timestamps, fresh GUIDs, the unit system, the component name and colour,
//! and the body boxes (f3d.md §3.1, "Records of a Base Feature design").
//! Each is a function of the written document, so two writes of one
//! document are equal.

use std::collections::HashMap;

use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::topology::owners::loop_bodies;
use cadmpeg_ir::up_axis::UpAxis;
use sha2::{Digest, Sha256};

use crate::writer::generate::presentation::deterministic_guid;

const COMPONENT_TIME: u64 = 1_767_225_600_000_000;
const SCOPE_DELAY: u64 = 1000;
const RESULT_DELAY: u64 = 7;
const MM_PER_CM: f64 = 10.0;

/// The timestamps of the three record-timestamp tables, `t_c ≤ t_s ≤ t_r`
/// (f3d.md §3.1, "Record timestamps and evaluation values").
#[derive(Clone, Copy)]
pub(in crate::writer::generate) struct Timestamps {
    pub(in crate::writer::generate) component: u64,
    pub(in crate::writer::generate) scope: u64,
    pub(in crate::writer::generate) result: u64,
}

impl Timestamps {
    pub(in crate::writer::generate) const FIXED: Self = Self {
        component: COMPONENT_TIME,
        scope: COMPONENT_TIME + SCOPE_DELAY,
        result: COMPONENT_TIME + SCOPE_DELAY + RESULT_DELAY,
    };
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct BodyBox {
    pub(super) min: [f64; 3],
    pub(super) max: [f64; 3],
}

impl BodyBox {
    pub(super) fn scene(&self) -> [f64; 6] {
        let ([x0, y0, z0], [x1, y1, z1]) = (self.min, self.max);
        [x1, y1, z1, x0, y0, z0]
    }

    pub(super) fn centre(&self) -> [f64; 3] {
        [0, 1, 2].map(|axis| f64::midpoint(self.min[axis], self.max[axis]))
    }

    pub(super) fn union(&self, other: &Self) -> Self {
        Self {
            min: [0, 1, 2].map(|axis| self.min[axis].min(other.min[axis])),
            max: [0, 1, 2].map(|axis| self.max[axis].max(other.max[axis])),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum UnitFallback {
    Undeclared,
    Unmodeled(UnitSymbol),
}

pub(in crate::writer::generate) struct Values {
    pub(in crate::writer::generate) stamps: Timestamps,
    seed: String,
    pub(super) unit_system: u32,
    /// Why the unit system fell back to `MmMKS` (record 67), where it did.
    pub(super) unit_system_fallback: Option<UnitFallback>,
    pub(super) name: String,
    pub(super) up_axis: Option<UpAxis>,
    pub(super) boxes: Vec<Option<BodyBox>>,
}

impl Values {
    pub(in crate::writer::generate) fn new(
        target: &CadIr,
        definition: &ProductDefinitionId,
        model: &[u8],
    ) -> Self {
        let root = target
            .model
            .product_definitions
            .iter()
            .find(|candidate| &candidate.id == definition);
        let length = root
            .and_then(|root| root.units.as_ref())
            .map(|units| units.length);
        let name = root
            .and_then(ProductDefinition::name)
            .unwrap_or("Component1")
            .to_owned();
        let (unit_system, unit_system_fallback) = match unit_system(length) {
            Some(record) => (record, None),
            None => (
                67,
                Some(length.map_or(UnitFallback::Undeclared, UnitFallback::Unmodeled)),
            ),
        };
        Self {
            stamps: Timestamps::FIXED,
            seed: Sha256::digest(model)
                .iter()
                .flat_map(|byte| [byte >> 4, byte & 0x0f])
                .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
                .collect(),
            unit_system,
            unit_system_fallback,
            name,
            up_axis: target.up_axis,
            boxes: body_boxes(target),
        }
    }

    pub(super) fn guid(&self, role: &str) -> String {
        deterministic_guid(role, &self.seed)
    }

    pub(super) fn lower_guid(&self, role: &str) -> String {
        self.guid(role).to_ascii_lowercase()
    }
}

fn unit_system(length: Option<UnitSymbol>) -> Option<u32> {
    Some(match length? {
        UnitSymbol::Mm => 67,
        UnitSymbol::Cm => 47,
        UnitSymbol::M => 87,
        UnitSymbol::In => 107,
        UnitSymbol::Ft => 124,
        _ => return None,
    })
}

fn body_boxes(target: &CadIr) -> Vec<Option<BodyBox>> {
    let geometry = &target.geometry;
    let faces = geometry.body_owners().of_faces(&geometry.faces);
    let body_of_loop = loop_bodies(&faces, &geometry.loops);
    let ordinals = (geometry.bodies.iter().enumerate())
        .map(|(ordinal, body)| (&body.id, ordinal))
        .collect::<HashMap<_, _>>();
    let edges = geometry
        .edges
        .iter()
        .map(|edge| (&edge.id, edge))
        .collect::<HashMap<_, _>>();
    let vertices = geometry
        .vertices
        .iter()
        .map(|vertex| (&vertex.id, &vertex.point))
        .collect::<HashMap<_, _>>();
    let points = geometry
        .points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect::<HashMap<_, _>>();
    let mut boxes: Vec<Option<BodyBox>> = vec![None; geometry.bodies.len()];
    for coedge in &geometry.coedges {
        let Some(&body) = body_of_loop
            .get(&coedge.owner_loop)
            .and_then(|body| ordinals.get(*body))
        else {
            continue;
        };
        let Some(ends) = edges.get(&coedge.edge).and_then(|edge| edge.ends.as_ref()) else {
            continue;
        };
        for vertex in [&ends.start, &ends.end] {
            let Some(point) = vertices.get(vertex).and_then(|point| points.get(*point)) else {
                continue;
            };
            let corner = [point.x, point.y, point.z].map(|value| value / MM_PER_CM);
            let single = BodyBox {
                min: corner,
                max: corner,
            };
            boxes[body] = Some(boxes[body].map_or(single, |found| found.union(&single)));
        }
    }
    boxes
        .into_iter()
        .map(|found| found.filter(|found| (0..3).any(|axis| found.max[axis] > found.min[axis])))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::body_boxes;
    use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{EdgeCarrier, FaceLoops};

    const EPS_BOX_CM: f64 = 1e-9;

    fn assert_box(ir: &cadmpeg_ir::CadIr, min: [f64; 3], max: [f64; 3]) {
        let [Some(found)] = body_boxes(ir)[..] else {
            panic!("one body with a box: {:?}", body_boxes(ir));
        };
        for axis in 0..3 {
            assert!(
                (found.min[axis] - min[axis]).abs() < EPS_BOX_CM
                    && (found.max[axis] - max[axis]).abs() < EPS_BOX_CM,
                "{found:?}"
            );
        }
    }

    #[test]
    fn the_box_of_a_whole_sphere_holds_the_sphere() {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
        let geometry = &mut ir.geometry;
        geometry.faces.truncate(1);
        geometry.faces[0].loops = FaceLoops::Unspecified { loops: Vec::new() };
        geometry.loops.clear();
        geometry.coedges.clear();
        geometry.edges.clear();
        let surface = geometry.faces[0].surface.clone();
        geometry
            .surfaces
            .iter_mut()
            .find(|row| row.id == surface)
            .expect("the surface of the face")
            .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(10.0, 0.0, 0.0),
                Vector3::new(0.0, 0.6, 0.8),
                Vector3::new(1.0, 0.0, 0.0),
                5.0,
            )
            .expect("sphere"),
        ));
        assert_box(&ir, [0.5, -0.5, -0.5], [1.5, 0.5, 0.5]);
    }

    #[test]
    fn the_box_of_a_body_holds_an_arc_past_its_ends() {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
        assert_box(&ir, [0.0; 3], [1.0; 3]);
        let geometry = &mut ir.geometry;
        let id = geometry.edges[0].curve().cloned().expect("a curve");
        geometry
            .curves
            .iter_mut()
            .find(|row| row.id == id)
            .expect("the curve of the edge")
            .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(5.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(-1.0, 0.0, 0.0),
                5.0,
            )
            .expect("circle"),
        ));
        geometry.edges[0].carrier =
            EdgeCarrier::new(Some(id), Some([0.0, std::f64::consts::PI])).expect("half a turn");
        assert_box(&ir, [0.0, -0.5, 0.0], [1.0, 1.0, 1.0]);
    }
}
