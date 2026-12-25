// SPDX-License-Identifier: Apache-2.0
//! The construction planes, axes, points and coordinate systems of a Design.

use cadmpeg_ir::design::construction::{FrameValue, PlaneValue};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, Tolerances, UnitVector3};

use crate::ids::native_stream;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::feature::work_geometry::{
    DesignWorkPointConstruction, DesignWorkPointInput, DesignWorkPointInputCarrier,
};
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::records::topology::edge_identity::DesignEdgeOperand;

pub(crate) mod axis;
pub(crate) mod entity_scopes;

const MM_PER_CM: f64 = 10.0;

/// The frame of a stored matrix: columns 0 to 2 are its axes, and column 3 is
/// its origin in centimetres.
#[derive(Clone, Copy)]
pub(crate) struct Frame {
    origin: Point3,
    x: Vector3,
    y: Vector3,
    z: Vector3,
}

impl From<SketchPlacementMatrix> for Frame {
    fn from(matrix: SketchPlacementMatrix) -> Self {
        let [x, y, z, _] = matrix.rows();
        Self::from([x, y, z].map(|[x, y, z, origin]| [x, y, z, origin * MM_PER_CM]))
    }
}

impl From<Transform> for Frame {
    fn from(transform: Transform) -> Self {
        Self::from(transform.affine_rows())
    }
}

impl From<[[f64; 4]; 3]> for Frame {
    fn from(rows: [[f64; 4]; 3]) -> Self {
        let axis = |column: usize| Vector3::new(rows[0][column], rows[1][column], rows[2][column]);
        Self {
            origin: Point3::new(rows[0][3], rows[1][3], rows[2][3]),
            x: axis(0),
            y: axis(1),
            z: axis(2),
        }
    }
}

/// The solved point of a work point.
pub(crate) fn position(stored: &DesignWorkPointConstruction) -> Option<FinitePoint3> {
    let [x, y, z] = stored.position.map(|value| value.get() * MM_PER_CM);
    FinitePoint3::new(Point3::new(x, y, z))
}

impl Frame {
    /// The frame turned a half turn about its x axis.
    pub(crate) fn turned_about_x(self) -> Self {
        Self {
            y: self.y.scale(-1.0),
            z: self.z.scale(-1.0),
            ..self
        }
    }

    /// The origin, or `None` where it is out of range in millimetres.
    pub(crate) fn origin(self) -> Option<FinitePoint3> {
        FinitePoint3::new(self.origin)
    }

    /// Whether the axes, which a stored matrix holds orthonormal, are
    /// right-handed.
    pub(crate) fn is_right_handed(self) -> bool {
        self.x.cross(self.y).dot(self.z) > 0.0
    }

    /// The plane of the x and y axes, where a design with these tolerances
    /// admits it.
    pub(crate) fn plane(self, tolerances: &Tolerances) -> Option<PlaneValue> {
        let plane = PlaneValue {
            origin: self.origin()?,
            normal: UnitVector3::normalized(self.z)?,
            x_axis: UnitVector3::normalized(self.x)?,
        };
        plane.is_orthonormal(tolerances).then_some(plane)
    }

    /// The coordinate system, where a design with these tolerances admits it.
    pub(crate) fn coordinate_system(self, tolerances: &Tolerances) -> Option<FrameValue> {
        let frame = FrameValue {
            origin: self.origin()?,
            x_axis: UnitVector3::new(self.x)?,
            y_axis: UnitVector3::new(self.y)?,
            z_axis: UnitVector3::new(self.z)?,
        };
        frame.is_orthonormal(tolerances).then_some(frame)
    }
}

pub(in crate::design) fn work_point_edge_operand<'a>(
    scope: &DesignParameterScope,
    input: &DesignWorkPointInput,
    edge_operands: &'a [DesignEdgeOperand],
) -> Option<&'a DesignEdgeOperand> {
    let DesignWorkPointInputCarrier::EdgeRecipe { operand_id } = input.carrier()? else {
        return None;
    };
    let stream = native_stream(&scope.id)?;
    let mut matching = edge_operands.iter().filter(|operand| {
        operand.id == *operand_id
            && native_stream(&operand.id) == Some(stream)
            && operand.scope_record_index == scope.record_index
            && operand.record_index() == input.record_index()
    });
    let operand = matching.next()?;
    matching.next().is_none().then_some(operand)
}

pub(crate) fn work_point_input_history_state_id(
    scope: &DesignParameterScope,
    input: &DesignWorkPointInput,
    edge_operands: &[DesignEdgeOperand],
) -> Option<i64> {
    match input.carrier()? {
        DesignWorkPointInputCarrier::EdgeRecipe { .. } => {
            work_point_edge_operand(scope, input, edge_operands)?.recipe_state_id
        }
        DesignWorkPointInputCarrier::VertexRecipe { recipe } => {
            recipe.resolution.map(|resolution| resolution.state_id)
        }
        DesignWorkPointInputCarrier::WorkPlane { .. }
        | DesignWorkPointInputCarrier::OriginPlane { .. }
        | DesignWorkPointInputCarrier::SketchPoint { .. } => None,
    }
}
