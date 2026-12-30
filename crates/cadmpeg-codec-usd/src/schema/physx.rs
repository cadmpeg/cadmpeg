// SPDX-License-Identifier: Apache-2.0
//! The solver API schemas that the codec carries: the `PhysX`, Newton, and
//! `MuJoCo` schemas (spec §16.8, §16.9).
//!
//! Each schema belongs to one solver. Each attribute has a value kind and a
//! unit. A unit that depends on the
//! joint degree of freedom, on the mimic joint's axes, or on another
//! attribute of the schema resolves when the attribute is read.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod mujoco;
mod newton;
mod table;

use std::collections::BTreeSet;

use crate::schema::physics::JointType;
use crate::schema::{attribute, one, Issues};
use crate::stage::{Prim, Stage};
use crate::text::value::Typed;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Holder {
    Scene,
    Body,
    Articulation,
    Collision,
    Material,
    Joint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Value {
    Bool,
    Integer,
    Real,
    Reals,
    Token,
    Tokens,
    Targets,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Dim {
    pub(crate) length: i8,
    pub(crate) mass: i8,
    pub(crate) angle: i8,
    pub(crate) time: i8,
    pub(crate) degrees: bool,
}

impl Dim {
    pub(crate) const fn new(length: i8, mass: i8, angle: i8, time: i8, degrees: bool) -> Self {
        Self {
            length,
            mass,
            angle,
            time,
            degrees,
        }
    }

    const NONE: Self = Self::new(0, 0, 0, 0, false);

    fn over(self, other: Self) -> Option<Self> {
        Some(Self::new(
            self.length.checked_sub(other.length)?,
            self.mass.checked_sub(other.mass)?,
            self.angle.checked_sub(other.angle)?,
            self.time.checked_sub(other.time)?,
            self.degrees || other.degrees,
        ))
    }

    pub(crate) fn dimension(self) -> cadmpeg_ir::design::units::Quantity {
        cadmpeg_ir::design::units::Quantity::of(self.length, self.mass, self.angle, self.time)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    None,
    Fixed(Dim),
    Joint {
        linear: Dim,
        angular: Dim,
    },
    MimicGearing,
    Switched {
        switch: &'static str,
        off: Dim,
        on: Dim,
    },
    Mode {
        force: Dim,
        acceleration: Dim,
    },
}

impl Unit {
    pub(crate) fn candidates(self) -> Vec<Dim> {
        match self {
            Self::None => Vec::new(),
            Self::Fixed(dim) => vec![dim],
            Self::Joint { linear, angular } => vec![linear, angular],
            Self::MimicGearing => {
                let mut out = vec![Dim::NONE];
                out.extend(DEGREES.over(DISTANCE));
                out.extend(DISTANCE.over(DEGREES));
                out
            }
            Self::Switched { off, on, .. } => vec![off, on],
            Self::Mode {
                force,
                acceleration,
            } => vec![force, acceleration],
        }
    }
}

const DISTANCE: Dim = Dim::new(1, 0, 0, 0, false);
const DEGREES: Dim = Dim::new(0, 0, 1, 0, true);
const MASS: Dim = Dim::new(0, 1, 0, 0, false);
const INERTIA: Dim = Dim::new(2, 1, 0, 0, false);
const FORCE: Dim = Dim::new(1, 1, 0, -2, false);
const TORQUE: Dim = Dim::new(2, 1, 0, -2, false);

#[derive(Debug, Clone, Copy)]
pub(crate) struct Attribute {
    pub(crate) schema: &'static str,
    pub(crate) name: &'static str,
    pub(crate) usd_type: &'static str,
    pub(crate) uniform: bool,
    pub(crate) value: Value,
    pub(crate) unit: Unit,
}

impl Attribute {
    /// An attribute with no unit.
    const fn new(
        schema: &'static str,
        name: &'static str,
        usd_type: &'static str,
        uniform: bool,
        value: Value,
    ) -> Self {
        Self {
            schema,
            name,
            usd_type,
            uniform,
            value,
            unit: Unit::None,
        }
    }

    const fn measured(self, unit: Unit) -> Self {
        Self { unit, ..self }
    }

    /// A real whose unit depends on the joint degree of freedom.
    const fn joint(
        schema: &'static str,
        name: &'static str,
        usd_type: &'static str,
        uniform: bool,
        [linear, angular]: [Dim; 2],
    ) -> Self {
        Self::new(schema, name, usd_type, uniform, Value::Real)
            .measured(Unit::Joint { linear, angular })
    }

    /// Whether `name` is the name of the attribute for `instance`.
    pub(crate) fn is_named(&self, instance: Option<&str>, name: &str) -> bool {
        match (instance, self.name.split_once("{}")) {
            (Some(instance), Some((before, after))) => {
                name.strip_prefix(before)
                    .and_then(|rest| rest.strip_prefix(instance))
                    == Some(after)
            }
            _ => self.name == name,
        }
    }

    pub(crate) fn instance_name(&self, instance: Option<&str>) -> String {
        match instance {
            Some(instance) => self.name.replace("{}", instance),
            None => self.name.to_owned(),
        }
    }
}

struct Solver {
    name: &'static str,
    holders: &'static [(&'static str, Holder)],
    attributes: &'static [Attribute],
}

const SOLVERS: &[Solver] = &[
    Solver {
        name: "physx",
        holders: table::HOLDERS,
        attributes: table::ATTRIBUTES,
    },
    Solver {
        name: "newton",
        holders: newton::HOLDERS,
        attributes: newton::ATTRIBUTES,
    },
    Solver {
        name: "mujoco",
        holders: mujoco::HOLDERS,
        attributes: mujoco::ATTRIBUTES,
    },
];

const BUILT_IN: &[(&str, &str)] = &[
    ("MjcEqualityJointAPI", "NewtonMimicAPI"),
    ("MjcJointAPI", "NewtonJointAPI"),
    ("NewtonArticulationRootAPI", "PhysicsArticulationRootAPI"),
];

pub(crate) fn applied<'l>(prim: &Prim<'l>) -> BTreeSet<&'l str> {
    let mut schemas = prim.api_schemas();
    let built_in: Vec<&'static str> = BUILT_IN
        .iter()
        .filter(|(schema, _)| schemas.contains(schema))
        .map(|(_, built_in)| *built_in)
        .collect();
    schemas.extend(built_in);
    schemas
}

fn carried(schema: &str) -> Option<(&'static str, Holder)> {
    SOLVERS.iter().find_map(|solver| {
        solver
            .holders
            .iter()
            .find(|(name, _)| *name == schema)
            .map(|(_, holder)| (solver.name, *holder))
    })
}

pub(crate) fn holder(schema: &str) -> Option<Holder> {
    carried(schema).map(|(_, holder)| holder)
}

pub(crate) fn solver(schema: &str) -> Option<&'static str> {
    carried(schema).map(|(solver, _)| solver)
}

pub(crate) fn attributes(schema: &str) -> impl Iterator<Item = &'static Attribute> + '_ {
    SOLVERS
        .iter()
        .flat_map(|solver| solver.attributes)
        .filter(move |attribute| attribute.schema == schema)
}

/// The attributes that the codec carries for the applied schemas of a prim.
pub(crate) struct Carried<'n>(Vec<(&'static Attribute, Option<&'n str>)>);

impl<'n> Carried<'n> {
    pub(crate) fn by(schemas: &BTreeSet<&'n str>) -> Self {
        let carried = schemas.iter().flat_map(|schema| {
            let (base, instance) = split(schema);
            attributes(base).map(move |attribute| (attribute, instance))
        });
        Self(carried.collect())
    }

    pub(crate) fn holds(&self, name: &str) -> bool {
        self.0
            .iter()
            .any(|(attribute, instance)| attribute.is_named(*instance, name))
    }
}

pub(crate) fn split(schema: &str) -> (&str, Option<&str>) {
    match schema.split_once(':') {
        Some((base, instance)) => (base, Some(instance)),
        None => (schema, None),
    }
}

pub(crate) fn namespace(base: &str, instance: Option<&str>) -> Option<String> {
    let namespace = attributes(base)
        .next()
        .and_then(|attribute| attribute.name.split(':').next())?;
    Some(match instance {
        Some(instance) => format!("{namespace}:{instance}:"),
        None => format!("{namespace}:"),
    })
}

/// The properties of `prim` in the namespace of `schema` that no applied
/// schema carries.
pub(crate) fn uncarried(prim: &Prim<'_>, schema: &str, carried: &Carried<'_>) -> Vec<String> {
    let (base, instance) = split(schema);
    let Some(prefix) = namespace(base, instance) else {
        return Vec::new();
    };
    prim.property_names()
        .into_iter()
        .filter(|name| name.starts_with(&prefix) && !carried.holds(name))
        .map(str::to_owned)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Freedom {
    Linear,
    Angular,
}

pub(crate) fn axis_freedom(axis: &str) -> Option<Freedom> {
    if axis.starts_with("rot") || axis == "angular" {
        Some(Freedom::Angular)
    } else if axis.starts_with("trans") || matches!(axis, "linear" | "distance") {
        Some(Freedom::Linear)
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Read {
    Bool(bool),
    Integer(i64),
    Real(f64, Dim),
    Reals(Vec<f64>, Dim),
    Token(String),
    Tokens(Vec<String>),
    Targets(Vec<String>),
}

pub(crate) fn read(
    stage: &Stage<'_>,
    prim: &Prim<'_>,
    schema: &str,
    freedom: Option<Freedom>,
    issues: &mut Issues,
) -> Vec<(String, Read)> {
    let (base, instance) = split(schema);
    let freedom = instance.and_then(axis_freedom).or(freedom);
    let mut out = Vec::new();
    for spec in attributes(base) {
        let name = spec.instance_name(instance);
        if spec.value == Value::Targets {
            let targets = prim.relationship_targets(&name);
            if !targets.is_empty() {
                out.push((name, Read::Targets(targets)));
            } else if !prim.authored_relationship_targets(&name).is_empty() {
                out.push((name, Read::Targets(Vec::new())));
            }
            continue;
        }
        if !prim.has_attribute(&name) {
            continue;
        }
        let Some(value) = attribute(prim, &name, issues) else {
            continue;
        };
        let unit = if matches!(spec.value, Value::Real | Value::Reals) {
            resolve(spec.unit, stage, prim, instance, freedom, issues)
        } else {
            Some(Dim::NONE)
        };
        let read = match spec.value {
            Value::Bool => one(&value, Typed::bools).map(Read::Bool),
            Value::Integer => one(&value, Typed::integers)
                .and_then(|value| i64::try_from(value).ok())
                .map(Read::Integer),
            Value::Real => value
                .numbers()
                .filter(|values| !value.array && values.len() == 1)
                .and_then(|values| values.first().copied())
                .and_then(|number| unit.map(|dim| Read::Real(number, dim))),
            Value::Reals => value
                .numbers()
                .and_then(|values| unit.map(|dim| Read::Reals(values, dim))),
            Value::Token => one(&value, Typed::texts).map(Read::Token),
            Value::Tokens => value.texts().map(|values| Read::Tokens(values.to_vec())),
            Value::Targets => None,
        };
        match read {
            Some(read) => out.push((name, read)),
            None => issues.malformed(prim, &name, "the value does not have its schema's kind"),
        }
    }
    out
}

fn resolve(
    unit: Unit,
    stage: &Stage<'_>,
    prim: &Prim<'_>,
    instance: Option<&str>,
    freedom: Option<Freedom>,
    issues: &mut Issues,
) -> Option<Dim> {
    let of = |freedom: Freedom| match freedom {
        Freedom::Linear => DISTANCE,
        Freedom::Angular => DEGREES,
    };
    Some(match unit {
        Unit::None => Dim::NONE,
        Unit::Fixed(dim) => dim,
        Unit::Joint { linear, angular } => match freedom? {
            Freedom::Linear => linear,
            Freedom::Angular => angular,
        },
        Unit::MimicGearing => {
            let follower = freedom?;
            let reference = match instance {
                Some(instance) => {
                    let axis = format!("physxMimicJoint:{instance}:referenceJointAxis");
                    crate::schema::token(prim, &axis, issues)
                        .as_deref()
                        .and_then(axis_freedom)
                        .unwrap_or(Freedom::Angular)
                }
                None => prim
                    .relationship_targets("newton:mimicJoint")
                    .first()
                    .and_then(|leader| stage.find(leader)?.type_name())
                    .and_then(JointType::of)
                    .map_or(follower, JointType::freedom),
            };
            of(follower).over(of(reference))?
        }
        Unit::Switched { switch, off, on } => {
            if crate::schema::boolean(prim, switch, issues).unwrap_or(false) {
                on
            } else {
                off
            }
        }
        Unit::Mode {
            force,
            acceleration,
        } => match crate::schema::token(prim, "physxForce:mode", issues).as_deref() {
            Some("force") => force,
            _ => acceleration,
        },
    })
}

#[cfg(test)]
mod tests;
