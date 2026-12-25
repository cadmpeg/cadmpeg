// SPDX-License-Identifier: Apache-2.0
//! What the lane objects of a part's features store, by history record.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::UnitVector3;

use super::super::Witnessed;
use crate::classification::{classify, FeatureClass};
use crate::design_read::nodes::Node;
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::resolved_features::axes::{revolution_inputs, RevolutionInputs};
use crate::resolved_features::component_paths::adjacent_extrusion_profiles;
use crate::resolved_features::curves::{lane_sketch_plane_frames, SketchPlaneFrame};
use crate::resolved_features::direct_edits::{move_body_translations, move_face_directions};
use crate::resolved_features::drafts::{draft_operands_of, DraftOperands};
use crate::resolved_features::holes::{self, HolePositionSketches};
use crate::resolved_features::lofts::{self, LoftOperands};
use crate::resolved_features::operations::{
    extrusion_form_11_cut, extrusion_lane_operation_of, extrusion_operation_of,
    revolution_operation_of, split_line_projections, sweep_joins,
};
use crate::resolved_features::patterns::{pattern_operands, PatternOperands};
use crate::resolved_features::scalars::FeatureObjectNames;
use crate::resolved_features::sweeps::{self, SweepOperands};
use crate::resolved_features::terminations::{
    combine_selections, extrusion_end_specs, sweep_reference_paths, CombineSelection, EndSpec,
    SweepReferencePath,
};

pub(in crate::design_v11) struct Objects<'a> {
    pub(in crate::design_v11) hole_bodies: HashMap<String, Vec<u32>>,
    /// The record of the feature that made each body of [`Self::hole_bodies`],
    /// where every lane that holds the hole gives the same ones.
    pub(in crate::design_v11) hole_makers: HashMap<String, Vec<String>>,
    /// The bodies that the scope of each hole names, each by the list of a
    /// face of it, where every lane that holds the hole names the same.
    pub(in crate::design_v11) hole_targets: HashMap<String, Vec<Vec<u32>>>,
    /// The translation of each body move.
    pub(in crate::design_v11) body_moves: BTreeMap<String, [Length; 3]>,
    pub(in crate::design_v11) combines: HashMap<String, CombineSelection>,
    pub(in crate::design_v11) drafts: HashMap<String, DraftOperands>,
    /// The direction of each face move.
    pub(in crate::design_v11) face_moves: BTreeMap<String, UnitVector3>,
    /// The sketch of the positions of each hole that its lanes name.
    pub(in crate::design_v11) hole_positions: HashMap<String, &'a Feature>,
    /// The sketch of the profile of each hole that lists no children.
    pub(in crate::design_v11) hole_profiles: HashMap<String, &'a Feature>,
    /// The plane table of each lane that names the position sketch of a
    /// hole, by lane id.
    pub(in crate::design_v11) plane_frames: HashMap<String, HashMap<u32, SketchPlaneFrame>>,
    /// Helix placements fitted from uniquely owned control streams.
    pub(in crate::design_v11) helix_fits: HashMap<String, crate::resolved_features::helix::Fit>,
    pub(in crate::design_v11) patterns: HashMap<String, PatternOperands<'a>>,
    /// The end spec of each extrusion.
    pub(in crate::design_v11) end_specs: HashMap<String, EndSpec>,
    /// The operation of each extrusion and revolution that states one.
    pub(in crate::design_v11) operations: HashMap<String, BooleanOp>,
    /// Extrusion operations established by lane records, without history defaults.
    pub(in crate::design_v11) lane_operations: HashMap<String, BooleanOp>,
    /// The extrusions whose lane operation rests on a form code that also
    /// occurs on the other operation.
    pub(in crate::design_v11) assumed_operations: HashSet<String>,
    /// The `moICE_c` extrusions that state their operation by no type token,
    /// trailer, or form code other than `11`, which [`Self::operations`] reads
    /// as cuts.
    pub(in crate::design_v11) form_11_cuts: HashSet<String>,
    /// The history features whose objects the lanes hold.
    pub(in crate::design_v11) held: HashSet<String>,
    /// The extrusions and the revolutions that the lanes hold with an end or
    /// an operation that is not read, which they inherit.
    pub(in crate::design_v11) unread: HashSet<String>,
    /// The record of the profile beside each extrusion.
    pub(in crate::design_v11) profiles: HashMap<&'a str, &'a str>,
    pub(in crate::design_v11) revolutions: RevolutionInputs<'a>,
    pub(in crate::design_v11) witnessed: Witnessed<'a>,
    /// The split lines that project a sketch, each with the record of that
    /// sketch where one is established.
    pub(in crate::design_v11) split_lines: HashMap<String, Option<String>>,
    pub(in crate::design_v11) sweeps: HashMap<String, SweepOperands>,
    /// The section and guide operands that the lanes of each loft store.
    pub(in crate::design_v11) lofts: HashMap<String, LoftOperands>,
    /// Component-reference paths and the history records they name.
    pub(in crate::design_v11) sweep_paths: HashMap<String, SweepReferencePath>,
    /// The sweeps whose lanes state that they join.
    pub(in crate::design_v11) joined_sweeps: HashSet<String>,
}

impl<'a> Objects<'a> {
    /// `nodes` place the planes that the lanes name, and `part_version` is
    /// the part's version (`sldprt.md` §8.2).
    pub(in crate::design_v11) fn read(
        ctx: &DecodeContext<'_>,
        nodes: &[Node],
        histories: &'a [FeatureHistory],
        lanes: &'a [FeatureInputLane],
        form_padding: Option<usize>,
        witnessed: Witnessed<'a>,
        part_version: Option<u32>,
    ) -> Result<Self, CodecError> {
        let lane_names = lanes
            .iter()
            .map(|lane| (lane, FeatureObjectNames::new(&lane.names)))
            .collect::<Vec<_>>();
        let positions = HolePositionSketches::new(histories, lanes);
        let mut hole_positions = HashMap::new();
        let mut hole_profiles = HashMap::new();
        for history in histories {
            for (hole, profile) in holes::hole_profiles(history, lanes) {
                hole_profiles.insert(history.features[hole].id.clone(), profile);
            }
        }
        let mut sweeps = HashMap::new();
        let mut joined_sweeps = HashSet::new();
        let mut loft_operands = HashMap::new();
        let mut operations = HashMap::new();
        let mut lane_operations = HashMap::new();
        let mut assumed_operations = HashSet::new();
        let mut form_11_cuts = HashSet::new();
        let mut held = HashSet::new();
        for (history, record) in histories
            .iter()
            .flat_map(|history| history.features.iter().map(move |record| (history, record)))
        {
            let form_11 = classify(record) == Some(FeatureClass::Extrude)
                && extrusion_form_11_cut(record, &lane_names, form_padding);
            if form_11 {
                form_11_cuts.insert(record.id.clone());
            }
            let operation = match classify(record) {
                Some(FeatureClass::Extrude) => {
                    extrusion_operation_of(record, &history.features, &lane_names, form_padding)
                }
                Some(FeatureClass::Revolve) => {
                    revolution_operation_of(record, &lane_names, form_padding)
                }
                _ => None,
            };
            let operation = operation.or(form_11.then_some(BooleanOp::Cut));
            operations.extend(operation.map(|operation| (record.id.clone(), operation)));
            if classify(record) == Some(FeatureClass::Extrude) {
                if let Some((operation, assumed)) = extrusion_lane_operation_of(
                    record,
                    &history.features,
                    &lane_names,
                    form_padding,
                ) {
                    lane_operations.insert(record.id.clone(), operation);
                    if assumed {
                        assumed_operations.insert(record.id.clone());
                    }
                }
            }
            if lane_names
                .iter()
                .any(|(_, names)| names.of(record).is_some())
            {
                held.insert(record.id.clone());
            }
            if classify(record) == Some(FeatureClass::Hole) {
                let position = positions.of(record);
                hole_positions.extend(position.map(|position| (record.id.clone(), position)));
            }
            if classify(record) == Some(FeatureClass::Loft) {
                let operands = lofts::operands(record, histories, lanes);
                loft_operands.extend(operands.map(|operands| (record.id.clone(), operands)));
            }
            if classify(record) == Some(FeatureClass::Sweep) {
                let operands = sweeps::operands(record, histories, lanes);
                sweeps.extend(operands.map(|operands| (record.id.clone(), operands)));
                if sweep_joins(record, &lane_names, form_padding) {
                    joined_sweeps.insert(record.id.clone());
                }
            }
        }
        let plane_frames = lane_names
            .iter()
            .filter(|(_, names)| {
                hole_positions
                    .values()
                    .any(|sketch| names.of(sketch).is_some())
            })
            .map(|(lane, _)| {
                let frames = lane_sketch_plane_frames(nodes, histories, lane);
                (lane.id.clone(), frames)
            })
            .collect();
        let mut hole_bodies = HashMap::new();
        let mut hole_makers = HashMap::new();
        let mut hole_targets = HashMap::new();
        for record in histories.iter().flat_map(|history| &history.features) {
            if classify(record) != Some(FeatureClass::Hole) {
                continue;
            }
            let Some(object) = record.source_value() else {
                continue;
            };
            let holders = || {
                lanes.iter().filter(|lane| {
                    crate::resolved_features::scalars::feature_object_name(record, lane).is_some()
                })
            };
            let exact = witnessed.exact_profiles;
            let mut targets = holders().map(|lane| exact.hole_target(&lane.id, object));
            if let Some(Some(bodies)) = targets.next() {
                if targets.all(|target| target.as_ref() == Some(&bodies)) {
                    let bodies = bodies.into_iter().cloned().collect::<Vec<_>>();
                    hole_targets.insert(record.id.clone(), bodies);
                }
            }
            let mut scopes = holders().map(|lane| exact.hole_scope(&lane.id, object));
            let Some(Some(ids)) = scopes.next() else {
                continue;
            };
            if scopes.all(|scope| scope == Some(ids)) {
                hole_bodies.insert(record.id.clone(), ids.to_vec());
                let mut makers = holders().map(|lane| makers(histories, lane, exact, ids));
                if let Some(Some(first)) = makers.next() {
                    if makers.all(|other| other.as_ref() == Some(&first)) {
                        hole_makers.insert(record.id.clone(), first);
                    }
                }
            }
        }
        let mut revolutions = revolution_inputs(histories, lanes, part_version);
        revolutions.add_walked_axes(histories, lanes, witnessed.exact_profiles);
        Ok(Self {
            hole_bodies,
            hole_makers,
            hole_targets,
            body_moves: move_body_translations(histories, lanes),
            combines: combine_selections(histories, lanes).0,
            drafts: draft_operands_of(histories, lanes)?,
            face_moves: move_face_directions(histories, lanes, part_version),
            hole_positions,
            hole_profiles,
            plane_frames,
            helix_fits: crate::resolved_features::helix::fitted(ctx, histories, lanes)?,
            patterns: pattern_operands(nodes, histories, lanes, part_version)?,
            end_specs: extrusion_end_specs(
                ctx,
                histories,
                lanes,
                &crate::resolved_features::extrusion_start::WalkedStartTags::of(
                    witnessed.exact_profiles,
                ),
            )?,
            operations,
            lane_operations,
            assumed_operations,
            form_11_cuts,
            held,
            unread: HashSet::new(),
            profiles: adjacent_extrusion_profiles(histories, lanes),
            revolutions,
            witnessed,
            split_lines: split_line_projections(histories, lanes),
            sweeps,
            lofts: loft_operands,
            sweep_paths: sweep_reference_paths(histories, lanes),
            joined_sweeps,
        })
    }

    /// State of the extrusions and the revolutions what `base` states where
    /// these objects do not, and hold as unread what their lanes hold of it.
    pub(in crate::design_v11) fn inherit(&mut self, base: &Self) {
        for (record, base) in &base.end_specs {
            match self.end_specs.get_mut(record) {
                Some(own) => {
                    if own.inherit(base) {
                        self.unread.insert(record.clone());
                    }
                }
                None => {
                    self.end_specs.insert(record.clone(), base.clone());
                }
            }
        }
        let base_form_11_cuts = &base.form_11_cuts;
        for (record, base) in &base.operations {
            if self.operations.contains_key(record) {
                continue;
            }
            if self.held.contains(record) {
                self.unread.insert(record.clone());
            }
            if base_form_11_cuts.contains(record) {
                self.form_11_cuts.insert(record.clone());
            }
            self.operations.insert(record.clone(), base.clone());
        }
        for (record, base) in &base.profiles {
            self.profiles.entry(record).or_insert(base);
        }
        for (record, base) in &base.revolutions.inputs {
            let own = self.revolutions.inputs.entry(record.clone());
            own.and_modify(|own| own.inherit(base))
                .or_insert_with(|| base.clone());
        }
    }

    /// State the active lane's extrusions, revolutions, and combines.
    pub(in crate::design_v11) fn restate(&mut self, other: &Self) {
        self.end_specs.clone_from(&other.end_specs);
        self.operations.clone_from(&other.operations);
        self.form_11_cuts.clone_from(&other.form_11_cuts);
        self.lane_operations.clone_from(&other.lane_operations);
        self.assumed_operations
            .clone_from(&other.assumed_operations);
        self.profiles.clone_from(&other.profiles);
        self.combines.clone_from(&other.combines);
        let inputs = &mut self.revolutions.inputs;
        inputs.clone_from(&other.revolutions.inputs);
    }
}

/// The records of the features that made the bodies `ids` of the lane `lane`,
/// in their order. `None` where one of them has no one maker.
fn makers(
    histories: &[FeatureHistory],
    lane: &FeatureInputLane,
    exact: &crate::resolved_features::profiles::ExactProfiles,
    ids: &[u32],
) -> Option<Vec<String>> {
    let maker = |id: &u32| {
        let name = exact.maker_of(&lane.id, *id)?;
        let mut records = histories.iter().flat_map(|history| &history.features);
        let record = records.find(|record| record.name == name)?;
        let sole = records.all(|record| record.name != name);
        sole.then(|| record.id.clone())
    };
    ids.iter().map(maker).collect()
}
