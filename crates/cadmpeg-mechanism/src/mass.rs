// SPDX-License-Identifier: Apache-2.0
//! The mass properties of parts, from the measured volumes of their bodies.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::ids::{BodyId, MassPropertiesId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::physics::{
    MassProperties, PhysicsTarget, PrincipalInertia, KG_PER_M3_TO_KG_PER_MM3,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, NonNegativeReal, PositiveReal};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::mass_properties::{ComputedMassProperties, SymmetricTensor3};
use cadmpeg_measure::{Density, MeasureInput, MeasureOptions, Measurer, Selection};

use crate::loss::MechanismLossCode;
use crate::parts::{Assembly, Part};
use crate::MechanismError;

const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// The mass of one or more bodies: the sum of the masses, the first moment
/// about the origin, and the inertia about the origin.
#[derive(Debug, Clone, Copy)]
struct Sum {
    mass: f64,
    moment: [f64; 3],
    inertia: [f64; 6],
}

/// A mass record for each part that states none.
pub(crate) fn of(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    assembly: &Assembly,
    targets: &[Option<PhysicsTarget>],
    density: Option<Density>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<MassProperties>, MechanismError> {
    let stated: Vec<&PhysicsTarget> = ir
        .model
        .mass_properties
        .iter()
        .filter(|record| record.mass.is_some() || record.density.is_some())
        .map(|record| &record.target.entity)
        .collect();
    let open: Vec<(&Part, &PhysicsTarget)> = assembly
        .parts
        .iter()
        .zip(targets)
        .filter_map(|(part, target)| Some((part, target.as_ref()?)))
        .filter(|(_, target)| !stated.contains(target))
        .collect();
    let bodies: BTreeSet<&BodyId> = open
        .iter()
        .flat_map(|(part, _)| part.bodies.iter().map(|(body, _)| body))
        .collect();
    if bodies.is_empty() {
        return Ok(Vec::new());
    }
    let report = Measurer::new(
        MeasureInput {
            ir,
            fidelity: None,
            geometry_transferred: true,
        },
        MeasureOptions::default(),
    )
    .measure(
        ctx,
        &Selection {
            bodies: bodies.iter().copied().cloned().collect(),
            ..Selection::default()
        },
    )
    .map_err(MechanismError::Measure)?;
    let densities = densities(ir);
    let assumed = density.map_or(crate::ASSUMED_DENSITY, Density::get);
    let mut unstated = BTreeSet::new();
    let mut measured = BTreeMap::new();
    for row in report.bodies() {
        let Some(body) = bodies.iter().find(|body| body.as_str() == row.body()) else {
            continue;
        };
        let density = densities.get(*body).copied();
        if density.is_none() {
            unstated.insert(*body);
        }
        let computed = ComputedMassProperties::from_body_measures(
            PhysicsTarget::Body {
                body: (*body).clone(),
            },
            row,
            density.unwrap_or(assumed),
            IDENTITY,
        );
        measured.extend(
            computed
                .filter(|computed| computed.mass_kg > 0.0)
                .map(|computed| (*body, computed)),
        );
    }
    let mut records = Vec::new();
    let mut unmeasured = BTreeSet::new();
    for (part, target) in open {
        let sum = part
            .bodies
            .iter()
            .map(|(body, placement)| {
                let placed = measured
                    .get(body)
                    .and_then(|body| Sum::placed(body, *placement, part.placement));
                if placed.is_none() {
                    unmeasured.insert(body.as_str());
                }
                placed
            })
            .try_fold(Sum::EMPTY, |sum, body| Some(sum.plus(body?)));
        records.extend(sum.and_then(|sum| sum.record(target)));
    }
    if density.is_none() && !unstated.is_empty() {
        let unstated: Vec<&str> = unstated.iter().map(|body| body.as_str()).collect();
        losses.push(MechanismLossCode::DensityAssumed.note(format!(
            "{} body(ies) state no density and take {} kg/m³: {}",
            unstated.len(),
            crate::ASSUMED_DENSITY,
            unstated.join(", ")
        )));
    }
    if !unmeasured.is_empty() {
        let unmeasured: Vec<&str> = unmeasured.into_iter().collect();
        losses.push(MechanismLossCode::MassUnmeasured.note(format!(
            "the parts of {} body(ies) without a measured volume state no mass: {}",
            unmeasured.len(),
            unmeasured.join(", ")
        )));
    }
    Ok(records)
}

/// The density of each body that states one, or whose material states one, in
/// kilograms per cubic metre.
fn densities(ir: &CadIr) -> BTreeMap<BodyId, f64> {
    let materials: BTreeMap<_, _> = ir
        .model
        .physical_materials
        .iter()
        .filter_map(|material| Some((&material.id, material.density?)))
        .collect();
    ir.model
        .mass_properties
        .iter()
        .filter_map(|record| {
            let PhysicsTarget::Body { body } = &record.target.entity else {
                return None;
            };
            let density = record
                .density
                .or_else(|| materials.get(record.material.as_ref()?).copied())?;
            Some((body.clone(), density.get() / KG_PER_M3_TO_KG_PER_MM3))
        })
        .collect()
}

impl Sum {
    const EMPTY: Self = Self {
        mass: 0.0,
        moment: [0.0; 3],
        inertia: [0.0; 6],
    };

    /// The mass of a body at `placement`, in the coordinates of a component
    /// at `component`. `None` where the body is sheared there.
    fn placed(
        body: &ComputedMassProperties,
        placement: Transform,
        component: Transform,
    ) -> Option<Self> {
        let placed = component
            .try_inverse_affine()
            .ok()?
            .compose(placement)
            .ok()?;
        let similarity = placed.similarity(crate::RIGID_TOLERANCE)?;
        let scale = similarity.scale.get();
        let mut turn = placed.affine_rows().map(|[a, b, c, _]| [a, b, c]);
        for value in turn.iter_mut().flatten() {
            *value /= scale;
        }
        let [x, y, z] = body.centroid_mm;
        let center = Point3::from(placed.apply_point(Point3::new(x, y, z))?);
        let center = [center.x, center.y, center.z];
        let mass = body.mass_kg * scale.powi(3);
        let mut inertia = body.centroidal_inertia_kg_mm2.rotate(turn);
        for value in &mut inertia.entries {
            *value *= scale.powi(5);
        }
        Some(Self {
            mass,
            moment: center.map(|value| value * mass),
            inertia: inertia.parallel_axis_shift(mass, center).entries,
        })
    }

    fn plus(self, other: Self) -> Self {
        Self {
            mass: self.mass + other.mass,
            moment: std::array::from_fn(|at| self.moment[at] + other.moment[at]),
            inertia: std::array::from_fn(|at| self.inertia[at] + other.inertia[at]),
        }
    }

    fn record(self, target: &PhysicsTarget) -> Option<MassProperties> {
        let mass = PositiveReal::new(self.mass)?;
        let center = self.moment.map(|value| value / self.mass);
        let about_center = SymmetricTensor3 {
            entries: self.inertia,
        }
        .parallel_axis_shift(-self.mass, center);
        let (moments, axes) = about_center.principal();
        let [first, second, third] = axes.map(|[x, y, z]| Vector3::new(x, y, z));
        let axes = Transform::from_columns([first, second, third])?;
        let [least, middle, most] = moments.map(|moment| NonNegativeReal::new(moment.max(0.0)));
        let [x, y, z] = center;
        Some(MassProperties {
            mass: Some(mass),
            center_of_mass: Some(FinitePoint3::new(Point3::new(x, y, z))?),
            inertia: Some(PrincipalInertia {
                axes: (axes != Transform::identity()).then_some(axes),
                ..PrincipalInertia::new([least?, middle?, most?])
            }),
            ..MassProperties::new(
                MassPropertiesId::compose(
                    &cadmpeg_ir::identity_namespace!("mechanism", "model", "mass"),
                    crate::key(target),
                ),
                target.clone().into(),
            )
        })
    }
}
