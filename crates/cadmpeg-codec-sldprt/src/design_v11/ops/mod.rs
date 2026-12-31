// SPDX-License-Identifier: Apache-2.0
//! The operation of a feature, stated from its record.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(super) mod agreement;
mod body;
mod body_move;
mod chamfer_witness;
pub(super) mod datum;
pub(super) mod dimensions;
mod draft_witness;
mod dressup;
mod extrude;
mod flex;
mod hole;
mod mold;
mod offset_witness;
pub(super) mod outside;
mod pattern;
mod picks;
pub(super) mod relation_groups;
pub(super) mod revolve;
mod sizes;
mod sketch_chain;
pub(super) mod source;
pub(super) mod spatial_rows;
mod surface;
mod sweep_witness;
mod swept;
mod thread;
mod wall_witness;

use std::collections::BTreeMap;

use cadmpeg_core::text::{NamedCount, NonBlankString};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId, SketchId};
use cadmpeg_ir::design::selection::Picked;
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;

use super::break_corner;
use super::profile_check::Difference;
use super::swept::{changes_body, Context};
use crate::history::classify::matches_alnum_ascii;
use crate::loss::SldprtLossCode;
use crate::records;
use crate::resolved_features::profiles::ExactProfiles;
use crate::sheet_classes::EDGE_FLANGE_CLASS;
pub(super) use swept::{BOOLEAN_FIELD, UNREAD_BOOLEAN};

#[derive(Default)]
pub(super) struct Foreign {
    pub(super) definitions: BTreeMap<ProductDefinitionId, ProductDefinition>,
    picked: Vec<FeatureId>,
    configured: Vec<FeatureId>,
}

#[derive(Default)]
pub(super) struct Out {
    /// The deforms and the freeforms.
    deformations: Vec<FeatureId>,
    /// The sketches of the circular patterns whose center handle names no point at the center.
    pattern_centers: Vec<FeatureId>,
    /// The structural members.
    members: Vec<FeatureId>,
    weld_beads: Vec<FeatureId>,
    molds: Vec<FeatureId>,
    gussets: Vec<FeatureId>,
    datums: datum::Losses,
    extrudes: extrude::Losses,
    revolves: revolve::Losses,
    lofts: swept::LoftLosses,
    sweep_merges: Vec<FeatureId>,
    /// The wraps whose kind byte is `0`.
    raised_wraps: Vec<FeatureId>,
    sweep_options: Vec<FeatureId>,
    split_pieces: Vec<FeatureId>,
    split_line_lengths: Vec<FeatureId>,
    /// The body moves whose stored rotation is not that of their angles.
    body_move_angles: Vec<FeatureId>,
    /// The body moves whose mates do not tell the connector on a moved body.
    body_mate_sides: Vec<FeatureId>,
    thin_corners: Vec<FeatureId>,
    /// The split lines whose projection is taken to run both ways.
    split_line_ways: Vec<FeatureId>,
    body_deletions: Vec<FeatureId>,
    sweep_paths: Vec<FeatureId>,
    /// The sweeps that keep records of their path native, each with a clause that names them.
    retained_paths: Vec<(FeatureId, String)>,
    sweep_laws: Vec<FeatureId>,
    sweep_walls: Vec<FeatureId>,
    /// The surface features whose closing words or boxes are read.
    surface_words: Vec<FeatureId>,
    /// The offsets of faces whose side rests on their reversal flag.
    offset_sides: Vec<FeatureId>,
    /// The shells taken to have their walls inside.
    shell_sides: Vec<FeatureId>,
    draft_roles: Vec<FeatureId>,
    /// The drafts whose object names parting edges and no face.
    draft_edges: Vec<FeatureId>,
    /// The drafts whose pull runs along the normal of its reference.
    draft_pulls: Vec<FeatureId>,
    chamfer_orders: Vec<FeatureId>,
    chamfer_references: Vec<FeatureId>,
    chamfer_flags: Vec<FeatureId>,
    chamfer_record_edges: Vec<FeatureId>,
    pub(super) configuration_conflicts: std::collections::HashSet<String>,
    pub(super) bound: Vec<(ParameterId, ValueKind)>,
    pub(super) conic_ratio: Vec<ParameterId>,
    /// The parameters a helix bound as its number of turns.
    pub(super) turns: Vec<ParameterId>,
    fillet_radii: Vec<FeatureId>,
    unread: Vec<(FeatureId, &'static str)>,
    table_pattern_unread: Vec<(FeatureId, &'static str)>,
    sketch_pattern_layouts: Vec<(FeatureId, usize)>,
    native: Vec<FeatureId>,
    pub(super) foreign: Foreign,
    unmeasured_hole_starts: Vec<FeatureId>,
    datum_hole_starts: Vec<FeatureId>,
    plane_starts: Vec<FeatureId>,
    point_starts: Vec<FeatureId>,
    hole_body_ids: Vec<FeatureId>,
    hole_chains: Vec<FeatureId>,
    hole_positions: Vec<FeatureId>,
    /// The holes whose references name as many points as their position sketch has.
    referenced_positions: Vec<FeatureId>,
    free_positions: Vec<FeatureId>,
    face_named_seeds: Vec<FeatureId>,
    copied_seeds: Vec<FeatureId>,
    /// The fill patterns.
    fill_patterns: Vec<FeatureId>,
    named_bodies: Vec<FeatureId>,
    partly_named_seeds: Vec<FeatureId>,
    contradicted_axes: Vec<FeatureId>,
    placed_axes: Vec<FeatureId>,
    unstated_axes: Vec<FeatureId>,
    centroid_centers: Vec<FeatureId>,
    origin_centers: Vec<FeatureId>,
    pub(super) inferred: Vec<(FeatureId, &'static str)>,
    planar_boundaries: Vec<FeatureId>,
    /// The sweeps whose path is one of two chains of a sketch.
    piece_paths: Vec<FeatureId>,
    /// The composite curves whose second list holds more references than the first.
    composite_lists: Vec<FeatureId>,
    extension_methods: Vec<FeatureId>,
    /// The fillets of two distances, whose sides the order gives.
    fillet_distances: Vec<FeatureId>,
    /// The helices whose axis and start follow from their words.
    helix_frames: Vec<FeatureId>,
    /// The flexes with a trim plane outside their bodies.
    flex_trims: Vec<FeatureId>,
    /// The thickens whose side and merge follow from their words.
    thicken_words: Vec<FeatureId>,
    /// The domes with no option byte set.
    plain_domes: Vec<FeatureId>,
    /// The ribs whose flags are read.
    rib_words: Vec<FeatureId>,
}

/// The operands whose missing reading has a loss code of its own.
const EXTRUDE_PROFILE: &str = "the profile of an extrude";
const PATTERN_SEEDS: &str = "the seeds of a pattern";
const PATTERN_AXIS: &str = "the axis of a circular pattern";
const PATTERN_COUNT: &str = "the count of a pattern";
const PATTERN_ANGLE: &str = "the angle of a circular pattern";
const PATTERN_SPACING: &str = "the spacing interpretation of a circular pattern";

impl Out {
    pub(super) fn picked_sketches(&self) -> Vec<(FeatureId, Option<String>, SketchId)> {
        self.extrudes
            .profiles
            .picked
            .iter()
            .chain(self.revolves.profiles.picked.iter())
            .cloned()
            .collect()
    }

    pub(super) fn passed_over_contours(&self) -> Vec<(FeatureId, Option<String>)> {
        let extrudes = self.extrudes.profiles.passed_over.iter();
        let revolves = self.revolves.profiles.passed_over.iter();
        extrudes.chain(revolves).cloned().collect()
    }

    pub(super) fn unmatched_contours(&self) -> Vec<(FeatureId, Option<String>)> {
        let extrudes = self.extrudes.profiles.unmatched.iter();
        let revolves = self.revolves.profiles.unmatched.iter();
        extrudes.chain(revolves).cloned().collect()
    }

    pub(super) fn extrude_profiles_differ(
        &self,
    ) -> Vec<(FeatureId, Option<String>, Vec<Difference>)> {
        self.extrudes.profiles.differs.clone()
    }

    #[cfg(test)]
    pub(super) fn notes(&self) -> Vec<LossNote> {
        self.notes_with_configured(&[])
    }

    pub(super) fn notes_with_configured(
        &self,
        configured_unread: &[(FeatureId, &'static str)],
    ) -> Vec<LossNote> {
        let mut notes = self.datums.notes();
        for (feature, at) in &self.sketch_pattern_layouts {
            notes.push(SldprtLossCode::FeatureArchiveLayoutAssumed.note(format!(
                "{feature}: moSketchPattern_c at +{at}: assume the declared profile component \
                 and closing reference position define the point layout"
            )));
            notes.push(SldprtLossCode::DesignSketchPatternWordNative.note(format!(
                "{feature}: the kind of the reference point and the word after the seeds are \
                 native options"
            )));
        }
        notes.extend(self.extrudes.notes());
        notes.extend(self.revolves.notes());
        notes.extend(self.lofts.notes());
        for feature in &self.unmeasured_hole_starts {
            notes.push(SldprtLossCode::DesignHoleStartAssumed.note(format!(
                "{feature}: the decoder cannot measure the face that a face reference of the \
                 placement sketch names against the placement, so that face supplies the hole \
                 start face"
            )));
        }
        for feature in &self.datum_hole_starts {
            notes.push(SldprtLossCode::DesignHoleStartAssumed.note(format!(
                "{feature}: the datum plane that the placement sketch names supplies the hole \
                 start face"
            )));
        }
        for feature in &self.plane_starts {
            notes.push(SldprtLossCode::DesignHoleStartPlaneFace.note(format!(
                "{feature}: the placement sketch states no surface selection and no walked face, so \
                 the one face of the stored body on the plane of that sketch, which no feature \
                 after the hole made, supplies the start"
            )));
        }
        for feature in &self.point_starts {
            notes.push(SldprtLossCode::DesignHoleStartPointFace.note(format!(
                "{feature}: the 3D position sketch of the hole states no placement plane, so the \
                 one planar face of the stored body that holds every point of that sketch supplies \
                 the start"
            )));
        }
        for feature in &self.hole_chains {
            notes.push(SldprtLossCode::DesignHoleBodyChainAssumed.note(format!(
                "{feature}: the scope of the hole names its bodies by identifiers alone, which are \
                 kept as native text. Assumed: they run from the last feature that changed each \
                 body back to the one that made it, that one names the body, and a mirror of \
                 bodies between them joins its result to the body"
            )));
        }
        for feature in &self.hole_body_ids {
            notes.push(
                SldprtLossCode::DesignHoleBodyIdentifiersNative.note(format!(
                "{feature}: the object names the bodies that the hole cuts, and these are stated; \
                 the feature-local body identifiers after them are kept as the native text of the \
                 selection, and the bodies that they name are unread"
            )),
            );
        }
        for feature in &self.hole_positions {
            notes.push(SldprtLossCode::DesignHolePositionsWitnessed.note(format!(
                "{feature}: no face that the hole made passes through some points of its \
                 position sketch; every point stays a position (EV-252)"
            )));
        }
        for feature in &self.referenced_positions {
            notes.push(SldprtLossCode::DesignHolePositionsWitnessed.note(format!(
                "{feature}: no face that the hole made passes through some points of its \
                 position sketch, but the references of the file name its faces at as many \
                 points as the sketch has. Assumed: every point is a position (EV-252)"
            )));
        }
        for feature in &self.free_positions {
            notes.push(SldprtLossCode::DesignHolePositionsWitnessed.note(format!(
                "{feature}: the faces that the hole made pass through each point of its position \
                 sketch that no curve uses, and through no other point. Assumed: those points are \
                 its positions (EV-252)"
            )));
        }
        if !self.fillet_radii.is_empty() {
            notes.push(
                SldprtLossCode::DesignFilletRadiusFromRemaining.note(format!(
                    "fillets that name no `D1` among their dimensions: the one dimension that is \
                     not the conic ratio states the radius: {}",
                    NamedCount::of(&self.fillet_radii)
                )),
            );
        }
        for feature in &self.face_named_seeds {
            notes.push(
                SldprtLossCode::DesignPatternSeedsFromCopyFaces.note(format!(
                    "{feature}: no seed list and no seed of the record names the seeds, so the \
                 producers of the copy faces name them; a copy face can name a feature that is \
                 not a seed (DI-41)"
                )),
            );
        }
        for feature in &self.copied_seeds {
            notes.push(SldprtLossCode::DesignPatternSeedsFromCopies.note(format!(
                "{feature}: no copy face names a seed, so the copy identities name the seeds; \
                 the roster can lack seeds and can name features that are not seeds (DI-41)"
            )));
        }
        for feature in &self.raised_wraps {
            notes.push(SldprtLossCode::DesignWrapKindAssumed.note(format!(
                "{feature}: the kind byte of the wrap is 0. Assumed: the wrap raises its sketch, \
                 the one kind that the bytes 1 and 2 do not state"
            )));
        }
        for feature in &self.named_bodies {
            notes.push(SldprtLossCode::DesignBodySelectionAssumed.note(format!(
                "{feature}: the object names the bodies by faces of them, and these are stated; the \
                 feature-local body identifiers or paths that it also stores are taken to name the \
                 same bodies, and are kept as the native text of the selection"
            )));
        }
        for feature in &self.partly_named_seeds {
            notes.push(SldprtLossCode::DesignPatternSeedsPartlyNamed.note(format!(
                "{feature}: a copy face names a producer that no single earlier history record \
                 carries; the roster omits that entry (DI-41)"
            )));
        }
        for feature in &self.unstated_axes {
            notes.push(SldprtLossCode::DesignPatternAxisFromCopies.note(format!(
                "{feature}: the objects of the circular pattern state no axis; the axis runs \
                 through the centre about which the copies in the stored solid stand, directed \
                 so that a right-hand turn carries the seed towards its first copy"
            )));
        }
        for feature in &self.placed_axes {
            notes.push(SldprtLossCode::DesignPatternAxisFromCopies.note(format!(
                "{feature}: the copies in the stored solid do not stand about the axis that the \
                 objects of the circular pattern state; the axis keeps its reference and its \
                 direction and runs through the centre about which the copies stand, and the \
                 stored point and direction stay native options"
            )));
        }
        for feature in &self.contradicted_axes {
            notes.push(SldprtLossCode::DesignPatternAxisContradicted.note(format!(
                "{feature}: the copies in the stored solid do not stand about the axis that the \
                 objects of the circular pattern state; the axis keeps its reference, and the \
                 stored point and direction stay native options"
            )));
        }
        if !self.helix_frames.is_empty() {
            let features = self.helix_frames.iter();
            notes.push(SldprtLossCode::DesignHelixFrameAssumed.note(format!(
                "{} helices have no curve in the solid: {}. Their turn words and their circle \
                 give the axis, the radius and the hand. Assumed: the start angle turns from the \
                 x axis of the sketch about its normal.",
                self.helix_frames.len(),
                NamedCount::of(features),
            )));
        }
        if !self.thicken_words.is_empty() {
            let features = self.thicken_words.iter();
            notes.push(SldprtLossCode::DesignThickenWordsAssumed.note(format!(
                "the word after the thickness of a thicken is read as its side, `1` against the \
                 normal of the surface, as the plates of a stored solid lie, and `0` along it, and \
                 the next word as the merge of the result; {} thickens rest on it: {}",
                self.thicken_words.len(),
                NamedCount::of(features),
            )));
        }
        if !self.extension_methods.is_empty() {
            notes.push(SldprtLossCode::DesignExtensionMethodAssumed.note(format!(
                "{} surface extensions store no method that the decoder reads: {}. Assumed: one \
                 that makes no face of its own continues the surface of each edge, and one that \
                 does runs on tangent to it.",
                self.extension_methods.len(),
                NamedCount::of(&self.extension_methods),
            )));
        }
        if !self.fillet_distances.is_empty() {
            notes.push(
                SldprtLossCode::DesignFilletDistanceSideAssumed.note(format!(
                    "{} fillets have two distances and do not tell which face each lies on: {}. \
                 Assumed: the first distance lies on the face whose loop runs with the edge, or on \
                 the first faces of a face fillet.",
                    self.fillet_distances.len(),
                    NamedCount::of(&self.fillet_distances),
                )),
            );
        }
        if !self.plain_domes.is_empty() {
            notes.push(SldprtLossCode::DesignDomeFormAssumed.note(format!(
                "{} domes set none of the option bytes that close their object: {}. Assumed: a \
                 convex cap of the default form.",
                self.plain_domes.len(),
                NamedCount::of(&self.plain_domes),
            )));
        }
        for feature in &self.planar_boundaries {
            notes.push(
                SldprtLossCode::DesignPlanarBoundaryDefiningPaths.note(format!(
                    "{feature}: the interval stores no edge selection, so its two defining \
                     component paths supply the boundary of the planar surface; no stored result \
                     tests that pair"
                )),
            );
        }
        for feature in &self.composite_lists {
            notes.push(
                SldprtLossCode::DesignCompositeCurveListAssumed.note(format!(
                "{feature}: the composite curve stores two lists of references that differ, and \
                 the decoder takes its members from the first; the reading of the second as \
                 references to earlier curves is assumed (DI-6306)"
            )),
            );
        }
        if !self.centroid_centers.is_empty() {
            let features = self.centroid_centers.iter();
            notes.push(SldprtLossCode::DesignScaleCenterAssumed.note(format!(
                "{} scales store center word 0, which is read as the centroid of the scaled \
                 bodies; the reading is assumed until stored parts settle it (EV-249): {}",
                self.centroid_centers.len(),
                NamedCount::of(features)
            )));
        }
        if !self.origin_centers.is_empty() {
            let features = self.origin_centers.iter();
            notes.push(SldprtLossCode::DesignScaleCenterAssumed.note(format!(
                "{} scales store center word 1, which is read as the model origin; the reading \
                 is assumed until stored parts settle it (EV-249): {}",
                self.origin_centers.len(),
                NamedCount::of(features)
            )));
        }
        if !self.flex_trims.is_empty() {
            let features = self.flex_trims.iter();
            notes.push(SldprtLossCode::DesignFlexTrimNative.note(format!(
                "{} flexes have a trim plane outside their bodies, whose distance is a native \
                 option: {}",
                self.flex_trims.len(),
                NamedCount::of(features)
            )));
        }
        if !self.split_line_ways.is_empty() {
            notes.push(
                SldprtLossCode::DesignSplitLineDirectionAssumed.note(format!(
                "{} split lines state the direction of their projection by one byte: {}. Assumed: \
                 the sketch is projected both ways along its normal where the byte is 0, and one \
                 way where it is 1.",
                self.split_line_ways.len(),
                NamedCount::of(&self.split_line_ways),
            )),
            );
        }
        if !self.body_move_angles.is_empty() {
            let features = self.body_move_angles.iter();
            notes.push(SldprtLossCode::DesignBodyMoveAnglesDiffer.note(format!(
                "the angles that {} body moves store do not make the transform that they store, \
                 which the design states in place of turns: {}",
                self.body_move_angles.len(),
                NamedCount::of(features)
            )));
        }
        if !self.body_mate_sides.is_empty() {
            let features = self.body_mate_sides.iter();
            notes.push(SldprtLossCode::DesignBodyMateSideAssumed.note(format!(
                "{} body moves have a mate of which not exactly one entity is known to be on a \
                 moved body. Assumed: the first entity of such a mate is on a moved body: {}",
                self.body_mate_sides.len(),
                NamedCount::of(features)
            )));
        }
        if !self.split_line_lengths.is_empty() {
            let features = self.split_line_lengths.iter();
            notes.push(SldprtLossCode::DesignSplitLineLengthRetained.note(format!(
                "{} split lines have a dimension of their own, which is read as the length of the \
                 projection and kept as the native option `sldprt:projection_length` (DI-5040): {}",
                self.split_line_lengths.len(),
                NamedCount::of(features)
            )));
        }
        if !self.split_pieces.is_empty() {
            let features = self.split_pieces.iter();
            notes.push(SldprtLossCode::DesignSplitPiecesAssumed.note(format!(
                "no field that states whether a body split consumes a piece is known; {} body \
                 splits are taken to keep every piece: {}",
                self.split_pieces.len(),
                NamedCount::of(features)
            )));
        }
        if !self.thin_corners.is_empty() {
            let features = self.thin_corners.iter();
            notes.push(
                SldprtLossCode::FeatureThinCornerRadiusRetained.note(format!(
                "no byte is known that turns on the rounding of the corners of a thin wall, or that \
                 `D7` is its radius; {} thin extrusions keep that length as the native option \
                 `sldprt:thin_fillet_radius` (CADIR open item 49): {}",
                self.thin_corners.len(),
                NamedCount::of(features)
            )),
            );
        }
        for (place, (feature, clause)) in self.retained_paths.iter().enumerate() {
            let earlier = self.retained_paths.iter().take(place);
            if !earlier
                .clone()
                .any(|(other, held)| other == feature && held == clause)
            {
                let text = format!("{feature} retains {clause}.");
                notes.push(SldprtLossCode::FeatureSweepPathRetained.note(text));
            }
        }
        if !self.piece_paths.is_empty() {
            notes.push(SldprtLossCode::FeatureSweepPathPieceAssumed.note(format!(
                "{} sweeps name a path sketch that holds a chain of curves and a chain of pieces of \
                 their carriers, and no record names one chain; the path is taken as the chain that \
                 ends on the plane of the section: {}",
                self.piece_paths.len(),
                NamedCount::of(&self.piece_paths)
            )));
        }
        if !self.sweep_paths.is_empty() {
            let features = self.sweep_paths.iter();
            notes.push(
                SldprtLossCode::FeatureSweepPathOrientationAssumed.note(format!(
                "{} sweeps read a path of a sketch whose curves do not all run one way, or close; the \
                 path runs the way of most of them, and a closed path starts at its first curve: {}",
                self.sweep_paths.len(),
                NamedCount::of(features)
            )),
            );
        }
        if !self.shell_sides.is_empty() {
            let features = self.shell_sides.iter();
            notes.push(SldprtLossCode::DesignShellSideAssumed.note(format!(
                "{} shells have zero bytes after their thickness and are taken to have their \
                 walls inside the body, as the stored solids of such shells show; no field that \
                 states the side is known: {}",
                self.shell_sides.len(),
                NamedCount::of(features)
            )));
        }
        if !self.offset_sides.is_empty() {
            let features = self.offset_sides.iter();
            notes.push(SldprtLossCode::DesignOffsetSideAssumed.note(format!(
                "{} offsets of faces are taken along the normals of their faces, or against them \
                 where the object states a reversal; the normal that this flag refers to is \
                 not established (DI-126): {}",
                self.offset_sides.len(),
                NamedCount::of(features)
            )));
        }
        if !self.surface_words.is_empty() {
            let features = self.surface_words.iter();
            notes.push(SldprtLossCode::DesignSurfaceWordsAssumed.note(format!(
                "the closing words of a surface feature are read as its solid, its merge, its \
                 closed gap or the kind of its ruled lines, the flag of a cut by a surface as \
                 the side that it keeps, and the boxes of a trim as the pieces that it \
                 keeps, because the features that follow agree with this reading; {} features \
                 rest on it: {}",
                self.surface_words.len(),
                NamedCount::of(features)
            )));
        }
        if !self.rib_words.is_empty() {
            let features = self.rib_words.iter();
            notes.push(SldprtLossCode::DesignRibWordsAssumed.note(format!(
                "the flags 0x1, 0x2 and 0x10 of a rib are read as growth along the sketch normal, \
                 thickness on both sides and growth to the other side of the curves, as the walls \
                 of ribs in a stored solid lie; the end at which a draft states the thickness is \
                 not read; {} ribs rest on it: {}",
                self.rib_words.len(),
                NamedCount::of(features)
            )));
        }
        if !self.sweep_options.is_empty() {
            notes.push(SldprtLossCode::FeatureSweepOptionsRetained.note(format!(
                "Sweep guide curves, path alignment and cap settings remain in native records: {}",
                NamedCount::of(&self.sweep_options)
            )));
        }
        if !self.body_deletions.is_empty() {
            let features = self.body_deletions.iter();
            notes.push(SldprtLossCode::DesignBodyRetentionAssumed.note(format!(
                "{} body deletions store no compact mode field, and no other field that states \
                 whether they delete or keep their selected bodies is known; they are taken to \
                 delete them: {}",
                self.body_deletions.len(),
                NamedCount::of(features)
            )));
        }
        if !self.sweep_walls.is_empty() {
            notes.push(SldprtLossCode::FeatureSweepOptionsRetained.note(format!(
                "Sweep options that state a thin wall were not read and remain in native records: {}",
                NamedCount::of(&self.sweep_walls)
            )));
        }
        if !self.sweep_laws.is_empty() {
            let features = self.sweep_laws.iter();
            notes.push(SldprtLossCode::DesignSweepLawAssumed.note(format!(
                "the options of {} sweeps refer to no curve but the path, and no field that states \
                 the law of the section is known; the section is taken to follow the path without a twist, as in each \
                 sweep whose solid shows its law: {}",
                self.sweep_laws.len(),
                NamedCount::of(features)
            )));
        }
        if !self.sweep_merges.is_empty() {
            let features = self.sweep_merges.iter();
            notes.push(SldprtLossCode::FeatureSweepMergeAssumed.note(format!(
                "{} sweeps of a generated circle join the bodies, though no record states that \
                 they merge: {}",
                self.sweep_merges.len(),
                NamedCount::of(features)
            )));
        }
        if !self.draft_pulls.is_empty() {
            notes.push(SldprtLossCode::DesignDraftPullSenseAssumed.note(format!(
                "{} drafts state the plane that gives their pull and no sense that the decoder \
                 reads: {}. Assumed: the pull runs along the normal of the plane.",
                self.draft_pulls.len(),
                NamedCount::of(&self.draft_pulls),
            )));
        }
        if !self.draft_edges.is_empty() {
            let features = self.draft_edges.iter();
            notes.push(SldprtLossCode::DesignDraftSideNative.note(format!(
                "{} drafts take the faces beside their parting edges; the word of each edge, which \
                 can state the side, is a native option: {}",
                self.draft_edges.len(),
                NamedCount::of(features),
            )));
        }
        if !self.draft_roles.is_empty() {
            let features = self.draft_roles.iter();
            notes.push(
                SldprtLossCode::FeatureDraftAddressedRolesAssumed.note(format!(
                "{} Drafts store addressed face-reference wrappers, whose fields do not tell a \
                 neutral-plane Draft from a step or parting-line Draft; the first wrapper is \
                 read as the neutral plane and the rest as the drafted faces: {}",
                self.draft_roles.len(),
                NamedCount::of(features)
            )),
            );
        }
        if !self.chamfer_orders.is_empty() {
            let features = self.chamfer_orders.iter();
            notes.push(
                SldprtLossCode::FeatureChamferDistanceOrderAssumed.note(format!(
                    "{} chamfers of two distances whose dimension names give no order take the \
                 record order as the first and the second distance: {}",
                    self.chamfer_orders.len(),
                    NamedCount::of(features)
                )),
            );
        }
        if !self.chamfer_flags.is_empty() {
            let features = self.chamfer_flags.iter();
            notes.push(SldprtLossCode::FeatureChamferReferenceAssumed.note(format!(
                "{} chamfers take their reference face by the flag byte before their edge, \
                 which no stored point of their dimension confirms: {}",
                self.chamfer_flags.len(),
                NamedCount::of(features)
            )));
        }
        if !self.chamfer_references.is_empty() {
            let features = self.chamfer_references.iter();
            notes.push(SldprtLossCode::FeatureChamferReferenceAssumed.note(format!(
                "{} chamfers of several edges state the reference face of one edge; every other \
                 edge is taken to have its reference face on the same side of the selected or \
                 shared face: {}",
                self.chamfer_references.len(),
                NamedCount::of(features)
            )));
        }
        if !self.chamfer_record_edges.is_empty() {
            let features = self.chamfer_record_edges.iter();
            notes.push(
                SldprtLossCode::FeatureChamferRecordEdgesAssumed.note(format!(
                    "{} chamfers hold one edge vector outside their mark records, which \
                 repeats a reference of the records; the edge references of the records \
                 are taken as the edges that the chamfer blends, and can name further \
                 edges that it does not blend: {}",
                    self.chamfer_record_edges.len(),
                    NamedCount::of(features)
                )),
            );
        }
        let mut foreign = |code: SldprtLossCode, features: &[FeatureId], what: &str| {
            if !features.is_empty() {
                notes.push(code.note(format!(
                    "{} operands are entities of another document of the assembly that the part \
                     is edited in; {what}: {}",
                    features.len(),
                    NamedCount::of(features)
                )));
            }
        };
        foreign(
            SldprtLossCode::DesignInContextCopyUnread,
            &self.foreign.picked,
            "of the geometry that the part backs up with the reference, only the plane of a flat \
             face that an extrude ends at is read; the rest stays in the native stream",
        );
        foreign(
            SldprtLossCode::DesignInContextConfigurationAssumed,
            &self.foreign.configured,
            "the configuration that the reference names is taken as that of the assembly",
        );
        if !self.native.is_empty() {
            let features = self.native.iter();
            notes.push(SldprtLossCode::DesignOperandNative.note(format!(
                "{} features pick an operand that the decoder does not resolve, by its native \
                 name alone: {}",
                self.native.len(),
                NamedCount::of(features)
            )));
        }
        let profiles = self
            .unread
            .iter()
            .filter(|(_, operand)| *operand == EXTRUDE_PROFILE)
            .map(|(feature, _)| feature.as_str().to_owned())
            .collect::<Vec<_>>();
        if !profiles.is_empty() {
            notes.push(SldprtLossCode::DesignExtrudeProfileUnresolved.note(format!(
                "extrudes without a resolved profile sketch or region selection: {}",
                NamedCount::of(profiles)
            )));
        }
        for (operand, features) in &by_group(self.unread.iter().map(|(f, o)| (*o, f))) {
            let code = match *operand {
                PATTERN_SEEDS => SldprtLossCode::DesignPatternSeedsUnread,
                PATTERN_AXIS => SldprtLossCode::DesignPatternAxisUnread,
                PATTERN_COUNT => SldprtLossCode::DesignPatternCountUnread,
                PATTERN_ANGLE => SldprtLossCode::DesignPatternAngleUnread,
                PATTERN_SPACING => SldprtLossCode::DesignPatternSpacingNative,
                _ => continue,
            };
            notes.push(code.note(format!("{operand}: {}", NamedCount::of(features))));
        }
        if !self.fill_patterns.is_empty() {
            let features = self.fill_patterns.iter();
            notes.push(SldprtLossCode::DesignPatternLayoutNative.note(format!(
                "{} fill patterns keep their layout, and the seed that a pattern makes itself, as \
                 native options: {}",
                self.fill_patterns.len(),
                NamedCount::of(features),
            )));
        }
        if !self.pattern_centers.is_empty() {
            let features = self.pattern_centers.iter();
            notes.push(
                SldprtLossCode::DesignSketchPatternCenterAssumed.note(format!(
                "{} circular patterns of sketches name no center point that stands where their \
                 copies turn about; each is assumed to turn about the point of its sketch, or its \
                 origin, that stands there: {}",
                self.pattern_centers.len(),
                NamedCount::of(features),
            )),
            );
        }
        if !self.deformations.is_empty() {
            let features = self.deformations.iter();
            notes.push(SldprtLossCode::DesignDeformationNative.note(format!(
                "{} deforms and freeforms name the faces that they shape; the curves, points and \
                 control values that state the new shape stay in the native records: {}",
                self.deformations.len(),
                NamedCount::of(features),
            )));
        }
        if !self.gussets.is_empty() {
            let features = self.gussets.iter();
            notes.push(SldprtLossCode::DesignGussetShapeNative.note(format!(
                "{} gussets keep the dimensions of their shape as native options: {}",
                self.gussets.len(),
                NamedCount::of(features),
            )));
        }
        if !self.molds.is_empty() {
            let features = self.molds.iter();
            notes.push(SldprtLossCode::DesignMoldOperandNative.note(format!(
                "{} mold features keep the operands that CADIR has no form for as native options; \
                 the loops of a shut-off surface stand in one boundary: {}",
                self.molds.len(),
                NamedCount::of(features),
            )));
        }
        if !self.weld_beads.is_empty() {
            let features = self.weld_beads.iter();
            notes.push(SldprtLossCode::DesignWeldBeadNative.note(format!(
                "{} weld beads keep their face sets, sizes and side words as native options: {}",
                self.weld_beads.len(),
                NamedCount::of(features),
            )));
        }
        if !self.members.is_empty() {
            let features = self.members.iter();
            notes.push(SldprtLossCode::DesignMemberLayoutNative.note(format!(
                "{} structural members keep the placement of the profile, the words of the segments \
                 and the trims as native options: {}",
                self.members.len(),
                NamedCount::of(features),
            )));
        }
        notes.extend(operand_note(&merge_unread(&self.unread, configured_unread)));
        notes
    }

    /// Adds the sweep paths that the projection `other` of a configuration retains.
    pub(super) fn retain_paths_of(&mut self, other: &Self) {
        let paths = other.retained_paths.iter();
        self.retained_paths.extend(paths.cloned());
    }

    pub(super) fn unread_operands(&self) -> Vec<(FeatureId, &'static str)> {
        self.unread.clone()
    }

    pub(super) fn table_pattern_unread_operands(&self) -> Vec<(FeatureId, &'static str)> {
        self.table_pattern_unread.clone()
    }
}

pub(super) fn merge_unread(
    base: &[(FeatureId, &'static str)],
    extra: &[(FeatureId, &'static str)],
) -> Vec<(FeatureId, &'static str)> {
    let mut merged = base.to_vec();
    for item in extra {
        if !merged.contains(item) {
            merged.push(item.clone());
        }
    }
    merged
}

/// Whether a boundary feature makes a surface. The history writes a solid boundary as a `Boundary`
/// element and a boundary surface as a `Feature` element.
fn boundary_surface(record: &records::Feature) -> bool {
    record.input_class.as_deref() == Some("moNetBlend_c") && record.xml_tag == "Feature"
}

pub(super) fn adds_material(record: &records::Feature) -> bool {
    !boundary_surface(record)
        && matches!(
            record.input_class.as_deref(),
            Some(
                "moRevolution_c"
                    | "moRevolutionThin_c"
                    | "moSweep_c"
                    | "moBlend_c"
                    | "moNetBlend_c"
            )
        )
}

fn is_sheet_record(record: &records::Feature) -> bool {
    let class = record.input_class.as_deref().unwrap_or_default();
    matches!(
        crate::classification::native_object_class(class),
        crate::classification::NativeClassKind::SurfaceExtrusion
            | crate::classification::NativeClassKind::SurfaceRevolution
            | crate::classification::NativeClassKind::SweepReferenceSurface
            | crate::classification::NativeClassKind::SurfaceLoft
    ) || boundary_surface(record)
        || matches_alnum_ascii(&record.kind, b"surfacesweep")
        || matches_alnum_ascii(&record.kind, b"surfaceloft")
}

pub(super) fn by_group<K: PartialEq, V>(
    items: impl IntoIterator<Item = (K, V)>,
) -> Vec<(K, Vec<V>)> {
    let mut groups = Vec::<(K, Vec<V>)>::new();
    for (key, value) in items {
        match groups.iter_mut().find(|(known, _)| known == &key) {
            Some((_, values)) => values.push(value),
            None => groups.push((key, vec![value])),
        }
    }
    groups
}

pub(super) fn operand_note(unread: &[(FeatureId, &'static str)]) -> Option<LossNote> {
    let operands = by_group(unread.iter().map(|(feature, operand)| (*operand, feature)))
        .iter()
        .map(|(operand, features)| {
            let features = features.iter().map(|feature| feature.as_str().to_owned());
            format!("{operand}: {}", NamedCount::of(features))
        })
        .collect::<Vec<_>>();
    (!operands.is_empty()).then(|| {
        SldprtLossCode::DesignOperandUnread.note(format!(
            "operands of features that the decoder does not read: {}",
            operands.join("; ")
        ))
    })
}

pub(super) struct Reader<'a> {
    feature: &'a Feature,
    record: &'a records::Feature,
    context: &'a Context<'a>,
    geometry_hole_profiles: &'a std::collections::HashMap<String, &'a records::Feature>,
    body: bool,
    out: &'a mut Out,
}

impl Reader<'_> {
    fn unread(&mut self, operand: &'static str) {
        let unread = (self.feature.id.clone(), operand);
        if self.out.unread.last() != Some(&unread) {
            self.out.unread.push(unread);
        }
    }

    fn table_pattern_unread(&mut self, operand: &'static str) {
        self.unread(operand);
        let unread = (self.feature.id.clone(), operand);
        if !self.out.table_pattern_unread.contains(&unread) {
            self.out.table_pattern_unread.push(unread);
        }
    }

    fn radius_from_remaining(&mut self) {
        self.out.fillet_radii.push(self.feature.id.clone());
    }

    fn configuration_conflict(&mut self) {
        if !self.context.compare_keywords {
            return;
        }
        self.out
            .configuration_conflicts
            .insert(self.record.id.clone());
    }

    fn inferred(&mut self, path: &'static str) {
        self.out.inferred.push((self.feature.id.clone(), path));
    }
}

pub(super) fn project(features: &mut [Feature], context: &Context<'_>) -> Out {
    let mut out = Out::default();
    let claimed = context
        .read
        .objects
        .hole_profiles
        .values()
        .map(|profile| profile.id.as_str())
        .collect::<std::collections::HashSet<_>>();
    let geometry_hole_profiles = context
        .read
        .histories
        .iter()
        .flat_map(|history| {
            crate::resolved_features::holes::serialized_hole_profiles(
                history,
                context.read.lanes,
                &|profile| {
                    matches!(
                        hole::hole_profile(context, profile),
                        Some(hole::ProfileEvidence::Geometry(_))
                    )
                },
            )
        })
        .filter(|(_, profile)| !claimed.contains(profile.id.as_str()))
        .map(|(hole, profile)| (hole.id.clone(), profile))
        .collect();
    let mut body = false;
    for feature in features.iter_mut() {
        let before = body;
        let record = context.read.record(feature);
        if matches!(
            &feature.definition.operation,
            FeatureOperation::Native { .. }
        ) {
            if let Some(record) = record {
                native_parents(context, feature, record);
            }
        }
        if let FeatureOperation::Unresolved { family, .. } = feature.definition.operation {
            if let Some(record) = record {
                let unread = out.unread.len();
                let bound = out.bound.len();
                let operation = read(
                    family,
                    Reader {
                        feature,
                        record,
                        context,
                        geometry_hole_profiles: &geometry_hole_profiles,
                        body: before,
                        out: &mut out,
                    },
                );
                if let Some(operation) = operation {
                    feature.definition.operation = operation;
                    let offset = context.read.datums.offsets.contains_key(&record.id);
                    let mut names = record.parameters.keys().map(NonBlankString::as_str);
                    let free = names.any(|name| {
                        let parameter = context.entries.owned(&feature.id, name);
                        let parameter = parameter.filter(|own| !context.entries.repeats(own));
                        parameter.is_some_and(|parameter| {
                            let mut held = out.bound[bound..].iter().map(|(held, _)| held);
                            !((offset && name == "D1")
                                || held.any(|held| held == parameter)
                                || context.read.shows_sketch_dimension(record, name))
                        })
                    });
                    if free {
                        let operand = "a dimension that no operand holds";
                        out.unread.push((feature.id.clone(), operand));
                    }
                    if out.unread.len() > unread {
                        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                    }
                } else {
                    native_parents(context, feature, record);
                }
            }
        }
        let modeled_thread = record
            .and_then(|record| record.input_class.as_deref())
            .is_some_and(|class| class == super::swept::MODELED_THREAD_CLASS);
        body |= changes_body(feature, context.read)
            && (modeled_thread
                || (record.is_none_or(|record| !is_sheet_record(record))
                    && makes_solid(&feature.definition.operation)));
    }
    join_no_solid(features, context, &mut out);
    out
}

/// The merge word of a thicken can stay set where no solid stands before the thicken, which then
/// makes a new body.
fn join_no_solid(features: &mut [Feature], context: &Context<'_>, out: &mut Out) {
    let place = |feature: &Feature| context.order.get(&feature.id).copied();
    let solids = features
        .iter()
        .filter(|feature| !feature.is_suppressed() && makes_solid(&feature.definition.operation));
    let Some(first) = solids.filter_map(place).min() else {
        return;
    };
    for feature in features.iter_mut() {
        let earlier = place(feature).is_some_and(|place| place <= first);
        if earlier && matches!(&feature.definition.operation, FeatureOperation::Thicken(_)) {
            if let Some(path) = feature.definition.operation.promote_leading_new_body() {
                out.inferred.push((feature.id.clone(), path));
            }
        }
    }
}

const BASE_FLANGE_KIND: &str = "sldprt:base_flange";

/// Whether `operation` makes a solid where none stands before it. An operation whose result the
/// decoder does not know counts as one that does, and so does a knit that can close into a solid.
fn makes_solid(operation: &FeatureOperation) -> bool {
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
    use cadmpeg_ir::design::options::Solidify;

    if let Some(output) = operation.solid_output() {
        return output.body != Some(cadmpeg_ir::design::options::BodyForm::Sheet);
    }
    match operation {
        // The other kinds change a wall.
        FeatureOperation::SheetMetal(sheet) => match &sheet.kind {
            SheetMetalKind::Wall { .. } => true,
            SheetMetalKind::Native(kind) => kind.as_str() == BASE_FLANGE_KIND,
            _ => false,
        },
        FeatureOperation::Knit(knit) => knit.output.solid != Some(Solidify::Sheet),
        FeatureOperation::Thicken(_)
        | FeatureOperation::Primitive(_)
        | FeatureOperation::BoundaryFill(_)
        | FeatureOperation::Form(_)
        | FeatureOperation::Stored { .. }
        | FeatureOperation::Unresolved { .. }
        | FeatureOperation::Native { marker: None, .. } => true,
        _ => false,
    }
}

pub(super) fn break_corners(
    features: &[Feature],
    context: &Context<'_>,
    out: &mut Out,
) -> break_corner::Stated {
    let mut stated = break_corner::Stated::default();
    let geometry_hole_profiles = std::collections::HashMap::new();
    for feature in features {
        let Some(record) = context
            .read
            .record(feature)
            .filter(|record| record.input_class.as_deref() == Some(break_corner::CLASS))
        else {
            continue;
        };
        let reader = Reader {
            feature,
            record,
            context,
            geometry_hole_profiles: &geometry_hole_profiles,
            body: true,
            out,
        };
        match dressup::break_corner(reader) {
            Ok(operation) => {
                stated.operations.insert(feature.id.clone(), operation);
            }
            Err(reason) => {
                stated.missing.insert(feature.id.clone(), reason);
            }
        }
    }
    stated
}

/// The edges that the edge records of each edge flange name, for the flanges whose edges all have
/// names in the design.
pub(super) fn flange_edges(
    features: &[Feature],
    context: &Context<'_>,
    out: &mut Out,
) -> BTreeMap<FeatureId, Vec<Picked>> {
    let geometry_hole_profiles = std::collections::HashMap::new();
    let mut edges = BTreeMap::new();
    for feature in features {
        let Some(record) = context
            .read
            .record(feature)
            .filter(|record| record.input_class.as_deref() == Some(EDGE_FLANGE_CLASS))
        else {
            continue;
        };
        let Some(stored) = context.read.named(record, ExactProfiles::flange_edges) else {
            continue;
        };
        let reader = Reader {
            feature,
            record,
            context,
            geometry_hole_profiles: &geometry_hole_profiles,
            body: true,
            out: &mut *out,
        };
        let picks = stored.into_iter().map(|edge| reader.entity(edge));
        if let Some(picks) = picks.collect::<Option<Vec<_>>>() {
            edges.insert(feature.id.clone(), picks);
        }
    }
    edges
}

fn native_parents(context: &Context<'_>, feature: &Feature, record: &records::Feature) {
    for face in context.read.faces(record) {
        for native in face.producers.iter().map(String::as_str).chain(face.owner) {
            if let Some(parent) = context
                .features
                .get(native)
                .filter(|parent| *parent != &feature.id)
            {
                context.name(parent, &feature.id);
            }
        }
    }
}

fn read(family: OperationFamily, reader: Reader<'_>) -> Option<FeatureOperation> {
    if let Some(form) = source::SourceForm::of(reader.record) {
        return Some(source::read(form, reader));
    }
    match family {
        OperationFamily::Combine => Some(body::combine(reader)),
        OperationFamily::DeleteBodies => Some(body::delete_bodies(reader)),
        OperationFamily::DeleteFaces => Some(body::delete_faces(reader)),
        OperationFamily::Flex => Some(flex::flex(reader)),
        OperationFamily::MoveFaces => Some(body::move_faces(reader)),
        OperationFamily::ReplaceFaces => Some(body::replace_faces(reader)),
        OperationFamily::Split => Some(body::split(reader)),
        OperationFamily::TransformBodies => Some(body::transform(reader)),
        OperationFamily::Datum => datum::read(reader),
        OperationFamily::Chamfer => Some(dressup::chamfer(reader)),
        OperationFamily::Dome => Some(dressup::dome(reader)),
        OperationFamily::Draft => Some(dressup::draft(reader)),
        OperationFamily::Emboss => Some(dressup::wrap(reader)),
        OperationFamily::Fillet => Some(dressup::fillet(reader)),
        OperationFamily::Shell => Some(dressup::shell(reader)),
        OperationFamily::Hole => Some(hole::hole(reader)),
        OperationFamily::Thread
            if reader.record.input_class.as_deref() == Some(super::swept::MODELED_THREAD_CLASS) =>
        {
            Some(thread::modeled_thread(reader))
        }
        OperationFamily::Thread => Some(hole::thread(reader)),
        OperationFamily::Pattern => Some(pattern::read(reader)),
        OperationFamily::BoundaryFill => Some(surface::boundary_fill(reader)),
        OperationFamily::Extend => Some(surface::extend(reader)),
        OperationFamily::ImplicitSweep => Some(surface::ruled(reader)),
        OperationFamily::Knit => Some(surface::knit(reader)),
        OperationFamily::Offset => Some(surface::offset(reader)),
        OperationFamily::Patch
            if reader.record.input_class.as_deref()
                == Some(super::operation::PLANAR_SURFACE_CLASS) =>
        {
            Some(surface::planar(reader))
        }
        OperationFamily::Patch => Some(surface::patch(reader)),
        OperationFamily::Thicken => Some(surface::thicken(reader)),
        OperationFamily::Curve => Some(surface::curve(reader)),
        OperationFamily::Extrude => Some(extrude::extrude(reader)),
        OperationFamily::Revolve => Some(revolve::revolve(reader)),
        OperationFamily::Loft => Some(swept::loft(reader)),
        OperationFamily::Rib => Some(swept::rib(reader)),
        OperationFamily::Sweep
            if reader.record.input_class.as_deref() == Some("moWeldMemberFeat_c") =>
        {
            Some(swept::member(reader))
        }
        OperationFamily::Sweep => Some(swept::sweep(reader)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Out, SldprtLossCode};

    #[test]
    fn missing_pattern_operands_have_distinct_loss_codes() {
        for (operand, code) in [
            (
                "the seeds of a pattern",
                SldprtLossCode::DesignPatternSeedsUnread,
            ),
            (
                "the axis of a circular pattern",
                SldprtLossCode::DesignPatternAxisUnread,
            ),
            (
                "the count of a pattern",
                SldprtLossCode::DesignPatternCountUnread,
            ),
            (
                "the angle of a circular pattern",
                SldprtLossCode::DesignPatternAngleUnread,
            ),
            (
                "the spacing interpretation of a circular pattern",
                SldprtLossCode::DesignPatternSpacingNative,
            ),
        ] {
            let mut out = Out::default();
            out.unread.push((
                "sldprt:model:feature#1:1".to_owned().try_into().unwrap(),
                operand,
            ));
            assert!(out.notes().iter().any(|note| note.code == code.kind()));
        }
    }
}
