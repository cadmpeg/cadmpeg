// SPDX-License-Identifier: Apache-2.0
//! Physics scenes and the settings of the carried solver schemas (spec
//! §16.7, §16.8, §16.9).
//!
//! Settings are collected during the traversal and resolved after it, when
//! the joints and occurrences that their relationships name exist. Values
//! are scaled to millimetres, kilograms, and radians.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_ir::physics::solver::{SolverSettings, SolverTarget, SolverValue};
use cadmpeg_ir::physics::PhysicsScene;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};

use crate::schema::physx::{Dim, Freedom, Holder, Read};
use crate::stage::Prim;

#[derive(Debug)]
pub(super) struct PendingSettings {
    path: String,
    solver: &'static str,
    schema: String,
    target: Option<SolverTarget>,
    values: Vec<(String, Read)>,
}

pub(super) fn is_scene_type(type_name: Option<&str>) -> bool {
    type_name == Some("PhysicsScene")
}

impl super::Builder<'_, '_, '_, '_> {
    pub(super) fn physx(
        &mut self,
        prim: &Prim<'_>,
        holders: &[Holder],
        target: Option<&SolverTarget>,
        freedom: Option<Freedom>,
    ) {
        let authored = prim.api_schemas();
        let applied = crate::schema::physx::applied(prim);
        let carried = crate::schema::physx::Carried::by(&applied);
        for schema in applied {
            let (base, _) = crate::schema::physx::split(schema);
            if !crate::schema::physx::holder(base).is_some_and(|holder| holders.contains(&holder)) {
                continue;
            }
            let Some(solver) = crate::schema::physx::solver(base) else {
                continue;
            };
            let mut unread = Vec::new();
            let values = crate::schema::physx::read(
                self.stage,
                prim,
                schema,
                freedom,
                &mut self.issues,
                &mut unread,
            );
            for name in unread {
                self.tallies
                    .solver_properties
                    .push(format!("{}.{name}", prim.path));
            }
            if values.is_empty() && !authored.contains(schema) {
                continue;
            }
            for name in crate::schema::physx::uncarried(prim, schema, &carried) {
                self.tallies
                    .solver_properties
                    .push(format!("{}.{name}", prim.path));
            }
            self.pending_physx.push(PendingSettings {
                path: prim.path.clone(),
                solver,
                schema: schema.to_owned(),
                target: target.cloned(),
                values,
            });
        }
    }

    pub(super) fn scene(&mut self, prim: &Prim<'_>) -> Result<(), cadmpeg_core::CodecError> {
        let data = crate::schema::physics::scene(prim, &mut self.issues);
        let id = crate::ids::physics_scene(&prim.path);
        let gravity_direction = data
            .gravity_direction
            .and_then(|[x, y, z]| UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(x, y, z)));
        if data.gravity_direction.is_some() && gravity_direction.is_none() {
            self.tallies
                .physics_properties
                .push(format!("{}.physics:gravityDirection", prim.path));
        }
        let scale = self.scale;
        let gravity_magnitude = data
            .gravity_magnitude
            .filter(|value| value.is_finite() && *value >= 0.0)
            .and_then(|value| NonNegativeReal::new(value * scale));
        if data.gravity_magnitude.is_some() && gravity_magnitude.is_none() {
            self.tallies
                .physics_properties
                .push(format!("{}.physics:gravityMagnitude", prim.path));
        }
        self.ir.model.physics_scenes.push(PhysicsScene {
            name: Some(prim.display_name().to_owned()),
            gravity_direction,
            gravity_magnitude,
            ..PhysicsScene::new(id.clone())
        });
        self.admit("usd_physics_scene")?;
        self.physx(
            prim,
            &[Holder::Scene],
            Some(&SolverTarget::Scene { scene: id }),
            None,
        );
        Ok(())
    }

    pub(super) fn physx_factor(&self, dim: Dim) -> f64 {
        let radians = if dim.degrees {
            cadmpeg_ir::design::units::UnitSymbol::Deg.canonical().0
        } else {
            1.0
        };
        dim.dimension()
            .factor(self.scale, self.kilograms_per_unit, radians, 1.0)
    }

    fn physx_target(
        &self,
        path: &str,
        occurrences: &std::collections::BTreeSet<cadmpeg_ir::ids::OccurrenceId>,
    ) -> Option<SolverTarget> {
        let prim = self.stage.find(path)?;
        if prim
            .type_name()
            .and_then(crate::schema::physics::JointType::of)
            .is_some()
        {
            return self
                .joint_features
                .get(&crate::ids::joint(path))
                .map(|feature| SolverTarget::Joint {
                    joint: feature.clone(),
                });
        }
        let occurrence = crate::ids::occurrence(path);
        occurrences
            .contains(&occurrence)
            .then_some(SolverTarget::Occurrence { occurrence })
    }

    pub(super) fn finish_physx(&mut self) -> Result<(), cadmpeg_core::CodecError> {
        let occurrences = self
            .ir
            .model
            .occurrences
            .iter()
            .map(|o| o.id.clone())
            .collect();
        for pending in std::mem::take(&mut self.pending_physx) {
            let Some(target) = pending.target else {
                let names = if pending.values.is_empty() {
                    vec![pending.schema]
                } else {
                    pending.values.into_iter().map(|(name, _)| name).collect()
                };
                for name in names {
                    self.tallies
                        .solver_properties
                        .push(format!("{}.{name}", pending.path));
                }
                continue;
            };
            let mut values = BTreeMap::new();
            for (name, read) in pending.values {
                let value = match read {
                    Read::Bool(value) => Some(SolverValue::Bool { value }),
                    Read::Integer(value) => Some(SolverValue::Integer { value }),
                    Read::Token(value) => Some(SolverValue::Token { value }),
                    Read::Tokens(values) => Some(SolverValue::Tokens { values }),
                    Read::Real(value, _) if value.is_infinite() => Some(SolverValue::Unbounded {
                        negative: value < 0.0,
                    }),
                    Read::Real(value, dim) => {
                        FiniteReal::new(value * self.physx_factor(dim)).map(|value| {
                            SolverValue::Real {
                                value,
                                dimension: dim.dimension(),
                            }
                        })
                    }
                    Read::Reals(values, dim) => {
                        let factor = self.physx_factor(dim);
                        values
                            .iter()
                            .map(|value| FiniteReal::new(value * factor))
                            .collect::<Option<Vec<_>>>()
                            .map(|values| SolverValue::Reals {
                                values,
                                dimension: dim.dimension(),
                            })
                    }
                    Read::Targets(paths) => (!paths.is_empty())
                        .then(|| {
                            paths
                                .iter()
                                .map(|path| self.physx_target(path, &occurrences))
                                .collect::<Option<Vec<_>>>()
                                .map(|targets| SolverValue::Targets {
                                    targets: targets.into_iter().map(Into::into).collect(),
                                })
                        })
                        .flatten(),
                };
                match value {
                    Some(value) => {
                        values.insert(name, value);
                    }
                    None => self
                        .tallies
                        .solver_properties
                        .push(format!("{}.{name}", pending.path)),
                }
            }
            self.ir.model.solver_settings.push(SolverSettings {
                values,
                ..SolverSettings::new(
                    crate::ids::solver_settings(&pending.path, &pending.schema),
                    pending.solver.to_owned(),
                    pending.schema,
                    target.into(),
                )
            });
            self.admit("usd_solver_settings")?;
        }
        Ok(())
    }
}
