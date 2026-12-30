// SPDX-License-Identifier: Apache-2.0
//! The records a sketch-driven swept item writes in the same form whatever
//! its family (f3d.md §3.1, "Records of a sketch-driven Extrude"): the end
//! of the scope with its item tail, an operand group, the start record, the
//! persistent selection identities, the profile selection, and the tracked
//! results of the side faces and the body.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;

use super::super::base_feature::{
    timestamp_table, Dependency, COMPONENT_EDGE, DURATION, EDGE, EPOCH, SKETCH_EDGE,
};
use super::super::extrude::profile::ProfileLoop;
use super::super::frames::DesignRecords;
use super::super::history::NULL_STATE;
use super::super::sketch::{CurveGeometry, PlannedSketch};
use super::super::types;
use super::sketches::{
    curve_identity, item_companion, SketchRecords, COMPONENT, CURVE_SECONDARY_IDENTITY,
    OWNER_COLLECTION,
};
use super::{count, Context};
use crate::writer::generate::presentation::TypeRow;
use cadmpeg_f3d_native::records::references::DesignClassTag;

pub(super) const PROFILE_ROLE: u64 = 0x0000_0041_0000_0000;
pub(super) const AXIS_ROLE: u64 = 0x0000_0021_0000_0000;
const CURVE_ENTRY: u32 = 3;
const FORWARD_SENSE: u32 = 1;
/// The sense word of the curve-record entry of a hole loop entry (f3d.md
/// §3.1, "Tracked results of a profile with circular holes" and the curve
/// record of a side face).
const HOLE_SENSE: u32 = u32::MAX;
/// The local identity of the start record's selection identity; the
/// profile selection's is the next (f3d.md §3.1, "Persistent selection
/// identities": consecutive).
pub(super) const FIRST_SELECTION_IDENTITY: u64 = 4;
pub(super) const SECOND_SELECTION_IDENTITY: u64 = FIRST_SELECTION_IDENTITY + 1;
const FIRST_SIDE_KEY: u64 = 3;

pub(super) fn open_curve_entry(regions: u32) -> String {
    format!(
        "record {regions} (the profile loops list no piece of a sketch curve that ends inside the profile region, f3d-open-items.md DR-654)"
    )
}

pub(super) fn allocate_stamped(
    take: &mut impl FnMut(TypeRow) -> Result<u32, CodecError>,
    row: TypeRow,
) -> Result<(u32, u32, u32), CodecError> {
    Ok((
        take(row)?,
        take(types::RECORD_TIMESTAMPS)?,
        take(types::ITEM_TAIL_COMPANION)?,
    ))
}

pub(super) fn profile_has_arc(ctx: &Context<'_>, sketch: usize, profile: &[ProfileLoop]) -> bool {
    profile.iter().any(|profile_loop| {
        profile_loop.entries.iter().any(|entry| {
            ctx.sketches
                .get(sketch)
                .and_then(|sketch| sketch.curves.get(entry.curve))
                .is_some_and(|curve| matches!(curve.geometry, CurveGeometry::Arc { .. }))
        })
    })
}

pub(super) struct SweptTopology {
    pub(super) scope: u32,
    pub(super) start: u32,
    pub(super) selections: Vec<(u32, u32)>,
    pub(super) param_owners: Vec<u32>,
    pub(super) param_ids: Vec<u32>,
}

impl SweptTopology {
    pub(super) fn owners(&self, sort: bool) -> Vec<u32> {
        let mut owners = Vec::new();
        for &(group, selection) in &self.selections {
            owners.extend([group, selection]);
        }
        owners.extend(&self.param_owners);
        owners.push(self.start);
        if sort {
            owners.sort_unstable();
        }
        owners.push(self.scope);
        owners
    }

    pub(super) fn context_members(&self) -> Vec<u32> {
        let mut members = Vec::new();
        for &(group, selection) in &self.selections {
            members.extend([selection, group]);
        }
        members.extend(&self.param_owners);
        members.extend([self.start, self.scope]);
        members
    }

    pub(super) fn dependencies(
        &self,
        component: u32,
        profile: u32,
    ) -> (Vec<Dependency>, Vec<Dependency>) {
        let mut inputs = vec![(
            self.scope,
            vec![(component, COMPONENT_EDGE), (self.start, EDGE)],
        )];
        for &(group, selection) in &self.selections {
            inputs.push((group, vec![(selection, EDGE)]));
            inputs.push((selection, vec![(profile, SKETCH_EDGE)]));
        }
        inputs.push((
            self.start,
            self.selections
                .iter()
                .map(|&(g, _)| (g, EDGE))
                .chain(self.param_owners.iter().map(|&p| (p, EDGE)))
                .collect(),
        ));
        let order = [profile]
            .into_iter()
            .chain(self.selections.iter().map(|&(g, _)| g))
            .chain([self.start])
            .chain(self.selections.iter().map(|&(_, s)| s))
            .chain(self.param_owners.iter().copied());
        let dependents = order
            .filter_map(|target| {
                let edges: Vec<_> = inputs
                    .iter()
                    .flat_map(|(src, tgts)| {
                        tgts.iter()
                            .filter(move |&&(to, _)| to == target)
                            .map(move |&(_, kind)| (*src, kind))
                    })
                    .collect();
                (!edges.is_empty()).then_some((target, edges))
            })
            .collect();
        (inputs, dependents)
    }
}

#[derive(Clone, Debug)]
pub(in crate::writer::generate::design) struct ScopeRecords {
    pub(in crate::writer::generate::design) record: u32,
    pub(super) stamps: u32,
    pub(super) companion: u32,
    pub(super) tracked: u32,
}

impl ScopeRecords {
    pub(super) fn allocate(
        take: &mut impl FnMut(TypeRow) -> Result<u32, CodecError>,
        row: TypeRow,
    ) -> Result<Self, CodecError> {
        let (record, stamps, companion) = allocate_stamped(take, row)?;
        Ok(Self {
            record,
            stamps,
            companion,
            tracked: take(types::TRACKED_RESULTS)?,
        })
    }
}

#[derive(Clone, Debug)]
pub(in crate::writer::generate::design) struct GroupRecords {
    pub(in crate::writer::generate::design) record: u32,
    pub(super) wrapper: u32,
    pub(super) companion: u32,
    pub(super) stamps: u32,
}

impl GroupRecords {
    pub(super) fn allocate(
        take: &mut impl FnMut(TypeRow) -> Result<u32, CodecError>,
    ) -> Result<Self, CodecError> {
        let (record, stamps, companion) = allocate_stamped(take, types::OPERAND_GROUP)?;
        Ok(Self {
            record,
            stamps,
            companion,
            wrapper: take(types::PLACEMENT_TRACKING_FLAG)?,
        })
    }
}

#[derive(Clone, Debug)]
pub(in crate::writer::generate::design) struct StartRecords {
    pub(in crate::writer::generate::design) record: u32,
    pub(super) identity: u32,
    pub(super) companion: u32,
    pub(super) stamps: u32,
}

impl StartRecords {
    pub(super) fn allocate(
        take: &mut impl FnMut(TypeRow) -> Result<u32, CodecError>,
        row: TypeRow,
    ) -> Result<Self, CodecError> {
        let (record, stamps, companion) = allocate_stamped(take, row)?;
        Ok(Self {
            record,
            stamps,
            companion,
            identity: take(types::SELECTION_IDENTITY)?,
        })
    }
}

#[derive(Clone, Debug)]
pub(in crate::writer::generate::design) struct SelectionRecords {
    pub(in crate::writer::generate::design) record: u32,
    pub(super) stamps: u32,
    pub(super) companion: u32,
    pub(super) regions: u32,
    pub(super) identity: u32,
}

impl SelectionRecords {
    pub(super) fn allocate(
        take: &mut impl FnMut(TypeRow) -> Result<u32, CodecError>,
    ) -> Result<Self, CodecError> {
        let (record, stamps, companion) = allocate_stamped(take, types::PROFILE_SELECTION)?;
        Ok(Self {
            record,
            stamps,
            companion,
            regions: take(types::PROFILE_REGIONS)?,
            identity: take(types::SELECTION_IDENTITY)?,
        })
    }
}

#[derive(Clone, Debug)]
pub(super) struct ResultRecords {
    sides: Vec<[u32; 2]>,
    pub(super) body: u32,
}

impl ResultRecords {
    pub(super) fn allocate(
        take: &mut impl FnMut(TypeRow) -> Result<u32, CodecError>,
        sides: usize,
    ) -> Result<Self, CodecError> {
        Ok(Self {
            sides: (0..sides)
                .map(|_| Ok([take(types::SIDE_ENTRY)?, take(types::CURVE_IDENTITIES)?]))
                .collect::<Result<Vec<_>, CodecError>>()?,
            body: take(types::BODY_ENTRY)?,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::writer::generate::design) struct Place {
    pub(in crate::writer::generate::design) identity: u64,
    pub(in crate::writer::generate::design) ordinal: u32,
    pub(in crate::writer::generate::design) standing: Standing,
}

impl Place {
    pub(in crate::writer::generate::design) fn rolled(&self) -> Option<RolledBody> {
        match self.standing {
            Standing::Built(_) => None,
            Standing::RolledBack(body) => Some(body),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::writer::generate::design) enum Standing {
    Built(ItemState),
    RolledBack(RolledBody),
}

/// The state an item before the timeline marker commits (f3d.md §3.1,
/// "History states"): its result body and the history-state identities of
/// its item tail.
#[derive(Clone, Copy, Debug)]
pub(in crate::writer::generate::design) struct ItemState {
    pub(in crate::writer::generate::design) body: usize,
    pub(in crate::writer::generate::design) current: u32,
    pub(in crate::writer::generate::design) preceding: u32,
}

/// The result body of an item after the timeline marker (f3d.md §3.1,
/// "Records of a rolled-back Extrude"): a body-reference record that no
/// body-map pair binds, its Scene node, box and auxiliary record, and its
/// hidden browser node.
#[derive(Clone, Copy, Debug)]
pub(in crate::writer::generate::design) struct RolledBody {
    pub(in crate::writer::generate::design) reference: u32,
    pub(in crate::writer::generate::design) scene: [u32; 3],
    pub(in crate::writer::generate::design) node: u32,
}

pub(super) fn rolled_node_guid(ctx: &Context<'_>, node: u32) -> String {
    ctx.values.lower_guid(&format!("rolled-body-node-{node}"))
}

pub(super) fn allocator<'r>(
    next: &'r mut u32,
    rows: &'r mut Vec<(u32, TypeRow)>,
) -> impl FnMut(TypeRow) -> Result<u32, CodecError> + 'r {
    move |row| {
        let index = *next;
        *next = next
            .checked_add(1)
            .ok_or_else(|| CodecError::NotImplemented("item record index overflow".into()))?;
        rows.push((index, row));
        Ok(index)
    }
}

struct Classes {
    object: DesignClassTag,
    tracking_entry: DesignClassTag,
    stamps: DesignClassTag,
    item_companion: DesignClassTag,
    tracked: DesignClassTag,
    group: DesignClassTag,
    wrapper: DesignClassTag,
    identity: DesignClassTag,
    selection: DesignClassTag,
    regions: DesignClassTag,
    side: DesignClassTag,
    curve: DesignClassTag,
    body: DesignClassTag,
}

impl Classes {
    fn of(ctx: &Context<'_>) -> Result<Self, CodecError> {
        let class = |row: TypeRow| ctx.class(row.guid);
        Ok(Self {
            object: class(types::DATA_MODEL_OBJECT)?,
            tracking_entry: class(types::TRACKING_ENTRY)?,
            stamps: class(types::RECORD_TIMESTAMPS)?,
            item_companion: class(types::ITEM_TAIL_COMPANION)?,
            tracked: class(types::TRACKED_RESULTS)?,
            group: class(types::OPERAND_GROUP)?,
            wrapper: class(types::PLACEMENT_TRACKING_FLAG)?,
            identity: class(types::SELECTION_IDENTITY)?,
            selection: class(types::PROFILE_SELECTION)?,
            regions: class(types::PROFILE_REGIONS)?,
            side: class(types::SIDE_ENTRY)?,
            curve: class(types::CURVE_IDENTITIES)?,
            body: class(types::BODY_ENTRY)?,
        })
    }
}

pub(super) struct Swept<'a> {
    ctx: &'a Context<'a>,
    family: &'a str,
    classes: Classes,
    scope: &'a ScopeRecords,
    sketch_index: usize,
    pub(super) sketch: &'a PlannedSketch<'a>,
    pub(super) sketch_records: &'a SketchRecords,
    pub(super) node: u32,
    node_guid: String,
    identity: u64,
    ordinal: u32,
    state: Option<ItemState>,
    pub(super) stamp: u64,
    pub(super) asset: &'a str,
    pub(super) context: String,
}

impl<'a> Swept<'a> {
    pub(super) fn new(
        ctx: &'a Context<'a>,
        family: &'a str,
        scope: &'a ScopeRecords,
        sketch: usize,
        place: &Place,
    ) -> Result<Self, CodecError> {
        let missing_sketch = || CodecError::malformed(format_args!("{family} sketch {sketch}"));
        let planned = ctx.sketches.get(sketch).ok_or_else(missing_sketch)?;
        let sketch_records = ctx
            .roster
            .sketches
            .items
            .get(sketch)
            .ok_or_else(missing_sketch)?;
        let (node, node_guid, state) = match place.standing {
            Standing::RolledBack(rolled) => (rolled.node, rolled_node_guid(ctx, rolled.node), None),
            Standing::Built(state) => {
                let (body, roster_body) = ctx
                    .roster
                    .bodies
                    .get(state.body)
                    .zip(ctx.bodies.get(state.body))
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "the {family} design has no body {}",
                            state.body
                        ))
                    })?;
                (body.node, roster_body.node_guid.clone(), Some(state))
            }
        };
        Ok(Self {
            ctx,
            family,
            classes: Classes::of(ctx)?,
            scope,
            sketch_index: sketch,
            sketch: planned,
            sketch_records,
            node,
            node_guid,
            identity: place.identity,
            ordinal: place.ordinal,
            state,
            stamp: ctx.values.stamps.scope,
            asset: crate::manifest::GENERATED_ASSET_FOLDER_GUID,
            context: ctx.values.lower_guid("component-a"),
        })
    }

    pub(super) fn tail(&self, out: &mut DesignRecords, start: u32) -> Result<(), CodecError> {
        let scope = self.scope;
        let ([current, preceding], flag) = match self.state {
            Some(state) => ([state.current, state.preceding], 0),
            None => ([NULL_STATE, NULL_STATE], 1),
        };
        out.u32(current)
            .lp_utf16(self.family)?
            .u32(self.ordinal)
            .u32(0)
            .u32(0)
            .u32(0)
            .zeros(3)
            .reference(scope.tracked)
            .byte(0)
            .u32(preceding)
            .u32(EPOCH)
            .f64(DURATION)
            .u32(EPOCH)
            .reference(scope.companion)
            .raw(&[1, flag, flag])
            .reference(scope.stamps)
            .zeros(2);
        self.paired(out, scope.record);
        timestamp_table(
            out,
            &self.classes.stamps,
            scope.stamps,
            true,
            &[
                (COMPONENT, self.ctx.values.stamps.component),
                (scope.record, self.stamp),
                (start, self.stamp),
            ],
            (scope.record, self.stamp),
        )?;
        item_companion(out, &self.classes.item_companion, scope.companion);
        Ok(())
    }

    pub(super) fn paired(&self, out: &mut DesignRecords, record: u32) {
        out.header(&self.classes.object, record)
            .zeros(8)
            .reference(OWNER_COLLECTION);
    }

    pub(super) fn evaluation(&self, out: &mut DesignRecords, companion: u32, stamps: u32) {
        out.u32(EPOCH)
            .f64(DURATION)
            .u32(EPOCH)
            .reference(companion)
            .raw(&[1, 0, 0])
            .reference(stamps)
            .byte(0)
            .reference(self.scope.record);
    }

    pub(super) fn group(
        &self,
        out: &mut DesignRecords,
        records: &GroupRecords,
        member: u32,
        role: u64,
    ) -> Result<(), CodecError> {
        let classes = &self.classes;
        out.record(&classes.group, records.record)
            .zeros(10)
            .u32(1)
            .reference(member)
            .zeros(2)
            .u32(1)
            .reference(records.wrapper)
            .u64(role)
            .zeros(10);
        self.evaluation(out, records.companion, records.stamps);
        self.paired(out, records.record);
        out.record(&classes.wrapper, records.wrapper)
            .zeros(10)
            .raw(&[1, 1, 0]);
        item_companion(out, &classes.item_companion, records.companion);
        timestamp_table(
            out,
            &classes.stamps,
            records.stamps,
            true,
            &[(member, self.stamp)],
            (records.record, self.stamp),
        )
    }

    pub(super) fn start(
        &self,
        out: &mut DesignRecords,
        records: &StartRecords,
        inputs: &[u32],
    ) -> Result<(), CodecError> {
        let classes = &self.classes;
        out.record(&self.ctx.class_of(records.record)?, records.record)
            .zeros(10)
            .reference(self.scope.record)
            .u32(1)
            .reference(records.identity);
        self.evaluation(out, records.companion, records.stamps);
        self.paired(out, records.record);
        self.identity(out, records.identity, FIRST_SELECTION_IDENTITY)?;
        item_companion(out, &classes.item_companion, records.companion);
        let entries = inputs
            .iter()
            .map(|input| (*input, self.stamp))
            .collect::<Vec<_>>();
        timestamp_table(
            out,
            &classes.stamps,
            records.stamps,
            true,
            &entries,
            (records.record, self.stamp),
        )
    }

    fn identity(&self, out: &mut DesignRecords, record: u32, local: u64) -> Result<(), CodecError> {
        out.record(&self.classes.identity, record)
            .zeros(10)
            .u64(local)
            .lp_utf16(self.asset)?
            .lp_utf16(&self.context)?
            .u32(2)
            .byte(0)
            .u32(0);
        Ok(())
    }

    pub(super) fn selection(
        &self,
        out: &mut DesignRecords,
        records: &SelectionRecords,
        profile: &[ProfileLoop],
    ) -> Result<(), CodecError> {
        let classes = &self.classes;
        out.record(&classes.selection, records.record)
            .zeros(10)
            .reference(records.regions)
            .u32(1)
            .lp_utf16(self.asset)?
            .lp_utf16(&self.sketch_records.container.to_string())?
            .u32(1)
            .u32(0)
            .u32(1)
            .reference(records.identity)
            .u64(PROFILE_ROLE)
            .zeros(10);
        self.evaluation(out, records.companion, records.stamps);
        self.paired(out, records.record);
        timestamp_table(
            out,
            &classes.stamps,
            records.stamps,
            true,
            &[(self.sketch_records.scope, self.stamp)],
            (records.record, self.stamp),
        )?;
        item_companion(out, &classes.item_companion, records.companion);
        out.record(&classes.regions, records.regions)
            .zeros(10)
            .reference(records.record)
            .u32(1)
            .u32(count(profile.len())?);
        for profile_loop in profile {
            out.u32(count(profile_loop.entries.len())?);
            for entry in &profile_loop.entries {
                self.curve_entry(out, entry.curve, entry.traversal_flag())?;
            }
            out.byte(u8::from(profile_loop.exterior));
        }
        out.u32(0);
        out.header(&classes.object, records.regions).zeros(8);
        self.identity(out, records.identity, SECOND_SELECTION_IDENTITY)
    }

    fn curve_entry(
        &self,
        out: &mut DesignRecords,
        curve: usize,
        word: u32,
    ) -> Result<(), CodecError> {
        out.u32(CURVE_ENTRY)
            .u64(self.curve_identity(curve)?)
            .u64(CURVE_SECONDARY_IDENTITY)
            .u32(word)
            .u32(1)
            .u32(1)
            .zeros(8);
        Ok(())
    }

    pub(super) fn curve_identity(&self, curve: usize) -> Result<u64, CodecError> {
        curve_identity(self.ctx.sketches, self.sketch_index, curve)
    }

    pub(super) fn tracked<'p>(
        &self,
        out: &mut DesignRecords,
        records: &ResultRecords,
        entries: impl Iterator<Item = (&'p ProfileLoop, usize)>,
    ) -> Result<(), CodecError> {
        let entries = entries.collect::<Vec<_>>();
        if entries.len() != records.sides.len() {
            return Err(CodecError::malformed(format_args!(
                "{} tracked results: {} side records for {} loop entries",
                self.family,
                records.sides.len(),
                entries.len()
            )));
        }
        let classes = &self.classes;
        let tracked = self.scope.tracked;
        let sides = count(records.sides.len())?;
        let tracked_count = sides
            .checked_add(1)
            .ok_or_else(|| CodecError::NotImplemented("tracked result count overflow".into()))?;
        out.record(&classes.tracked, tracked)
            .zeros(10)
            .u32(tracked_count);
        for (key, [entry, _]) in (FIRST_SIDE_KEY..).zip(&records.sides) {
            out.reference(*entry).u64(key);
        }
        let body_key = FIRST_SIDE_KEY
            .checked_add(u64::from(sides))
            .ok_or_else(|| CodecError::NotImplemented("tracked result key overflow".into()))?;
        let next_key = body_key
            .checked_add(1)
            .ok_or_else(|| CodecError::NotImplemented("tracked result key overflow".into()))?;
        out.reference(records.body)
            .u64(body_key)
            .u64(next_key)
            .header(&classes.object, tracked)
            .zeros(9);
        for ((profile_loop, position), [entry, curve]) in entries.into_iter().zip(&records.sides) {
            out.record(&classes.side, *entry)
                .zeros(9)
                .byte(1)
                .u32(0)
                .reference(*curve)
                .byte(0);
            out.record(&classes.curve, *curve)
                .zeros(10)
                .u32(1)
                .u32(0)
                .u32(1);
            let sense = if profile_loop.exterior {
                FORWARD_SENSE
            } else {
                HOLE_SENSE
            };
            self.curve_entry(out, profile_loop.entries[position].curve, sense)?;
            for neighbours in self.neighbours(profile_loop, position)? {
                out.u32(count(neighbours.len())?);
                for identity in neighbours {
                    out.u64(identity);
                }
            }
        }
        let tokens = (FIRST_SIDE_KEY..body_key)
            .map(|token| token.to_string())
            .collect::<Vec<_>>();
        let mut sorted = tokens.iter().map(String::as_str).collect::<Vec<_>>();
        sorted.sort_unstable();
        let text = sorted.concat();
        let offset_count = sorted
            .len()
            .checked_add(1)
            .ok_or_else(|| CodecError::NotImplemented("Design run exceeds u32".into()))?;
        out.record(&classes.body, records.body)
            .zeros(11)
            .lp_utf16(&self.node_guid)?
            .u32(0)
            .u32(1)
            .lp_ascii(&text)?
            .u32(count(offset_count)?);
        let mut offset = 0_usize;
        for token in &sorted {
            out.u32(count(offset)?);
            offset = offset
                .checked_add(token.len())
                .ok_or_else(|| CodecError::NotImplemented("token offset overflow".into()))?;
        }
        out.u32(count(offset)?)
            .u64(self.identity)
            .byte(0)
            .u32(1)
            .byte(0)
            .byte(0)
            .header(&classes.tracking_entry, records.body)
            .zeros(9);
        Ok(())
    }

    fn neighbours(
        &self,
        profile_loop: &ProfileLoop,
        position: usize,
    ) -> Result<[Vec<u64>; 2], CodecError> {
        let ring = &profile_loop.entries;
        let entry = ring[position];
        let curve =
            self.sketch.curves.get(entry.curve).ok_or_else(|| {
                CodecError::malformed(format_args!("sketch curve {}", entry.curve))
            })?;
        if matches!(curve.geometry, CurveGeometry::Circle { .. }) {
            return Ok([Vec::new(), Vec::new()]);
        }
        let before_index = match position.checked_sub(1) {
            Some(prev) => prev,
            None => ring
                .len()
                .checked_sub(1)
                .ok_or_else(|| CodecError::Malformed("empty profile loop".into()))?,
        };
        let after_index = match position.checked_add(1) {
            Some(next) if next < ring.len() => next,
            Some(_) => 0,
            None => {
                return Err(CodecError::NotImplemented(
                    "profile loop index overflow".into(),
                ));
            }
        };
        let before = ring[before_index].curve;
        let after = ring[after_index].curve;
        let (before, after) = (self.curve_identity(before)?, self.curve_identity(after)?);
        Ok(if profile_loop.exterior && entry.reversed {
            [vec![after], vec![before]]
        } else {
            [vec![before], vec![after]]
        })
    }
}
