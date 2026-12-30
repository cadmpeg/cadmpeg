// SPDX-License-Identifier: Apache-2.0
//! The record roster of a design that writes a timeline (f3d.md
//! §3.1, "Records of a Base Feature design"): every record at the index its
//! role fixes, written from its layout template or its stated form, and the
//! archive members around them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod act;
mod bodies;
mod browser;
mod component;
pub(super) mod extrude;
mod fixed;
mod owned;
pub(super) mod planes;
pub(super) mod revolve;
mod rows;
pub(super) mod segment;
pub(super) mod sketches;
pub(super) mod swept;
mod units;
pub(super) mod values;
mod views;

use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::ListedExportLoss;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;

use super::frames::DesignRecords;
use super::{Culprit, Part, RecordFailure};
use crate::writer::generate::presentation::TypeRow;
use cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator;
use cadmpeg_f3d_native::records::references::DesignClassTag;
use extrude::ExtrudeRecords;
use planes::PlaneRecords;
use revolve::RevolveRecords;
use segment::TypeTable;
use sketches::SketchRoster;
use swept::{ItemState, Place, RolledBody, Standing};
use values::Values;

pub(super) const ASSET_SETTINGS: u32 = 0;
pub(super) const ASSET_MANAGER: u32 = 1;
const ZERO_RECORD: u32 = 2;
pub(super) const AGGREGATE: u32 = 3;
pub(super) const NAMING_SPACE: u32 = 6;
/// The family discriminator of every parameter record the roster writes: the
/// value of every parameter record in a Design stream whose component naming
/// space is record [`NAMING_SPACE`] (f3d-open-items.md DR-911, DR-917).
pub(super) const PARAMETER_DISCRIMINATOR: DesignParameterDiscriminator =
    DesignParameterDiscriminator::Code6;
const DESIGN_OWNER: u32 = 7;
const SKETCHES: u32 = 10;
pub(super) const PARAMETER_COLLECTION: u32 = 17;
const ALTERNATE_OWNERS: u32 = 19;
/// The record of type `F670456D-872C-4818-95E9-DE115B264ACA`.
pub(super) const RECORD_23: u32 = 23;
pub(super) const ORIGIN: u32 = 24;
pub(super) const ROOT_INSTANCE: u32 = 43;
const UNIT_ROOT: u32 = 46;
const NAMED_VIEWS: u32 = 163;
const LIGHTING: u32 = 172;
const BODIES_ROOT: u32 = 191;
const DESIGN_COMPANION: u32 = 192;
const PARAMETER_OWNER: u32 = 193;
const SNAPSHOT_MAP: u32 = 195;
const SNAPSHOT_MAP_COMPANION: u32 = 196;
const BODY_MAP: u32 = 197;
pub(super) const CONTEXT: u32 = 198;
pub(super) const SCOPE: u32 = 209;
pub(super) const ACT_COMPONENT: u32 = 2;
const PARAMETER_COMPANION: u32 = 219;
const EXTENSION: u32 = 225;
const BODY_RECORDS: u32 = 10;
const BASE_FEATURE_ITEM: [u32; 7] = [209, 210, 211, 212, 213, 214, 223];

#[derive(Clone, Copy)]
pub(super) struct BodyIndices {
    pub(super) design: u32,
    pub(super) parameter: u32,
    pub(super) design_scene: [u32; 3],
    pub(super) parameter_scene: [u32; 3],
    pub(super) tracking: u32,
    pub(super) node: u32,
}

pub(in crate::writer::generate::design) struct ItemRecords<'a> {
    kind: ItemKind<'a>,
    pub(in crate::writer::generate::design) place: Place,
}

enum ItemKind<'a> {
    Extrude {
        plan: &'a super::extrude::ExtrudePlan<'a>,
        records: ExtrudeRecords,
    },
    Revolve {
        plan: &'a super::revolve::RevolvePlan<'a>,
        records: RevolveRecords,
    },
}

impl<'a> ItemRecords<'a> {
    fn allocate(
        item: &'a super::item::Item<'a>,
        next: u32,
        rows: &mut Vec<(u32, TypeRow)>,
        (identity, ordinal): (u64, u32),
        state: Option<ItemState>,
        body_rows: &[TypeRow; 5],
    ) -> Result<(Self, u32), CodecError> {
        let (kind, mut next) = match item {
            super::item::Item::Extrude(plan) => {
                let (records, next) = ExtrudeRecords::allocate(plan, next, rows)?;
                (ItemKind::Extrude { plan, records }, next)
            }
            super::item::Item::Revolve(plan) => {
                let (records, next) = RevolveRecords::allocate(plan, next, rows)?;
                (ItemKind::Revolve { plan, records }, next)
            }
        };
        let standing = match state {
            Some(state) => Standing::Built(state),
            None => {
                let &[reference, scene_node, scene_box, auxiliary, node] = body_rows;
                let mut take = swept::allocator(&mut next, rows);
                Standing::RolledBack(RolledBody {
                    reference: take(reference)?,
                    scene: [take(scene_node)?, take(scene_box)?, take(auxiliary)?],
                    node: take(node)?,
                })
            }
        };
        Ok((
            Self {
                kind,
                place: Place {
                    identity,
                    ordinal,
                    standing,
                },
            },
            next,
        ))
    }

    pub(in crate::writer::generate::design) fn scope(&self) -> u32 {
        match &self.kind {
            ItemKind::Extrude { records, .. } => records.scope.record,
            ItemKind::Revolve { records, .. } => records.scope.record,
        }
    }

    pub(in crate::writer::generate::design) fn after(&self) -> usize {
        match &self.kind {
            ItemKind::Extrude { plan, .. } => plan.after,
            ItemKind::Revolve { plan, .. } => plan.after,
        }
    }

    pub(in crate::writer::generate::design) fn sketch(&self) -> usize {
        match &self.kind {
            ItemKind::Extrude { plan, .. } => plan.sketch,
            ItemKind::Revolve { plan, .. } => plan.sketch,
        }
    }

    pub(in crate::writer::generate::design) fn family(&self) -> &'static str {
        match &self.kind {
            ItemKind::Extrude { .. } => extrude::FAMILY,
            ItemKind::Revolve { .. } => revolve::FAMILY,
        }
    }

    pub(in crate::writer::generate::design) fn counter(&self) -> &'static str {
        match &self.kind {
            ItemKind::Extrude { .. } => extrude::COUNTER,
            ItemKind::Revolve { .. } => revolve::COUNTER,
        }
    }

    pub(in crate::writer::generate::design) fn owners(&self) -> Vec<u32> {
        match &self.kind {
            ItemKind::Extrude { records, .. } => records.owners(),
            ItemKind::Revolve { records, .. } => records.owners(),
        }
    }

    /// The members the `B65B5682` record lists for the item, in its order.
    pub(in crate::writer::generate::design) fn context_members(&self) -> Vec<u32> {
        match &self.kind {
            ItemKind::Extrude { records, .. } => records.context_members(),
            ItemKind::Revolve { records, .. } => records.context_members(),
        }
    }

    fn parameters(&self) -> Vec<u32> {
        match &self.kind {
            ItemKind::Extrude { records, .. } => records.parameters(),
            ItemKind::Revolve { records, .. } => records.parameters(),
        }
    }

    pub(in crate::writer::generate::design) fn dependencies(
        &self,
        component: u32,
        profile: u32,
    ) -> (
        Vec<super::base_feature::Dependency>,
        Vec<super::base_feature::Dependency>,
    ) {
        match &self.kind {
            ItemKind::Extrude { records, .. } => records.dependencies(component, profile),
            ItemKind::Revolve { records, .. } => records.dependencies(component, profile),
        }
    }

    fn ancestors(&self) -> &'static [TypeRow] {
        match &self.kind {
            ItemKind::Extrude { .. } => &super::types::EXTRUDE_ANCESTORS,
            ItemKind::Revolve { .. } => &super::types::REVOLVE_ANCESTORS,
        }
    }

    fn feature(&self) -> &'a FeatureId {
        match &self.kind {
            ItemKind::Extrude { plan, .. } => plan.feature,
            ItemKind::Revolve { plan, .. } => plan.feature,
        }
    }

    fn write(&self, ctx: &Context<'_>, out: &mut DesignRecords) -> Result<(), RecordFailure> {
        let mut written = || {
            #[cfg(test)]
            if let Some(error) = super::requested_record_failure(&format_args!(
                "{}{}",
                if self.place.rolled().is_some() {
                    "rolled "
                } else {
                    ""
                },
                self.feature()
            )) {
                return Err(error);
            }
            match &self.kind {
                ItemKind::Extrude { plan, records } => {
                    extrude::write(ctx, plan, records, &self.place, out)
                }
                ItemKind::Revolve { plan, records } => {
                    revolve::write(ctx, plan, records, &self.place, out)
                }
            }
        };
        written().map_err(|error| RecordFailure {
            error,
            culprit: Some(Culprit::Item {
                feature: self.feature().clone(),
                rolled: self.place.rolled().is_some(),
            }),
        })
    }

    fn losses(&self, ctx: &Context<'_>) -> Vec<LossNote> {
        match &self.kind {
            ItemKind::Extrude { plan, records } => {
                extrude::losses(ctx, plan, records, self.place.rolled().is_none())
            }
            ItemKind::Revolve { plan, records } => {
                revolve::losses(ctx, plan, records, self.place.rolled().is_none())
            }
        }
    }
}

pub(super) struct Roster<'a> {
    pub(super) bodies: Vec<BodyIndices>,
    pub(super) parameters: Vec<u32>,
    pub(super) sketches: SketchRoster,
    pub(super) planes: Vec<PlaneRecords>,
    pub(super) items: Vec<ItemRecords<'a>>,
    pub(super) rolled: Vec<ItemRecords<'a>>,
    pub(super) next_identity: u64,
    pub(super) base_feature: bool,
    rows: Vec<(u32, TypeRow)>,
}

fn row_of(index: u32) -> Result<TypeRow, CodecError> {
    rows::ONE_BODY
        .iter()
        .find(|(at, _)| *at == index)
        .map(|(_, row)| *row)
        .ok_or_else(|| CodecError::malformed(format_args!("roster row {index}")))
}

struct Allocation<'a, 'r> {
    next: u32,
    identity: u64,
    entries: &'r mut Vec<(u32, TypeRow)>,
    items: Vec<ItemRecords<'a>>,
    rolled: Vec<ItemRecords<'a>>,
}

type Geometry<'a> = (&'a super::item::Item<'a>, Option<ItemState>);

impl<'a> Allocation<'a, '_> {
    fn items(&mut self, geometry: &[Geometry<'a>], position: usize) -> Result<(), CodecError> {
        let body_rows = [
            row_of(187)?,
            row_of(188)?,
            row_of(189)?,
            row_of(190)?,
            row_of(224)?,
        ];
        for (at, &(item, state)) in geometry.iter().enumerate() {
            if item.after() != position {
                continue;
            }
            let family = std::mem::discriminant(item);
            let ordinal = u32::try_from(
                geometry[..at]
                    .iter()
                    .filter(|(earlier, _)| std::mem::discriminant(*earlier) == family)
                    .count(),
            )
            .ok()
            .and_then(|earlier| earlier.checked_add(1))
            .ok_or_else(|| CodecError::NotImplemented("F3D family ordinal exceeds u32".into()))?;
            let (records, after) = ItemRecords::allocate(
                item,
                self.next,
                self.entries,
                (self.identity, ordinal),
                state,
                &body_rows,
            )?;
            self.next = after;
            self.identity = self.identity.checked_add(2).ok_or_else(identity_overflow)?;
            if state.is_some() {
                self.items.push(records);
            } else {
                self.rolled.push(records);
            }
        }
        Ok(())
    }

    fn one_identity(&mut self) -> Result<(), CodecError> {
        self.identity = self.identity.checked_add(1).ok_or_else(identity_overflow)?;
        Ok(())
    }
}

fn identity_overflow() -> CodecError {
    CodecError::NotImplemented("persistent identity overflow".into())
}

impl<'a> Roster<'a> {
    /// The one-body roster, with the ten records of each further body of
    /// `result_bodies`, one record of each user parameter, and then the
    /// records of each `Sketch` item, of the `WorkPlane` item before its
    /// first sketch, of the geometry `items` and of the `rolled` items after
    /// the timeline marker, in timeline order, at the indices from 225. The
    /// items replace the `Base Feature` item; the `k`-th commits history
    /// state `3 + k` after state `2 + k` (f3d.md §3.1, "History states"). A
    /// design with no body writes neither the `Base Feature` item nor the
    /// records of a result body (f3d.md §3.1, "Records of a design whose
    /// timeline holds no body").
    pub(super) fn new(
        result_bodies: &[RosterBody<'_>],
        parameters: usize,
        sketch_plan: &super::sketch::SketchPlan<'_>,
        items: &'a [super::item::Item<'a>],
        rolled: &'a [super::item::Item<'a>],
    ) -> Result<Self, CodecError> {
        let sketches = &sketch_plan.items;
        let bodies = result_bodies.len();
        let overflow = || CodecError::NotImplemented("Base Feature record index overflow".into());
        let mut entries = rows::ONE_BODY.to_vec();
        let base_feature = items.is_empty() && bodies > 0;
        if !base_feature {
            entries.retain(|(index, _)| !BASE_FEATURE_ITEM.contains(index));
        }
        let first = BodyIndices {
            design: 187,
            parameter: 215,
            design_scene: [188, 189, 190],
            parameter_scene: [220, 221, 222],
            tracking: 223,
            node: 224,
        };
        let mut indices = Vec::new();
        if bodies == 0 {
            let body_records = [
                first.design,
                first.parameter,
                first.tracking,
                first.node,
                DESIGN_COMPANION,
                PARAMETER_COMPANION,
            ]
            .into_iter()
            .chain(first.design_scene)
            .chain(first.parameter_scene)
            .chain(rolled.is_empty().then_some(BODIES_ROOT))
            .collect::<Vec<_>>();
            entries.retain(|(index, _)| !body_records.contains(index));
        } else {
            indices.push(first);
        }
        let mut next = EXTENSION;
        for _ in 1..bodies {
            let start = next;
            let at = |offset: u32| start.checked_add(offset).ok_or_else(overflow);
            let body = BodyIndices {
                design: at(0)?,
                parameter: at(1)?,
                design_scene: [at(2)?, at(3)?, at(4)?],
                parameter_scene: [at(5)?, at(6)?, at(7)?],
                tracking: at(8)?,
                node: at(9)?,
            };
            for (record, model) in [
                (body.design, 187),
                (body.parameter, 215),
                (body.design_scene[0], 188),
                (body.design_scene[1], 189),
                (body.design_scene[2], 190),
                (body.parameter_scene[0], 220),
                (body.parameter_scene[1], 221),
                (body.parameter_scene[2], 222),
                (body.tracking, 223),
                (body.node, 224),
            ] {
                entries.push((record, row_of(model)?));
            }
            indices.push(body);
            next = start.checked_add(BODY_RECORDS).ok_or_else(overflow)?;
        }
        let mut parameter_indices = Vec::with_capacity(parameters);
        for _ in 0..parameters {
            entries.push((next, super::types::PARAMETER));
            parameter_indices.push(next);
            next = next.checked_add(1).ok_or_else(overflow)?;
        }
        let geometry_len = items.len().checked_add(rolled.len()).ok_or_else(overflow)?;
        let mut geometry = Vec::<Geometry<'a>>::with_capacity(geometry_len);
        for (preceding, item) in (super::history::ROOT_STATE..).zip(items) {
            let body = result_bodies
                .iter()
                .position(|body| Some(body.id) == item.body())
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "the result body of {} is not written",
                        item.feature()
                    ))
                })?;
            let current = preceding
                .checked_add(1)
                .ok_or_else(|| CodecError::NotImplemented("history state overflow".into()))?;
            geometry.push((
                item,
                Some(ItemState {
                    body,
                    current,
                    preceding,
                }),
            ));
        }
        geometry.extend(rolled.iter().map(|item| (item, None)));
        let mut roster = SketchRoster::default();
        let mut planes = Vec::<PlaneRecords>::new();
        let mut allocation = Allocation {
            next,
            identity: super::base_feature::FIRST_IDENTITY,
            entries: &mut entries,
            items: Vec::new(),
            rolled: Vec::new(),
        };
        for (position, planned) in sketches.iter().enumerate() {
            allocation.items(&geometry, position)?;
            for _ in sketch_plan
                .planes
                .iter()
                .filter(|plane| plane.first == position)
            {
                let (records, after) =
                    PlaneRecords::allocate(position, allocation.next, allocation.entries)?;
                planes.push(records);
                allocation.next = after;
                allocation.one_identity()?;
            }
            let plane_scope = match planned.support {
                super::sketch::Support::Origin(_) => None,
                super::sketch::Support::Construction(index) => Some(
                    planes
                        .get(index)
                        .ok_or_else(|| {
                            CodecError::malformed(format_args!("construction plane {index}"))
                        })?
                        .scope,
                ),
            };
            allocation.next =
                roster.allocate(planned, plane_scope, allocation.next, allocation.entries)?;
            allocation.one_identity()?;
        }
        allocation.items(&geometry, sketches.len())?;
        let Allocation {
            identity,
            items: item_records,
            rolled: rolled_records,
            ..
        } = allocation;
        if rolled_records.len() != rolled.len() {
            return Err(CodecError::malformed(format_args!(
                "{} of {} rolled-back items stand in the timeline",
                rolled_records.len(),
                rolled.len()
            )));
        }
        let next_identity = if base_feature {
            identity.checked_add(1).ok_or_else(identity_overflow)?
        } else {
            identity
        };
        Ok(Self {
            bodies: indices,
            parameters: parameter_indices,
            sketches: roster,
            planes,
            items: item_records,
            rolled: rolled_records,
            next_identity,
            base_feature,
            rows: entries,
        })
    }

    pub(super) fn geometry(&self) -> impl Iterator<Item = &ItemRecords<'a>> {
        self.items.iter().chain(&self.rolled)
    }

    pub(super) fn rows(&self) -> &[(u32, TypeRow)] {
        &self.rows
    }

    fn writes(&self, index: u32) -> bool {
        self.rows.iter().any(|&(at, _)| at == index)
    }
}

pub(super) struct RosterBody<'a> {
    pub(super) id: &'a BodyId,
    pub(super) faces: usize,
    pub(super) edges: usize,
    pub(super) sheet: bool,
    pub(super) node_guid: String,
    pub(super) parameter_guid: String,
}

pub(super) struct Context<'a> {
    pub(super) table: TypeTable,
    pub(super) roster: Roster<'a>,
    pub(super) values: Values,
    pub(super) bodies: Vec<RosterBody<'a>>,
    pub(super) sketches: &'a [super::sketch::PlannedSketch<'a>],
    pub(super) planes: &'a [super::sketch::PlannedPlane<'a>],
    pub(super) timeline_value: ContextValue,
    pub(super) marker: usize,
    pub(super) configuration_names: Option<[String; 2]>,
}

pub(super) enum ContextValue {
    /// The value f3d.md §3.1 states for the design ("Records the timeline
    /// context names", "Design records of Sketch items").
    Stated(u64),
    /// The largest source ordinal of an owned parameter, for a design
    /// outside the f3d.md rules, with what puts it outside them.
    Chosen { value: u64, outside: String },
}

impl ContextValue {
    pub(super) fn of<'n>(
        names: impl IntoIterator<Item = &'n str>,
        sketches: &[super::sketch::PlannedSketch<'_>],
        planes: &[super::sketch::PlannedPlane<'_>],
        items: &[super::item::Item<'_>],
        rolled: &[super::item::Item<'_>],
    ) -> Self {
        let largest = || {
            let dimensions = sketches
                .iter()
                .flat_map(|sketch| &sketch.dimensions)
                .map(|dimension| dimension.parameter.ordinal);
            let planes = planes
                .iter()
                .filter_map(|plane| plane.parameters.as_ref())
                .flat_map(|parameters| parameters.iter().map(|parameter| parameter.ordinal));
            let owned = items
                .iter()
                .chain(rolled)
                .flat_map(|item| item.owned().into_iter().map(|owned| owned.ordinal));
            dimensions
                .chain(planes)
                .chain(owned)
                .max()
                .map_or(0, u64::from)
        };
        if !planes.is_empty() {
            return Self::Chosen {
                value: largest(),
                outside: "the timeline holds WorkPlane items".to_owned(),
            };
        }
        if !rolled.is_empty() {
            return Self::Chosen {
                value: largest(),
                outside: "the timeline holds items after the timeline marker".to_owned(),
            };
        }
        if items.len() > 1 {
            return Self::Chosen {
                value: largest(),
                outside: "the timeline holds more than one geometry item".to_owned(),
            };
        }
        if let [super::item::Item::Revolve(_)] = items {
            return Self::Chosen {
                value: largest(),
                outside: "the timeline holds a Revolve item".to_owned(),
            };
        }
        if items.is_empty() {
            if sketches.is_empty() {
                return Self::Stated(0);
            }
            return Self::Chosen {
                value: largest(),
                outside: "the timeline holds Sketch items and a Base Feature".to_owned(),
            };
        }
        let mut largest_number = 0;
        let mut renamed = Vec::new();
        for name in names {
            match owned_number(name) {
                Some(number) => largest_number = largest_number.max(number),
                None => renamed.push(name),
            }
        }
        if renamed.is_empty() {
            return Self::Stated(largest_number);
        }
        Self::Chosen {
            value: largest(),
            outside: format!("parameters not named d<n>: {}", renamed.join(" ")),
        }
    }

    pub(super) fn value(&self) -> u64 {
        match self {
            Self::Stated(value) | Self::Chosen { value, .. } => *value,
        }
    }
}

fn owned_number(name: &str) -> Option<u64> {
    let number = name.strip_prefix('d')?.parse::<u64>().ok()?;
    (format!("d{number}") == name).then_some(number)
}

impl Context<'_> {
    pub(super) fn configuration_parameters<'s>(
        &'s self,
        plan: &'s super::parameters::ParameterPlan,
    ) -> crate::writer::generate::configuration_table::DestinationParameters<'s> {
        use crate::writer::generate::configuration_table::DestinationParameter;

        let mut destinations = plan.destinations(&self.roster.parameters);
        for (parameter, index, owner) in self.owned_parameters() {
            if let Some(source) = &parameter.source {
                destinations
                    .entry(source.clone())
                    .or_insert(DestinationParameter {
                        index,
                        owner: Some(owner),
                        name: &parameter.name,
                        expression: &parameter.expression,
                        evaluated: parameter.value,
                    });
            }
        }
        destinations
    }

    fn owned_parameters(&self) -> Vec<(&super::parameters::OwnedParameter, u32, u32)> {
        let mut parameters = Vec::new();
        for (sketch, records) in self.sketches.iter().zip(&self.roster.sketches.items) {
            for (dimension, (record, owner)) in sketch
                .dimensions
                .iter()
                .zip(records.parameters().zip(records.owners()))
            {
                parameters.push((&dimension.parameter, record, owner));
            }
        }
        for item in self.roster.geometry() {
            match &item.kind {
                ItemKind::Extrude { plan, records } => {
                    parameters.push((&plan.along, records.along[1], records.along[0]));
                    parameters.push((&plan.taper, records.taper[1], records.taper[0]));
                }
                ItemKind::Revolve { plan, records } => {
                    parameters.push((&plan.angle, records.angle[1], records.angle[0]));
                }
            }
        }
        parameters
    }

    pub(super) fn configuration_features(
        &self,
    ) -> std::collections::BTreeMap<FeatureId, (u32, FeatureId)> {
        let stream = cadmpeg_f3d_native::ids::native_scope(super::configurations::DESIGN_BULK);
        let mut destinations = std::collections::BTreeMap::new();
        for ((sketch, records), ordinal) in self
            .sketches
            .iter()
            .zip(&self.roster.sketches.items)
            .zip(1u32..)
        {
            let Some(feature) = sketch.feature() else {
                continue;
            };
            destinations.insert(
                feature.clone(),
                (
                    records.scope,
                    cadmpeg_f3d_native::ids::neutral_feature_id_parts(
                        &stream,
                        sketches::FAMILY,
                        ordinal,
                        records.scope,
                    ),
                ),
            );
        }
        for item in self.roster.geometry() {
            destinations.insert(
                item.feature().clone(),
                (
                    item.scope(),
                    cadmpeg_f3d_native::ids::neutral_feature_id_parts(
                        &stream,
                        item.family(),
                        item.place.ordinal,
                        item.scope(),
                    ),
                ),
            );
        }
        destinations
    }

    pub(super) fn configuration_basenames(&self) -> [String; 2] {
        fixed::configuration_basenames(self)
    }

    pub(super) fn class(&self, guid: &str) -> Result<DesignClassTag, CodecError> {
        self.table.class(guid)
    }

    pub(super) fn class_of(&self, index: u32) -> Result<DesignClassTag, CodecError> {
        let row = self
            .roster
            .rows
            .iter()
            .find(|(at, _)| *at == index)
            .map(|(_, row)| row)
            .ok_or_else(|| CodecError::malformed(format_args!("no roster record {index}")))?;
        self.table.class(row.guid)
    }

    pub(super) fn templated(
        &self,
        out: &mut DesignRecords,
        index: u32,
        template: &[u8],
        unstated: &[(usize, usize)],
        binds: &[(usize, super::frames::Bind<'_>)],
    ) -> Result<(), CodecError> {
        out.templated(&self.class_of(index)?, index, template, unstated, binds)?;
        Ok(())
    }

    pub(super) fn collected_parameters(&self) -> Vec<u32> {
        let mut parameters = self.roster.parameters.clone();
        for sketch in &self.roster.sketches.items {
            parameters.extend(sketch.parameters());
        }
        for plane in &self.roster.planes {
            parameters.extend([plane.along[0], plane.extra[0]]);
        }
        for item in self.roster.geometry() {
            parameters.extend(item.parameters());
        }
        parameters.sort_unstable();
        parameters
    }

    pub(super) fn item_scope(&self, body: usize) -> u32 {
        self.built(body).map_or(SCOPE, ItemRecords::scope)
    }

    fn built(&self, body: usize) -> Option<&ItemRecords<'_>> {
        self.roster.items.iter().find(
            |item| matches!(item.place.standing, Standing::Built(state) if state.body == body),
        )
    }

    pub(super) fn body_count(&self) -> Result<u32, CodecError> {
        count(self.bodies.len())
    }
}

pub(super) fn type_table(roster: &Roster, sheet: bool) -> Result<TypeTable, CodecError> {
    let mut known = rows::EMPTY_ROWS.to_vec();
    if sheet {
        known.push(rows::SHEET_ROW);
    }
    if !roster.sketches.is_empty() {
        known.extend(super::types::SKETCH_ANCESTORS);
    }
    for item in roster.geometry() {
        known.extend(item.ancestors());
    }
    if roster.sketches.has_dimensions() {
        known.extend(super::types::DIMENSION_ANCESTORS);
    }
    if !roster.planes.is_empty() {
        known.extend(super::types::WORKPLANE_ANCESTORS);
    }
    TypeTable::new(roster.rows(), &known)
}

pub(super) const NAMED: [u32; 13] = [0, 1, 4, 43, 44, 45, 46, 161, 177, 184, 185, 186, 191];

pub(super) fn count(length: usize) -> Result<u32, CodecError> {
    u32::try_from(length).map_err(|_| CodecError::NotImplemented("Design run exceeds u32".into()))
}

pub(super) type Members = Vec<(String, Vec<u8>)>;

pub(super) fn archive(
    ctx: &Context<'_>,
    mut records: DesignRecords,
    streams: Option<(&[u8], &[u8])>,
) -> Result<(Members, Vec<LossNote>), RecordFailure> {
    if streams.is_some() == ctx.roster.bodies.is_empty() {
        return Err(CodecError::malformed(format_args!(
            "a design with {} result bodies and {} B-rep streams",
            ctx.roster.bodies.len(),
            if streams.is_some() { "its" } else { "no" }
        ))
        .into());
    }
    fixed::write(ctx, &mut records)?;
    units::write(ctx, &mut records)?;
    views::write(ctx, &mut records)?;
    component::write(ctx, &mut records)?;
    bodies::write(ctx, &mut records)?;
    planes::write(ctx, &mut records)
        .map_err(|failure| failure.or_named(|| Culprit::Part(Part::Planes)))?;
    sketches::write(ctx, ctx.sketches, &mut records)
        .map_err(|failure| failure.or_named(|| Culprit::Part(Part::Sketches)))?;
    for item in ctx.roster.geometry() {
        item.write(ctx, &mut records)?;
    }
    let records = records.sorted()?;
    let design = segment::Segment {
        kind: segment::SegmentKind::Design,
        table: &ctx.table,
        records: &records,
        named: NAMED
            .into_iter()
            .filter(|&index| ctx.roster.writes(index))
            .collect(),
        next_entity: ctx.table.next_entity()?,
    };
    let act = act::Act::new(ctx)?;
    let browser = browser::Browser::new()?;
    let mut members = Vec::new();
    for segment in [design, act.segment(), browser.segment()] {
        members.extend(segment.members()?);
    }
    if let Some((smbh, smb)) = streams {
        let [history, snapshot] = bodies::stream_basenames(ctx);
        members.push((
            format!("Breps.BlobParts/{history}"),
            super::history::with_header(smbh, HISTORY_FLAGS, HISTORY_SCALE)?,
        ));
        members.push((format!("Breps.BlobParts/{snapshot}"), smb.to_vec()));
    }
    for basename in fixed::configuration_basenames(ctx) {
        members.push((
            format!("DesignConfigurationTable.BlobParts/{basename}"),
            EMPTY_CONFIGURATION.to_vec(),
        ));
    }
    members.push((IMAGES.to_owned(), Vec::new()));
    Ok((members, losses(ctx)))
}

const HISTORY_FLAGS: u64 = 3;
const HISTORY_SCALE: f64 = 40.0;
const EMPTY_CONFIGURATION: &[u8] = b"{}";
pub(super) const IMAGES: &str = "Images.BlobParts/";

pub(super) const FIXED_CLOCK: &str = "writes fixed-clock (2026-01-01 UTC) authoring timestamps in the record-timestamp tables: the document records no authoring clock";

fn losses(ctx: &Context<'_>) -> Vec<LossNote> {
    let mut notes = Vec::new();
    if ctx.roster.base_feature {
        notes.extend(super::base_feature::item_tail_loss(SCOPE));
    }
    for item in ctx.roster.geometry() {
        notes.extend(item.losses(ctx));
    }
    notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
        "F3D",
        "writes these items after the timeline marker with no history state in the tail that f3d.md §3.1 gives such a feature (\"In every form, the state bytes\"), and the rolled-back body of each as a body-reference record that the bodies root lists last, whose Scene records store the box of the parameter-side Scene records, and a hidden browser node; f3d-open-items.md DR-1032 leaves open the result-body records of a rolled-back feature that makes a body and holds no state",
        ctx.roster.rolled.iter().map(|item| {
            let body = item.place.rolled().map_or_else(String::new, |body| {
                format!(
                    "; body-reference record {}, Scene records {} to {}, browser node {}",
                    body.reference, body.scene[0], body.scene[2], body.node
                )
            });
            format!("record {} ({} scope{body})", item.scope(), item.family())
        }),
    ));
    notes.extend(sketches::dimensions::losses(ctx));
    if let ContextValue::Chosen { value, outside } = &ctx.timeline_value {
        notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
            "F3D",
            "writes the timeline context value where f3d.md §3.1 states it (\"Records the timeline context names\" and \"Design records of Sketch items\"), and f3d-open-items.md DR-882 leaves the value of other designs open",
            [format!("record {CONTEXT} (timeline context: context value {value}, the largest source ordinal of an owned parameter; {outside})")],
        ));
    }
    notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
        "F3D",
        &format!(
            "writes these user parameters with family discriminator {}, the value of every parameter record in a Design stream whose component naming space is record {NAMING_SPACE} (f3d-open-items.md DR-911)",
            PARAMETER_DISCRIMINATOR.code()
        ),
        ctx.roster
            .parameters
            .iter()
            .map(|record| format!("record {record} (user parameter)")),
    ));
    notes.extend(
        ListedExportLoss::RecordResidualUnavailable.note(
            "F3D",
            FIXED_CLOCK,
            ctx.roster
                .rows()
                .iter()
                .filter(|(_, row)| row.guid == super::types::RECORD_TIMESTAMPS.guid)
                .map(|(record, _)| format!("record {record} (record-timestamp table)")),
        ),
    );
    if let Some(fallback) = ctx.values.unit_system_fallback {
        let label = match fallback {
            values::UnitFallback::Unmodeled(unit) => format!("length unit {unit:?}"),
            values::UnitFallback::Undeclared => "no declared length unit".to_owned(),
        };
        notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
            "F3D",
            &format!(
                "writes MmMKS (unit system 67) for {label}: Fusion's custom unit-system table models only mm, cm, m, in and ft"
            ),
            ["record 0 (AssetSettings)".to_owned()],
        ));
    }
    notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
        "F3D",
        "fits the HOME camera, the AssetSettings view blocks and the scene radius to the body boxes by a rule f3d-open-items.md DR-896 leaves open",
        [
            "record 0 (AssetSettings)".to_owned(),
            "record 170 (HOME camera)".to_owned(),
        ],
    ));
    notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
        "F3D",
        "writes no display scene; f3d-open-items.md DR-914 leaves its layout open",
        ["OGS.BlobFolder".to_owned()],
    ));
    notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
        "F3D",
        "writes no Protein package for the asset manager (record 1) to name; f3d-open-items.md DR-905 leaves the text of its schema documents open and protein.md states no byte form of its value-block carriers",
        [format!(
            "ProteinAssets.BlobParts/{}",
            component::Assets::new(ctx).package
        )],
    ));
    notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
        "F3D",
        "writes these further or sheet result bodies by a record allocation and owner form that f3d-open-items.md DR-915 leaves open",
        ctx.bodies
            .iter()
            .enumerate()
            .filter(|(position, body)| *position > 0 || body.sheet)
            .map(|(_, body)| body.id.to_string()),
    ));
    let item = ctx
        .roster
        .items
        .first()
        .map_or("Base Feature", ItemRecords::family);
    if !ctx.roster.sketches.is_empty() {
        notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
            "F3D",
            &format!(
                "writes the Sketch items before the {item} with these records and bytes by the majority of Fusion's Sketch designs; f3d-open-items.md DR-901 leaves their rule open"
            ),
            [
                format!("record 199 (owner collection: the order of the Sketch and {item} members)"),
                "record 200 (B65B5682: the order of its members)".to_owned(),
                "record 201 (dependency table: the order of its entries)".to_owned(),
                "record 203 (persistent-id table of Sketch items before the timeline's geometry item)".to_owned(),
                "Sketch scopes (P = 0, F = 1)".to_owned(),
                "sketch containers (word 1, sketch word 7, no base record)".to_owned(),
                "sketch points (flags and state by role)".to_owned(),
                "sketch curves (curve flag A, EntityGenesis)".to_owned(),
                "point and curve identities (`pt_tag`, `crv_primary_id`): one sequence from 100 across the sketches, each sketch's origin point, then its points, then its curves".to_owned(),
                format!("record {SKETCHES} (sketch collection: `crv_tag_id_idx`, one more than the largest point or curve identity)"),
                "placement tracking flags (01 01 00)".to_owned(),
                format!(
                    "Sketch scope tails, placements and placement paths (evaluation epoch {}, where f3d.md §3.1 states 252, and duration {}, as the {item} item tail)",
                    super::base_feature::EPOCH,
                    super::base_feature::DURATION
                ),
            ],
        ));
    }
    if !ctx.roster.planes.is_empty() {
        let entries = vec![
            "plane entities (display corners (0.075, 0.075) and (2.175, 2.175), empty text, flag byte 0)".to_owned(),
            format!(
                "WorkPlane scope tails, placements and placement paths (evaluation epoch {}, where f3d.md §3.1 states 252, and duration {}, as the {item} item tail)",
                super::base_feature::EPOCH,
                super::base_feature::DURATION
            ),
            "placements and frame records of the sketches on construction planes (origin at the plane entity's origin)".to_owned(),
            "record 11 (construction collection: its entities in timeline order)".to_owned(),
            "parameter source ordinals (one counter from 1 over the WorkPlane and Sketch items in timeline order: each WorkPlane item's AlongDistance parameter takes the ordinal after the parameters of the WorkPlane and Sketch items before it, the dimension parameters of the Sketch item after it continue from its ExtraOffset parameter's ordinal plus one, and an Extrude item's two parameters take the last two ordinals)".to_owned(),
        ];
        notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
            "F3D",
            &format!(
                "writes the WorkPlane items of the timeline whose geometry item is the {item} with these values where f3d-open-items.md DR-1004 leaves their meaning open and DR-901 leaves the rule of items before a timeline's geometry item open"
            ),
            entries,
        ));
    }
    notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
        "F3D",
        "stores the unit box in the Scene records of these bodies, whose geometry has no measured extent",
        ctx.bodies
            .iter()
            .zip(&ctx.values.boxes)
            .filter(|(_, measured)| measured.is_none())
            .map(|(body, _)| body.id.to_string()),
    ));
    notes.extend(ListedExportLoss::RecordResidualUnavailable.note(
        "F3D",
        "stores the box of the vertices of these bodies, one of whose faces has no measured box, in the Scene records, the HOME camera and the scene radius; a curved face can extend past its vertices",
        ctx.values.boxed_by_vertices.iter().cloned(),
    ));
    notes
}
