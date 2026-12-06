// SPDX-License-Identifier: Apache-2.0
//! The part's configurations (§5.11).
//!
//! `SolidWorks` configurations are peers, so the base is the configuration
//! active at decode, which states no overrides. Another configuration states
//! the material it assigns where that differs from the active one's. Its
//! parameter values are compared with the inherited expressions evaluated
//! in that configuration. A different value replaces the expression with a
//! literal, or is held as a cache with a loss if the expression is unread.
//!
//! Interim: the decoder reads a feature's suppression from the history,
//! which every configuration shares, so no configuration states a
//! suppression of its own, and a loss names each configuration whose own
//! suppression is unread (DI-110).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::configuration::{
    DesignConfiguration, MaterialOverride, MaterialRef, Overrides,
};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::document::SourceMeta;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Body;

use crate::history::project::neutral_configuration_id;
use crate::loss::{NamedCount, SldprtLossCode};
use crate::records::{Configuration, FeatureHistory};

mod alternatives;
pub(super) mod definitions;
pub(super) mod values;

/// The configurations of a scope and the active one.
#[derive(Default)]
pub(super) struct Configurations {
    pub(super) records: Vec<DesignConfiguration>,
    pub(super) active: Option<ConfigurationId>,
}

/// The configurations of the histories, or none where the document's active
/// configuration does not resolve to one of them: a scope with
/// configurations names its active one (part 10), and a loss in `losses`
/// names them.
pub(super) fn configurations(
    histories: &[FeatureHistory],
    source: Option<&SourceMeta>,
    scope: &ProductDefinitionId,
    losses: &mut Vec<LossNote>,
) -> Result<Configurations, CodecError> {
    let native = histories
        .iter()
        .flat_map(|history| &history.configurations)
        .collect::<Vec<_>>();
    let selectors = native
        .iter()
        .map(|configuration| {
            (
                Some(configuration.name.as_str()),
                configuration.partition_index(),
            )
        })
        .collect::<Vec<_>>();
    let Some(active) = crate::decode::active_configuration_position(source, &selectors) else {
        let mut named = NamedCount::default();
        for configuration in &native {
            named.push(neutral_configuration_id(&configuration.id)?.as_str());
        }
        if !named.is_empty() {
            losses.push(
                SldprtLossCode::DesignConfigurationActiveUnread.note(format!(
                    "{} configurations state no design configuration: the document's active \
                 configuration resolves to none of them: {named}",
                    named.count()
                )),
            );
        }
        return Ok(Configurations::default());
    };
    let listed = histories
        .iter()
        .filter(|history| !history.configurations.is_empty())
        .count()
        == 1;
    let base_material = native[active].material.as_deref();
    let mut records = Vec::with_capacity(native.len());
    for configuration in &native {
        let materials = configuration
            .material
            .as_deref()
            .filter(|material| Some(*material) != base_material)
            .and_then(|material| NonBlankString::new(material.to_owned()))
            .map(|material| MaterialOverride {
                target: None,
                material: MaterialRef::Named(material),
            })
            .into_iter()
            .collect();
        records.push(DesignConfiguration {
            id: neutral_configuration_id(&configuration.id)?,
            scope: scope.clone(),
            name: NonBlankString::new(configuration.name.clone()),
            position: listed.then_some(configuration.ordinal),
            parent: None,
            comment: None,
            overrides: Overrides::default(),
            active_arrangements: BTreeSet::new(),
            materials,
            native_ref: native_record_id(configuration.id.clone()),
            unstated: None,
        });
    }
    let active = records.get(active).map(|record| record.id.clone());
    Ok(Configurations { records, active })
}

/// The note naming the bodies of `geometry` outside `current`, the active
/// configuration's bodies, in a part whose feature tree holds no feature.
/// The scope lists them with its unproduced bodies (§5.5): a scope with no
/// root container has no position for the stored state of a configuration
/// that is not active.
pub(super) fn unplaced(geometry: &[Body], current: &[BodyId]) -> Option<LossNote> {
    let current = current.iter().collect::<HashSet<_>>();
    let mut named = NamedCount::default();
    for body in geometry.iter().filter(|body| !current.contains(&body.id)) {
        named.push(body.id.as_str());
    }
    (!named.is_empty()).then(|| {
        SldprtLossCode::DesignConfigurationStateUnplaced.note(format!(
            "{} bodies the geometry holds outside the active configuration's bodies are \
             unproduced bodies of the scope: the feature tree holds no feature, and a scope \
             with no root container has no position for the stored state of a configuration \
             that is not active: {named}",
            named.count()
        ))
    })
}

/// Bodies outside the current state whose configuration evaluation is unresolved.
pub(super) fn unassigned_bodies(
    geometry: &[Body],
    current: &[BodyId],
    retired: &BTreeMap<String, ConfigurationId>,
    losses: &mut Vec<LossNote>,
) -> BTreeSet<BodyId> {
    let current = current.iter().collect::<HashSet<_>>();
    let bodies = geometry
        .iter()
        .filter(|body| !current.contains(&body.id) && !retired.contains_key(body.id.as_str()))
        .map(|body| body.id.clone())
        .collect::<BTreeSet<_>>();
    if !bodies.is_empty() {
        let mut named = NamedCount::default();
        for body in &bodies {
            named.push(body.as_str());
        }
        losses.push(
            SldprtLossCode::DesignConfigurationBodyUnplaced.note(format!(
                "{} bodies outside the current state have no resolved configuration evaluation; \
                 they are retained under the root definition without a configuration \
                 assignment: {named}",
                bodies.len()
            )),
        );
    }
    bodies
}

/// The note naming the configurations that are not active and state no
/// suppression of `features`, which the decoder does not read.
pub(super) fn unread_states(
    configurations: &Configurations,
    features: &[Feature],
) -> Option<LossNote> {
    let Configurations { records, active } = configurations;
    if features.is_empty() {
        return None;
    }
    let mut suppression = NamedCount::default();
    for record in records {
        if active.as_ref() != Some(&record.id) {
            suppression.push(record.id.as_str());
        }
    }
    (!suppression.is_empty()).then(|| {
        SldprtLossCode::DesignConfigurationSuppressionUnread.note(format!(
            "{} configurations state no suppression of their own: the decoder reads one \
             suppression state per feature, which every configuration shares: {suppression}",
            suppression.count()
        ))
    })
}

pub(super) fn native_with_active<'a>(
    histories: &'a [FeatureHistory],
    source: Option<&SourceMeta>,
) -> Option<(Vec<&'a Configuration>, usize)> {
    let native = histories
        .iter()
        .flat_map(|history| &history.configurations)
        .collect::<Vec<_>>();
    let selectors = native
        .iter()
        .map(|configuration| {
            (
                Some(configuration.name.as_str()),
                configuration.partition_index(),
            )
        })
        .collect::<Vec<_>>();
    let active = crate::decode::active_configuration_position(source, &selectors)?;
    Some((native, active))
}
