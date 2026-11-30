// SPDX-License-Identifier: Apache-2.0
//! What the lane objects of a part's features store, by history record.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::features::geometry::FeatureDirection3;
use cadmpeg_ir::scalar::Length;

use crate::classification::{classify, FeatureClass};
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::resolved_features::direct_edits::{move_body_translations, move_face_directions};
use crate::resolved_features::drafts::{draft_operands_of, DraftOperands};
use crate::resolved_features::holes::{self, HolePositionSketches};
use crate::resolved_features::operations::{split_line_projections, sweep_joins};
use crate::resolved_features::patterns::{pattern_operands, PatternOperands};
use crate::resolved_features::scalars::FeatureObjectNames;
use crate::resolved_features::sweeps::{self, SweepOperands};
use crate::resolved_features::terminations::{combine_selections, CombineSelection};
use crate::resolved_features::walked_patterns::WalkedPatterns;

pub(in crate::design_v11) struct Objects<'a> {
    /// The translation of each body move.
    pub(in crate::design_v11) body_moves: BTreeMap<String, [Length; 3]>,
    pub(in crate::design_v11) combines: HashMap<String, CombineSelection>,
    pub(in crate::design_v11) drafts: HashMap<String, DraftOperands>,
    /// The direction of each face move.
    pub(in crate::design_v11) face_moves: BTreeMap<String, FeatureDirection3>,
    /// The sketch of the positions of each hole that its lanes name.
    pub(in crate::design_v11) hole_positions: HashMap<String, &'a Feature>,
    /// The sketch of the profile of each hole that lists no children.
    pub(in crate::design_v11) hole_profiles: HashMap<String, &'a Feature>,
    pub(in crate::design_v11) patterns: HashMap<String, PatternOperands<'a>>,
    /// The seed lists of the patterns of each lane.
    pub(in crate::design_v11) walked: &'a WalkedPatterns,
    /// The split lines that project a sketch, each with the record of that
    /// sketch where one is established.
    pub(in crate::design_v11) split_lines: HashMap<String, Option<String>>,
    pub(in crate::design_v11) sweeps: HashMap<String, SweepOperands>,
    /// The sweeps whose lanes state that they join.
    pub(in crate::design_v11) joined_sweeps: HashSet<String>,
}

impl<'a> Objects<'a> {
    pub(in crate::design_v11) fn read(
        histories: &'a [FeatureHistory],
        lanes: &'a [FeatureInputLane],
        form_padding: Option<usize>,
        walked: &'a WalkedPatterns,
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
        for record in histories.iter().flat_map(|history| &history.features) {
            if classify(record) == Some(FeatureClass::Hole) {
                let position = positions.of(record);
                hole_positions.extend(position.map(|position| (record.id.clone(), position)));
            }
            if classify(record) == Some(FeatureClass::Sweep) {
                let operands = sweeps::operands(record, histories, lanes);
                sweeps.extend(operands.map(|operands| (record.id.clone(), operands)));
                if sweep_joins(record, &lane_names, form_padding) {
                    joined_sweeps.insert(record.id.clone());
                }
            }
        }
        Ok(Self {
            body_moves: move_body_translations(histories, lanes),
            combines: combine_selections(histories, lanes).0,
            drafts: draft_operands_of(histories, lanes)?,
            face_moves: move_face_directions(histories, lanes),
            hole_positions,
            hole_profiles,
            patterns: pattern_operands(histories, lanes)?,
            walked,
            split_lines: split_line_projections(histories, lanes),
            sweeps,
            joined_sweeps,
        })
    }
}
