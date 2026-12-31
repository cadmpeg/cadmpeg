// SPDX-License-Identifier: Apache-2.0
//! The mass properties of parts, from what the source states and from the
//! measured volumes of their bodies.
//!
//! A stated mass holds for all that is inside its target, so the outermost
//! one inside a part counts. A stated density holds for each body inside its
//! target that has no nearer one.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::ids::{BodyId, MassPropertiesId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::physics::{
    MassProperties, PhysicsTarget, PrincipalInertia, KG_PER_M3_TO_KG_PER_MM3,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, NonNegativeReal, PositiveReal};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::mass_properties::{ComputedMassProperties, SymmetricTensor3};
use cadmpeg_measure::{Density, MeasureInput, MeasureOptions, Measurer, Selection};

use crate::loss::MechanismLossCode;
use crate::parts::{next_inside, Assembly, Chain, Part, PlacedBody};
use crate::MechanismError;

const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// A complete mass record for each part whose stated ones leave a property
/// out. A record of the occurrence or of the root definition that the document
/// holds keeps its identity and each property that it states.
pub(crate) fn of(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    assembly: &Assembly,
    density: Option<Density>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<MassProperties>, MechanismError> {
    let stated = Stated::of(ir, assembly);
    let open: Vec<(&Part, &PhysicsTarget)> = assembly
        .parts
        .iter()
        .filter_map(|part| Some((part, part.target.as_ref()?)))
        .filter(|(part, target)| !stated.part(part, target).is_complete())
        .collect();
    let solids: BTreeSet<&BodyId> = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| !matches!(body.kind, BodyKind::Sheet | BodyKind::Wire))
        .map(|body| &body.id)
        .collect();
    let bodies: BTreeMap<&str, &BodyId> = open
        .iter()
        .flat_map(|(part, _)| &part.bodies)
        .map(|placed| &placed.body)
        .filter(|body| solids.contains(body))
        .map(|body| (body.as_str(), body))
        .collect();
    let volumes = measure(ctx, ir, &bodies)?;
    let shared = shared(ir, assembly, &stated);
    if !shared.is_empty() {
        losses.push(MechanismLossCode::MassOfSeveralParts.note(format!(
            "the stated mass of {} component(s) covers parts that move apart, which take their own mass: {}",
            shared.len(),
            shared.join(", ")
        )));
    }
    let mut assumed = BTreeSet::new();
    let masses = Masses {
        assembly,
        stated,
        solids,
        volumes,
        density: density.map_or(crate::ASSUMED_DENSITY, Density::get),
    };
    let mut records = Vec::new();
    let mut unmeasured = BTreeSet::new();
    for (part, target) in open {
        let record = masses
            .part(part, target, &mut assumed)
            .and_then(|lump| masses.record(part, target, lump));
        match record {
            Some(record) => records.push(record),
            None if masses.stated.part(part, target).mass.is_none() => {
                unmeasured.insert(crate::name(target));
            }
            None => {}
        }
    }
    let list = |names: BTreeSet<&str>| names.into_iter().collect::<Vec<_>>().join(", ");
    if density.is_none() && !assumed.is_empty() {
        losses.push(MechanismLossCode::DensityAssumed.note(format!(
            "{} body(ies) state no density and take {} kg/m³: {}",
            assumed.len(),
            crate::ASSUMED_DENSITY,
            list(assumed.iter().map(|body| body.as_str()).collect())
        )));
    }
    if !unmeasured.is_empty() {
        losses.push(MechanismLossCode::MassUnmeasured.note(format!(
            "{} part(s) without a measured volume state no mass: {}",
            unmeasured.len(),
            list(unmeasured)
        )));
    }
    Ok(records)
}

/// The components with a stated mass that hold a part other than their own. The
/// mass of a rigid body of the source is that of the body alone, and the mass
/// of the document is the sum of its parts.
fn shared<'ir>(ir: &CadIr, assembly: &'ir Assembly, stated: &Stated<'_>) -> Vec<&'ir str> {
    let rigid: BTreeSet<&str> = ir
        .model
        .rigid_bodies
        .iter()
        .map(|body| crate::name(&body.target.entity))
        .collect();
    let parts: BTreeSet<Chain> = assembly
        .parts
        .iter()
        .filter(|part| part.target.is_some())
        .map(|part| part.chain.clone())
        .collect();
    let components = assembly.components.iter();
    components
        .filter_map(|(chain, component)| {
            let last = chain.last()?.as_str();
            let alone = rigid.contains(last) || rigid.contains(component.definition.as_str());
            let shared = !alone
                && stated.component(chain).mass.is_some()
                && next_inside(chain, &parts).is_some();
            shared.then_some(last)
        })
        .collect()
}

/// The measured volume of each of `bodies` as its mass at 1 kg/mm³.
fn measure<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    bodies: &BTreeMap<&'ir str, &'ir BodyId>,
) -> Result<BTreeMap<&'ir BodyId, ComputedMassProperties>, MechanismError> {
    if bodies.is_empty() {
        return Ok(BTreeMap::new());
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
            bodies: bodies.values().copied().cloned().collect(),
            ..Selection::default()
        },
    )
    .map_err(MechanismError::Measure)?;
    let measured = report.bodies().iter().filter_map(|row| {
        let body = *bodies.get(row.body().as_str())?;
        let computed = ComputedMassProperties::from_body_measures(
            PhysicsTarget::Body { body: body.clone() },
            row,
            KG_PER_M3_TO_KG_PER_MM3.recip(),
            IDENTITY,
        )?;
        (computed.mass_kg > 0.0).then_some((body, computed))
    });
    Ok(measured.collect())
}

/// The mass properties that the document states of one entity.
#[derive(Debug, Clone, Default)]
pub(crate) struct Properties {
    pub(crate) mass: Option<PositiveReal>,
    pub(crate) center: Option<FinitePoint3>,
    pub(crate) inertia: Option<PrincipalInertia>,
    /// In kilograms per cubic millimetre.
    density: Option<PositiveReal>,
}

impl Properties {
    fn or(self, other: Self) -> Self {
        Self {
            mass: self.mass.or(other.mass),
            center: self.center.or(other.center),
            inertia: self.inertia.or(other.inertia),
            density: self.density.or(other.density),
        }
    }

    const fn is_complete(&self) -> bool {
        self.mass.is_some() && self.center.is_some() && self.inertia.is_some()
    }
}

/// The mass records of the document by their targets.
pub(crate) struct Stated<'ir> {
    assembly: &'ir Assembly,
    bodies: BTreeMap<&'ir BodyId, &'ir MassProperties>,
    occurrences: BTreeMap<&'ir OccurrenceId, &'ir MassProperties>,
    definitions: BTreeMap<&'ir ProductDefinitionId, &'ir MassProperties>,
    materials: BTreeMap<&'ir str, &'ir cadmpeg_ir::physics::PhysicalMaterial>,
}

impl<'ir> Stated<'ir> {
    pub(crate) fn of(ir: &'ir CadIr, assembly: &'ir Assembly) -> Self {
        let mut stated = Self {
            assembly,
            bodies: BTreeMap::new(),
            occurrences: BTreeMap::new(),
            definitions: BTreeMap::new(),
            materials: ir
                .model
                .physical_materials
                .iter()
                .map(|material| (material.id.as_str(), material))
                .collect(),
        };
        for record in &ir.model.mass_properties {
            match &record.target.entity {
                PhysicsTarget::Body { body } => {
                    stated.bodies.entry(body).or_insert(record);
                }
                PhysicsTarget::Occurrence { occurrence } => {
                    stated.occurrences.entry(occurrence).or_insert(record);
                }
                PhysicsTarget::Definition { definition } => {
                    stated.definitions.entry(definition).or_insert(record);
                }
            }
        }
        stated
    }

    fn properties(&self, record: Option<&&MassProperties>) -> Properties {
        let Some(record) = record else {
            return Properties::default();
        };
        let material = record
            .material
            .as_ref()
            .and_then(|id| self.materials.get(id.as_str()).copied());
        Properties {
            mass: record.mass,
            center: record.center_of_mass,
            inertia: record.inertia.clone(),
            density: cadmpeg_ir::physics::effective_density(record, material),
        }
    }

    fn body(&self, body: &BodyId) -> Properties {
        self.properties(self.bodies.get(body))
    }

    /// A record of the placed component holds before one of its definition.
    fn component(&self, chain: &Chain) -> Properties {
        let Some(component) = self.assembly.components.get(chain) else {
            return Properties::default();
        };
        let placed = chain.last().and_then(|last| self.occurrences.get(last));
        self.properties(placed)
            .or(self.properties(self.definitions.get(&component.definition)))
    }

    pub(crate) fn part(&self, part: &Part, target: &PhysicsTarget) -> Properties {
        match target {
            PhysicsTarget::Body { body } => self.body(body),
            _ => self.component(&part.chain),
        }
    }

    /// The record of `target` itself.
    fn record(&self, target: &PhysicsTarget) -> Option<&'ir MassProperties> {
        match target {
            PhysicsTarget::Body { body } => self.bodies.get(body),
            PhysicsTarget::Occurrence { occurrence } => self.occurrences.get(occurrence),
            PhysicsTarget::Definition { definition } => self.definitions.get(definition),
        }
        .copied()
    }

    /// The nearest density stated of `placed` or of what holds it.
    fn density(&self, placed: &PlacedBody) -> Option<PositiveReal> {
        self.body(&placed.body).density.or_else(|| {
            (0..=placed.chain.len())
                .rev()
                .find_map(|depth| self.component(&placed.chain[..depth].to_vec()).density)
        })
    }
}

struct Masses<'ir> {
    assembly: &'ir Assembly,
    stated: Stated<'ir>,
    solids: BTreeSet<&'ir BodyId>,
    volumes: BTreeMap<&'ir BodyId, ComputedMassProperties>,
    /// The density of a body that states none, in kilograms per cubic metre.
    density: f64,
}

impl<'ir> Masses<'ir> {
    /// The mass of `part` in the document. `None` where the volume of geometry
    /// without a stated mass is not measured. `assumed` takes each body whose
    /// mass comes from the density of a body that states none.
    fn part(
        &self,
        part: &'ir Part,
        target: &PhysicsTarget,
        assumed: &mut BTreeSet<&'ir BodyId>,
    ) -> Option<Lump> {
        let whole = self.stated.part(part, target);
        let inner = |chain: &Chain| {
            part.chain.len().checked_add(1_usize).and_then(|start| {
                (start..=chain.len())
                    .map(|depth| chain[..depth].to_vec())
                    .find(|outer| self.stated.component(outer).mass.is_some())
            })
        };
        let mut groups: BTreeMap<Chain, Vec<&PlacedBody>> = BTreeMap::new();
        for chain in part.components.iter().filter_map(inner) {
            groups.entry(chain).or_default();
        }
        let mut free = Vec::new();
        for placed in &part.bodies {
            match inner(&placed.chain) {
                Some(chain) => groups.entry(chain).or_default().push(placed),
                None => free.push(placed),
            }
        }
        let unmeasured = part
            .components
            .iter()
            .any(|chain| self.assembly.components[chain].unmeasured && inner(chain).is_none());
        if unmeasured {
            return None;
        }
        let mut lumps = Vec::new();
        for (chain, bodies) in groups {
            let stated = self.stated.component(&chain);
            let frame = Frame::of(self.assembly.components[&chain].placement)?;
            let measured = bodies
                .into_iter()
                .map(|placed| self.body(placed))
                .collect::<Option<Vec<_>>>()
                .and_then(|lumps: Vec<Lump>| Lump::sum(&lumps));
            lumps.push(Lump::stated(&stated, &frame, measured)?);
        }
        for placed in free {
            if whole.mass.is_none()
                && self.solids.contains(&placed.body)
                && self.stated.body(&placed.body).mass.is_none()
                && self.stated.density(placed).is_none()
            {
                assumed.insert(&placed.body);
            }
            lumps.push(self.body(placed)?);
        }
        Lump::stated(&whole, &Frame::of(part.placement)?, Lump::sum(&lumps))
    }

    /// The mass of one placed body: zero for a body without a volume, `None`
    /// for one whose volume is not measured.
    fn body(&self, placed: &PlacedBody) -> Option<Lump> {
        let stated = self.stated.body(&placed.body);
        let frame = Frame::of(placed.placement)?;
        let density = self
            .stated
            .density(placed)
            .map_or(self.density * KG_PER_M3_TO_KG_PER_MM3, PositiveReal::get);
        let measured = self.volumes.get(&placed.body);
        let measured = measured.and_then(|volume| Lump::placed(volume, density, &frame));
        if stated.mass.is_none() && measured.is_none() {
            return (!self.solids.contains(&placed.body)).then_some(Lump::EMPTY);
        }
        Lump::stated(&stated, &frame, measured)
    }

    /// The record of `target` with each property that it leaves out.
    fn record(&self, part: &Part, target: &PhysicsTarget, lump: Lump) -> Option<MassProperties> {
        let frame = Frame::of(part.placement)?;
        let inward = part.placement.try_inverse_affine().ok()?;
        let [x, y, z] = lump.center;
        let center = inward.apply_point(Point3::new(x, y, z))?;
        let turn = frame.turn;
        let back = std::array::from_fn(|row| std::array::from_fn(|column| turn[column][row]));
        let (moments, axes) = lump.inertia.rotate(back).principal();
        let axes = axes.map(|[x, y, z]| Vector3::new(x, y, z));
        let axes = Transform::from_columns(axes)?;
        let [least, middle, most] = moments.map(|moment| NonNegativeReal::new(moment.max(0.0)));
        let inertia = PrincipalInertia {
            axes: (axes != Transform::identity()).then_some(axes),
            ..PrincipalInertia::new([least?, middle?, most?])
        };
        // Point masses at one place have no inertia to state.
        let inertia = (inertia.moments[2].get() > 0.0).then_some(inertia);
        let stated = self.stated.part(part, target);
        let record = self.stated.record(target).cloned().unwrap_or_else(|| {
            MassProperties::new(
                MassPropertiesId::compose(
                    &cadmpeg_ir::identity_namespace!("mechanism", "model", "mass"),
                    crate::key(target),
                ),
                target.clone().into(),
            )
        });
        Some(MassProperties {
            mass: stated.mass.or(PositiveReal::new(lump.mass)),
            center_of_mass: stated.center.or(Some(center)),
            inertia: stated.inertia.or(inertia),
            ..record
        })
    }
}

/// The coordinates of a component or a body in the document.
struct Frame {
    placement: Transform,
    /// The linear part of the placement without its scale.
    turn: [[f64; 3]; 3],
    scale: f64,
}

impl Frame {
    /// `None` where the placement shears.
    fn of(placement: Transform) -> Option<Self> {
        let scale = placement
            .similarity(cadmpeg_ir::queries::joint_sides::ROTATION_TOLERANCE)?
            .scale
            .get();
        let rows = placement.affine_rows();
        Some(Self {
            placement,
            turn: rows.map(|[a, b, c, _]| [a / scale, b / scale, c / scale]),
            scale,
        })
    }

    fn point(&self, point: Point3) -> Option<[f64; 3]> {
        let point = Point3::from(self.placement.apply_point(point)?);
        Some([point.x, point.y, point.z])
    }
}

/// A mass, its center in the document, and its inertia about that center on
/// the axes of the document.
#[derive(Debug, Clone, Copy)]
struct Lump {
    mass: f64,
    center: [f64; 3],
    inertia: SymmetricTensor3,
}

impl Lump {
    const EMPTY: Self = Self {
        mass: 0.0,
        center: [0.0; 3],
        inertia: SymmetricTensor3 { entries: [0.0; 6] },
    };

    /// A body of `volume` with `density`, in kilograms per cubic millimetre.
    fn placed(volume: &ComputedMassProperties, density: f64, frame: &Frame) -> Option<Self> {
        let [x, y, z] = volume.centroid_mm;
        let mut inertia = volume.centroidal_inertia_kg_mm2.rotate(frame.turn);
        for value in &mut inertia.entries {
            *value *= density * frame.scale.powi(5);
        }
        Some(Self {
            mass: volume.mass_kg * density * frame.scale.powi(3),
            center: frame.point(Point3::new(x, y, z))?,
            inertia,
        })
    }

    /// The sum of `lumps`; `None` where they have no mass.
    fn sum(lumps: &[Self]) -> Option<Self> {
        let mass: f64 = lumps.iter().map(|lump| lump.mass).sum();
        if mass <= 0.0 {
            return None;
        }
        let center = std::array::from_fn(|at| {
            lumps
                .iter()
                .map(|lump| lump.mass * lump.center[at])
                .sum::<f64>()
                / mass
        });
        let mut entries = [0.0; 6];
        for lump in lumps {
            let offset = std::array::from_fn(|at| lump.center[at] - center[at]);
            let moved = lump.inertia.parallel_axis_shift(lump.mass, offset);
            for (sum, value) in entries.iter_mut().zip(moved.entries) {
                *sum += value;
            }
        }
        Some(Self {
            mass,
            center,
            inertia: SymmetricTensor3 { entries },
        })
    }

    /// What `stated` says in `frame`, and what `measured` says where it is
    /// silent. A stated mass has the distribution of the measured one, or is
    /// at its stated center.
    fn stated(stated: &Properties, frame: &Frame, measured: Option<Self>) -> Option<Self> {
        let center = match stated.center {
            Some(center) => Some(frame.point(center.get())?),
            None => None,
        };
        let mass = stated.mass.map(PositiveReal::get);
        let mut lump = match (measured, mass, center) {
            (Some(measured), ..) => measured,
            (None, Some(mass), Some(center)) => Self {
                mass,
                center,
                ..Self::EMPTY
            },
            _ => return None,
        };
        if let Some(mass) = mass {
            for value in &mut lump.inertia.entries {
                *value *= mass / lump.mass;
            }
            lump.mass = mass;
        }
        lump.center = center.unwrap_or(lump.center);
        if let Some(inertia) = &stated.inertia {
            let [xx, yy, zz] = inertia.moments.map(NonNegativeReal::get);
            let diagonal = SymmetricTensor3 {
                entries: [xx, yy, zz, 0.0, 0.0, 0.0],
            };
            let axes = inertia.axes.unwrap_or_default().affine_rows();
            lump.inertia = diagonal
                .rotate(axes.map(|[a, b, c, _]| [a, b, c]))
                .rotate(frame.turn);
        }
        Some(lump)
    }
}
