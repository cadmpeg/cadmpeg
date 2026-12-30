// SPDX-License-Identifier: Apache-2.0
//! The values a Base Feature design stores that Fusion's files vary: record
//! timestamps, fresh GUIDs, the unit system, the component name and colour,
//! and the body boxes (f3d.md §3.1, "Records of a Base Feature design").
//! Each is a function of the written document, so two writes of one
//! document are equal.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_measure::MeasureError;
use sha2::{Digest, Sha256};

use crate::writer::generate::presentation::deterministic_guid;

const COMPONENT_TIME: u64 = 1_767_225_600_000_000;
const SCOPE_DELAY: u64 = 1000;
const RESULT_DELAY: u64 = 7;
use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MM_PER_CM;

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
    /// The bodies whose box holds their vertices alone.
    pub(super) boxed_by_vertices: Vec<String>,
}

impl Values {
    pub(in crate::writer::generate) fn new(
        target: &CadIr,
        definition: &ProductDefinitionId,
        model: &[u8],
    ) -> Result<Self, CodecError> {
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
        let (boxes, boxed_by_vertices) = body_boxes(target)?;
        Ok(Self {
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
            boxes,
            boxed_by_vertices,
        })
    }

    pub(super) fn guid(&self, role: &str) -> String {
        deterministic_guid(role, &self.seed)
    }

    pub(super) fn lower_guid(&self, role: &str) -> String {
        self.guid(role).to_ascii_lowercase()
    }

    pub(super) fn guid_basename(&self, prefix: &str, role: &str, ext: &str) -> String {
        format!("{prefix}.{}.{ext}", self.lower_guid(role))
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

/// The box of each body, and the bodies whose box holds their vertices alone.
type BodyBoxes = (Vec<Option<BodyBox>>, Vec<String>);

fn body_boxes(target: &CadIr) -> Result<BodyBoxes, CodecError> {
    let bodies = cadmpeg_measure::body_boxes(target).map_err(|error| match error {
        MeasureError::Codec(error) => error,
        error => CodecError::Malformed(error.to_string()),
    })?;
    let mut of_vertices = Vec::new();
    let boxes = bodies
        .iter()
        .map(|body| {
            let whole = body.bbox().measured();
            let measured = whole
                .or_else(|| body.vertex_box().as_ref()?.measured())?
                .value();
            let [min, max] = [measured.min, measured.max]
                .map(|corner| [corner.x, corner.y, corner.z].map(|value| value / MM_PER_CM));
            let found = (0..3)
                .any(|axis| max[axis] > min[axis])
                .then_some(BodyBox { min, max })?;
            if whole.is_none() {
                of_vertices.push(body.body().clone());
            }
            Some(found)
        })
        .collect();
    Ok((boxes, of_vertices))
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
        let (boxes, of_vertices) = body_boxes(ir).expect("the box pass completes");
        assert!(of_vertices.is_empty(), "{of_vertices:?}");
        let [Some(found)] = boxes[..] else {
            panic!("one body with a box: {boxes:?}");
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
        // The bottom face alone, whose plane holds the arc.
        geometry
            .faces
            .retain(|face| face.id.as_str().ends_with("bottom"));
        let bottom = geometry.faces[0].id.clone();
        geometry.loops.retain(|row| row.face == bottom);
        let ring = geometry.loops[0].id.clone();
        geometry.coedges.retain(|row| row.owner_loop == ring);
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
        assert_box(&ir, [0.0, -0.5, 0.0], [1.0, 1.0, 0.0]);
    }
}
