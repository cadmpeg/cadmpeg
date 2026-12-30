// SPDX-License-Identifier: Apache-2.0
//! Small assemblies whose current product is not the one their stored
//! occurrences show, each with the product it states written out by hand from
//! CADIR v11 §4, §5.4, §5.5, §5.11, §6.7 and §8.1.
//!
//! The root definition is `root`. The parts are boxes with one corner at the
//! origin: `short` is 10 by 20 by 10 mm, `tall` 10 by 20 by 20 mm and `long`
//! 10 by 20 by 30 mm. Where a document has a sub-assembly, it is `arm`, which
//! holds the occurrence `arm.short` at its origin and `arm.tall` at x = 40 mm.

mod build;
mod documents;
mod pairs;

use cadmpeg_ir::design::ids::{ConfigurationId, EvaluationId};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::queries::presence::Absence;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::ids::mint;

pub use documents::documents;
pub use pairs::{pairs, Pair};

/// A document, and the product it states.
#[derive(Debug, Clone)]
pub struct StatedProduct {
    /// What the document shows about resolution.
    pub name: &'static str,
    /// The document. It has no validation error.
    pub ir: CadIr,
    /// Every instance below the root definition in the current state, an outer
    /// one before those inside it.
    pub current: Vec<Instance>,
    /// The same, in states that a caller asks for by name.
    pub named: Vec<(State, Vec<Instance>)>,
    /// The issue that keeps consumers from showing [`Self::current`].
    pub pending: Option<u32>,
}

/// A state of the root definition's scope that a caller asks for by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// The configuration, with the current geometry.
    Configuration(ConfigurationId),
    /// The stored evaluation, with the configuration that it is a state of.
    Evaluation(EvaluationId),
}

/// One instance of a product, as its document states it.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    /// The occurrences from the root definition down to the instance.
    pub path: &'static [&'static str],
    /// The definition in force at the last occurrence.
    pub prototype: &'static str,
    /// The place in the document; `None` where an occurrence of the path
    /// states no placement.
    pub placement: Option<Transform>,
    /// No occurrence of the path is hidden.
    pub visible: bool,
    /// Why the instance, or the nearest one above it that is, is out of the
    /// product.
    pub absence: Option<Absence>,
    /// The configuration of the prototype that the last occurrence selects.
    pub configuration: Option<&'static str>,
    /// The named representation of the prototype that the last occurrence
    /// selects.
    pub representation: Option<&'static str>,
    /// The bodies that the instance itself shows where it is in the product.
    pub bodies: &'static [&'static str],
}

impl Instance {
    /// The path as the document names it.
    #[must_use]
    pub fn occurrence_path(&self) -> OccurrencePath {
        occurrence_path(self.path)
    }

    fn new(
        path: &'static [&'static str],
        prototype: &'static str,
        placement: impl Into<Option<Transform>>,
        bodies: &'static [&'static str],
    ) -> Self {
        Self {
            path,
            prototype,
            placement: placement.into(),
            visible: true,
            absence: None,
            configuration: None,
            representation: None,
            bodies,
        }
    }

    fn hidden(self) -> Self {
        Self {
            visible: false,
            ..self
        }
    }

    fn absent(self, absence: Absence) -> Self {
        Self {
            absence: Some(absence),
            ..self
        }
    }
}

/// The bodies that `instances` show and their places, in one order: the
/// product with its paths left out. A body whose place is not stated is not
/// one of them.
#[must_use]
pub fn shown(instances: &[Instance]) -> Vec<(BodyId, Transform)> {
    ordered(
        instances
            .iter()
            .filter(|instance| instance.absence.is_none())
            .filter_map(|instance| Some((instance, instance.placement?)))
            .flat_map(|(instance, placement)| {
                instance
                    .bodies
                    .iter()
                    .map(move |key| (body(key), placement))
            })
            .collect(),
    )
}

/// `placed` in the order of [`shown`].
#[must_use]
pub fn ordered(mut placed: Vec<(BodyId, Transform)>) -> Vec<(BodyId, Transform)> {
    placed.sort_by(|(a, at), (b, to)| {
        let lanes = |placement: &Transform| placement.affine_rows().concat();
        a.cmp(b).then_with(|| {
            lanes(at)
                .into_iter()
                .zip(lanes(to))
                .map(|(x, y)| x.total_cmp(&y))
                .find(|order| order.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    placed
}

/// The identity of the definition `key` of a document.
#[must_use]
pub fn definition(key: &str) -> ProductDefinitionId {
    mint(&format!("test:product:definition#{key}"))
}

/// The identity of the occurrence `key` of a document.
#[must_use]
pub fn occurrence(key: &str) -> OccurrenceId {
    mint(&format!("test:product:occurrence#{key}"))
}

/// The identity of the configuration `key` of a document.
#[must_use]
pub fn configuration(key: &str) -> ConfigurationId {
    mint(&format!("test:product:configuration#{key}"))
}

/// The identity of the body `key` of a document.
#[must_use]
pub fn body(key: &str) -> BodyId {
    mint(&format!("test:{key}:body#0"))
}

/// The path of the occurrences `keys`.
#[must_use]
pub fn occurrence_path(keys: &[&str]) -> OccurrencePath {
    OccurrencePath(
        keys.iter()
            .map(|key| PathStep::new(StepRef::Occurrence(occurrence(key))))
            .collect(),
    )
}
