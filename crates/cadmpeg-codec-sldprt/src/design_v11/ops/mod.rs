// SPDX-License-Identifier: Apache-2.0
//! The operation of a feature, stated from its record.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(super) mod agreement;
mod body;
mod body_move;
mod chamfer_witness;
pub(super) mod datum;
pub(super) mod dimensions;
mod draft_points;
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
use crate::carchive::reader::WalkedEntity;
use crate::history::classify::matches_alnum_ascii;
use crate::loss::SldprtLossCode;
use crate::records;
use crate::resolved_features::hems::Hem;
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
    /// The sketches that refer to a silhouette edge or vertex whose place the reference does not
    /// hold.
    silhouettes: Vec<FeatureId>,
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
    split_pieces_unread: Vec<FeatureId>,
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
    macros: Vec<FeatureId>,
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
    /// The fillets and chamfers that name loops.
    loop_edges: Vec<FeatureId>,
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

    pub(super) fn passed_over_contours(&self) -> Vec<FeatureId> {
        let extrudes = self.extrudes.profiles.passed_over.iter();
        let revolves = self.revolves.profiles.passed_over.iter();
        extrudes.chain(revolves).cloned().collect()
    }

    pub(super) fn unmatched_contours(&self) -> Vec<FeatureId> {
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
        notes.extend(SldprtLossCode::DesignHoleStartAssumed.notes_about(
            &self.unmeasured_hole_starts,
            "the decoder cannot measure the face that a face reference of the \
                 placement sketch names against the placement, so that face supplies the hole \
                 start face",
        ));
        notes.extend(SldprtLossCode::DesignHoleStartAssumed.notes_about(
            &self.datum_hole_starts,
            "the datum plane that the placement sketch names supplies the hole \
                 start face",
        ));
        notes.extend(SldprtLossCode::DesignHoleStartPlaneFace.notes_about(
            &self.plane_starts,
            "the placement sketch states no surface selection and no walked face, so \
                 the one face of the stored body on the plane of that sketch, which no feature \
                 after the hole made, supplies the start",
        ));
        notes.extend(SldprtLossCode::DesignHoleStartPointFace.notes_about(
            &self.point_starts,
            "the 3D position sketch of the hole states no placement plane, so the \
                 one planar face of the stored body that holds every point of that sketch supplies \
                 the start",
        ));
        notes.extend(SldprtLossCode::DesignHoleBodyChainAssumed.notes_about(
            &self.hole_chains,
            "the scope of the hole names its bodies by identifiers alone, which are \
                 kept as native text. Assumed: they run from the last feature that changed each \
                 body back to the one that made it, that one names the body, and a mirror of \
                 bodies between them joins its result to the body",
        ));
        notes.extend(SldprtLossCode::DesignHoleBodyIdentifiersNative.notes_about(
            &self.hole_body_ids,
            "the object names the bodies that the hole cuts, and these are stated; \
                 the feature-local body identifiers after them are kept as the native text of the \
                 selection, and the bodies that they name are unread",
        ));
        notes.extend(SldprtLossCode::DesignHolePositionsWitnessed.notes_about(
            &self.hole_positions,
            "no face that the hole made passes through some points of its \
                 position sketch; every point stays a position (EV-252)",
        ));
        notes.extend(SldprtLossCode::DesignHolePositionsWitnessed.notes_about(
            &self.referenced_positions,
            "no face that the hole made passes through some points of its \
                 position sketch, but the references of the file name its faces at as many \
                 points as the sketch has. Assumed: every point is a position (EV-252)",
        ));
        notes.extend(SldprtLossCode::DesignHolePositionsWitnessed.notes_about(
            &self.free_positions,
            "the faces that the hole made pass through each point of its position \
                 sketch that no curve uses, and through no other point. Assumed: those points are \
                 its positions (EV-252)",
        ));
        notes.extend(SldprtLossCode::DesignFilletRadiusFromRemaining.notes_about(
            &self.fillet_radii,
            "the fillet names no `D1` among its dimensions, so the one dimension that is not the \
             conic ratio states the radius",
        ));
        notes.extend(SldprtLossCode::DesignPatternSeedsFromCopyFaces.notes_about(
            &self.face_named_seeds,
            "no seed list and no seed of the record names the seeds, so the \
                 producers of the copy faces name them; a copy face can name a feature that is \
                 not a seed (DI-41)",
        ));
        notes.extend(SldprtLossCode::DesignPatternSeedsFromCopies.notes_about(
            &self.copied_seeds,
            "no copy face names a seed, so the copy identities name the seeds; \
                 the roster can lack seeds and can name features that are not seeds (DI-41)",
        ));
        notes.extend(SldprtLossCode::DesignWrapKindAssumed.notes_about(
            &self.raised_wraps,
            "the kind byte of the wrap is 0. Assumed: the wrap raises its sketch, \
                 the one kind that the bytes 1 and 2 do not state",
        ));
        notes.extend(SldprtLossCode::DesignBodySelectionAssumed.notes_about(
            &self.named_bodies,
            "the object names the bodies by faces of them, and these are stated; the \
                 feature-local body identifiers or paths that it also stores are taken to name the \
                 same bodies, and are kept as the native text of the selection",
        ));
        notes.extend(SldprtLossCode::DesignPatternSeedsPartlyNamed.notes_about(
            &self.partly_named_seeds,
            "a copy face names a producer that no single earlier history record \
                 carries; the roster omits that entry (DI-41)",
        ));
        notes.extend(SldprtLossCode::DesignPatternAxisFromCopies.notes_about(
            &self.unstated_axes,
            "the objects of the circular pattern state no axis; the axis runs \
                 through the centre about which the copies in the stored solid stand, directed \
                 so that a right-hand turn carries the seed towards its first copy",
        ));
        notes.extend(SldprtLossCode::DesignPatternAxisFromCopies.notes_about(
            &self.placed_axes,
            "the copies in the stored solid do not stand about the axis that the \
                 objects of the circular pattern state; the axis keeps its reference and its \
                 direction and runs through the centre about which the copies stand, and the \
                 stored point and direction stay native options",
        ));
        notes.extend(SldprtLossCode::DesignPatternAxisContradicted.notes_about(
            &self.contradicted_axes,
            "the copies in the stored solid do not stand about the axis that the \
                 objects of the circular pattern state; the axis keeps its reference, and the \
                 stored point and direction stay native options",
        ));
        notes.extend(SldprtLossCode::DesignHelixFrameAssumed.notes_about(
            &self.helix_frames,
            "the decoder took the frame of the helix from no stored curve. Its turn words and its circle give the \
             axis, the radius and the hand. Assumed: the start angle turns from the x axis of the \
             sketch about its normal",
        ));
        notes.extend(SldprtLossCode::DesignThickenWordsAssumed.notes_about(
            &self.thicken_words,
            "the word after the thickness is read as the side of the thicken, `1` against the \
             normal of the surface, as the plates of a stored solid lie, and `0` along it, and the \
             next word as the merge of the result",
        ));
        notes.extend(SldprtLossCode::DesignExtensionMethodAssumed.notes_about(
            &self.extension_methods,
            "the surface extension stores no method that the decoder reads. Assumed: one that \
             makes no face of its own continues the surface of each edge, and one that does runs \
             on tangent to it",
        ));
        notes.extend(SldprtLossCode::DesignFilletDistanceSideAssumed.notes_about(
            &self.fillet_distances,
            "the fillet has two distances and does not tell which face each lies on. Assumed: the \
             first distance lies on the face whose loop runs with the edge, or on the first faces \
             of a face fillet",
        ));
        notes.extend(SldprtLossCode::DesignLoopEdgesAssumed.notes_about(
            &self.loop_edges,
            "the fillet or chamfer names loops, each by a list of faces. Assumed: it takes all the \
             edges of each loop, the first face is the face of the loop, and the others are the \
             faces across its edges in their order",
        ));
        notes.extend(SldprtLossCode::DesignDomeFormAssumed.notes_about(
            &self.plain_domes,
            "the dome sets none of the option bytes that close its object. Assumed: a convex cap \
             of the default form",
        ));
        notes.extend(
            SldprtLossCode::DesignPlanarBoundaryDefiningPaths.notes_about(
                &self.planar_boundaries,
                "the interval stores no edge selection, so its two defining \
                     component paths supply the boundary of the planar surface; no stored result \
                     tests that pair",
            ),
        );
        notes.extend(SldprtLossCode::DesignScaleCenterAssumed.notes_about(
            &self.centroid_centers,
            "the scale stores center word 0, which is read as the centroid of the scaled bodies; \
             the reading is assumed until stored parts settle it (EV-249)",
        ));
        notes.extend(SldprtLossCode::DesignScaleCenterAssumed.notes_about(
            &self.origin_centers,
            "the scale stores center word 1, which is read as the model origin; the reading is \
             assumed until stored parts settle it (EV-249)",
        ));
        notes.extend(SldprtLossCode::DesignFlexTrimNative.notes_about(
            &self.flex_trims,
            "the flex has a trim plane outside its bodies, whose distance is a native option",
        ));
        notes.extend(SldprtLossCode::DesignSplitLineDirectionAssumed.notes_about(
            &self.split_line_ways,
            "the split line states the direction of its projection by one byte. Assumed: the \
             sketch is projected both ways along its normal where the byte is 0, and one way where \
             it is 1",
        ));
        notes.extend(SldprtLossCode::DesignBodyMoveAnglesDiffer.notes_about(
            &self.body_move_angles,
            "the angles that the body move stores do not make the transform that it stores, which \
             the design states in place of turns",
        ));
        notes.extend(SldprtLossCode::DesignBodyMateSideAssumed.notes_about(
            &self.body_mate_sides,
            "the body move has a mate of which not exactly one entity is known to be on a moved \
             body. Assumed: the first entity of such a mate is on a moved body",
        ));
        notes.extend(SldprtLossCode::DesignCompositeCurveListAssumed.notes_about(
            &self.composite_lists,
            "the composite curve stores two lists of references that differ, and the decoder takes \
             its members from the first; the reading of the second as references to earlier curves \
             is assumed (DI-6306)",
        ));
        for (place, (feature, clause)) in self.retained_paths.iter().enumerate() {
            let mut earlier = self.retained_paths.iter().take(place);
            if !earlier.any(|(other, held)| other == feature && held == clause) {
                notes.push(
                    SldprtLossCode::FeatureSweepPathRetained
                        .note_about(feature, format_args!("the sweep retains {clause}")),
                );
            }
        }
        notes.extend(SldprtLossCode::FeatureSweepPathPieceAssumed.notes_about(
            &self.piece_paths,
            "the sweep names a path sketch that holds a chain of curves and a chain of pieces of \
             their carriers, and no record names one chain; the path is taken as the chain that \
             ends on the plane of the section",
        ));
        notes.extend(SldprtLossCode::DesignRibWordsAssumed.notes_about(
            &self.rib_words,
            "the flags 0x1, 0x2 and 0x10 of the rib are read as growth along the sketch normal, \
             thickness on both sides and growth to the other side of the curves, as the walls of \
             ribs in a stored solid lie; the end at which a draft states the thickness is not read",
        ));
        notes.extend(SldprtLossCode::DesignSplitLineLengthRetained.notes_about(
            &self.split_line_lengths,
            "the split line has a dimension of its own, which is read as the length of the \
             projection and kept as the native option `sldprt:projection_length` (DI-5040)",
        ));
        notes.extend(SldprtLossCode::FeatureSplitOperandsUnread.notes_about(
            &self.split_pieces_unread,
            "the decoder does not read a piece, a face of a piece or a surface that the body split \
             names before its tools",
        ));
        notes.extend(SldprtLossCode::DesignSplitPiecesAssumed.notes_about(
            &self.split_pieces,
            "no field that states whether a body split consumes a piece is known. Assumed: the \
             split keeps every piece",
        ));
        notes.extend(SldprtLossCode::FeatureThinCornerRadiusRetained.notes_about(
            &self.thin_corners,
            "no byte is known that turns on the rounding of the corners of a thin wall, or that \
             `D7` is its radius; the extrusion keeps that length as the native option \
             `sldprt:thin_fillet_radius` (CADIR open item 49)",
        ));
        notes.extend(SldprtLossCode::FeatureSweepPathOrientationAssumed.notes_about(
            &self.sweep_paths,
            "the sweep reads a path of a sketch whose curves do not all run one way, or close; the \
             path runs the way of most of them, and a closed path starts at its first curve",
        ));
        notes.extend(SldprtLossCode::DesignShellSideAssumed.notes_about(
            &self.shell_sides,
            "the shell has zero bytes after its thickness and is taken to have its walls inside \
             the body, as the stored solids of such shells show; no field that states the side is \
             known",
        ));
        notes.extend(SldprtLossCode::DesignOffsetSideAssumed.notes_about(
            &self.offset_sides,
            "the offset is taken along the normals of its faces, or against them where the object \
             states a reversal; the normal that this flag refers to is not established (DI-126)",
        ));
        notes.extend(SldprtLossCode::DesignSurfaceWordsAssumed.notes_about(
            &self.surface_words,
            "the closing words of a surface feature are read as its solid, its merge, its closed \
             gap or the kind of its ruled lines, the flag of a cut by a surface as the side that \
             it keeps, and the boxes of a trim as the pieces that it keeps, because the features \
             that follow agree with this reading",
        ));
        notes.extend(SldprtLossCode::FeatureSweepOptionsRetained.notes_about(
            &self.sweep_options,
            "the guide curves, the path alignment and the cap settings of the sweep remain in \
             native records",
        ));
        notes.extend(SldprtLossCode::DesignBodyRetentionAssumed.notes_about(
            &self.body_deletions,
            "the body deletion stores no compact mode field, and no other field that states \
             whether it deletes or keeps its selected bodies is known; it is taken to delete \
             them",
        ));
        notes.extend(SldprtLossCode::FeatureSweepOptionsRetained.notes_about(
            &self.sweep_walls,
            "the sweep options that state a thin wall were not read and remain in native records",
        ));
        notes.extend(SldprtLossCode::DesignSweepLawAssumed.notes_about(
            &self.sweep_laws,
            "the options of the sweep refer to no curve but the path and do not have the form that \
             holds a twist, and no other field that states the law of the section is known; the \
             section is taken to follow the path without a twist, as in each sweep whose solid \
             shows its law",
        ));
        notes.extend(SldprtLossCode::FeatureSweepMergeAssumed.notes_about(
            &self.sweep_merges,
            "the sweep of a generated circle joins the bodies, though no record states that it \
             merges",
        ));
        notes.extend(SldprtLossCode::DesignDraftPullSenseAssumed.notes_about(
            &self.draft_pulls,
            "the draft states the plane that gives its pull and no sense that the decoder reads. \
             Assumed: the pull runs along the normal of the plane",
        ));
        notes.extend(SldprtLossCode::DesignDraftSideNative.notes_about(
            &self.draft_edges,
            "the draft takes the faces beside its parting edges; the word of each edge, which can \
             state the side, is a native option",
        ));
        notes.extend(
            SldprtLossCode::FeatureDraftAddressedRolesAssumed.notes_about(
                &self.draft_roles,
                "the draft stores addressed face-reference wrappers, whose fields do not tell a \
             neutral-plane draft from a step or parting-line draft; the first wrapper is read as \
             the neutral plane and the rest as the drafted faces",
            ),
        );
        notes.extend(SldprtLossCode::FeatureChamferDistanceOrderAssumed.notes_about(
            &self.chamfer_orders,
            "the dimension names of the chamfer give no order of its two distances, so the record \
             order gives the first and the second distance",
        ));
        notes.extend(SldprtLossCode::FeatureChamferReferenceAssumed.notes_about(
            &self.chamfer_flags,
            "the chamfer takes its reference face by the flag byte before its edge, which no \
             stored point of its dimension confirms",
        ));
        notes.extend(SldprtLossCode::FeatureChamferReferenceAssumed.notes_about(
            &self.chamfer_references,
            "the chamfer of several edges states the reference face of one edge; every other edge \
             is taken to have its reference face on the same side of the selected or shared face",
        ));
        notes.extend(SldprtLossCode::FeatureChamferRecordEdgesAssumed.notes_about(
            &self.chamfer_record_edges,
            "the chamfer holds one edge vector outside its mark records, which repeats a reference \
             of the records; the edge references of the records are taken as the edges that the \
             chamfer blends, and can name further edges that it does not blend",
        ));
        notes.extend(SldprtLossCode::DesignInContextCopyUnread.notes_about(
            &self.foreign.picked,
            "an operand is an entity of another document of the assembly that the part is edited \
             in; the geometry that the part backs up with the reference is not read and stays in \
             the native stream",
        ));
        notes.extend(SldprtLossCode::DesignSketchSilhouetteUnplaced.notes_about(
            &self.silhouettes,
            "the sketch refers to a silhouette of a face and keeps no copy of its geometry; the \
             pick names the face, and its native name alone keeps the surface parameters that \
             tell which silhouette of the face the reference means",
        ));
        notes.extend(SldprtLossCode::DesignInContextConfigurationAssumed.notes_about(
            &self.foreign.configured,
            "an operand is an entity of another document of the assembly that the part is edited \
             in; the configuration that the reference names is taken as that of the assembly",
        ));
        notes.extend(SldprtLossCode::DesignOperandNative.notes_about(
            &self.native,
            "the feature picks an operand that the decoder does not resolve, by its native name \
             alone",
        ));
        for (feature, operand) in &self.unread {
            let code = match *operand {
                EXTRUDE_PROFILE => SldprtLossCode::DesignExtrudeProfileUnresolved,
                PATTERN_SEEDS => SldprtLossCode::DesignPatternSeedsUnread,
                PATTERN_AXIS => SldprtLossCode::DesignPatternAxisUnread,
                PATTERN_COUNT => SldprtLossCode::DesignPatternCountUnread,
                PATTERN_ANGLE => SldprtLossCode::DesignPatternAngleUnread,
                PATTERN_SPACING => SldprtLossCode::DesignPatternSpacingNative,
                _ => continue,
            };
            notes.push(code.note_about(
                feature,
                format_args!("the decoder does not resolve {operand}"),
            ));
        }
        notes.extend(SldprtLossCode::DesignMacroOperandNative.notes_about(
            &self.macros,
            "the macro feature keeps its references, settings and dimensions as native options",
        ));
        notes.extend(SldprtLossCode::DesignPatternLayoutNative.notes_about(
            &self.fill_patterns,
            "the fill pattern keeps its layout, and the seed that a pattern makes itself, as \
             native options",
        ));
        notes.extend(SldprtLossCode::DesignSketchPatternCenterAssumed.notes_about(
            &self.pattern_centers,
            "the circular pattern of a sketch names no center point that stands where its copies \
             turn about. Assumed: it turns about the point of its sketch, or its origin, that \
             stands there",
        ));
        notes.extend(SldprtLossCode::DesignDeformationNative.notes_about(
            &self.deformations,
            "the deform or freeform names the faces that it shapes; the curves, points and control \
             values that state the new shape stay in the native records",
        ));
        notes.extend(SldprtLossCode::DesignGussetShapeNative.notes_about(
            &self.gussets,
            "the gusset keeps the dimensions of its shape as native options",
        ));
        notes.extend(SldprtLossCode::DesignMoldOperandNative.notes_about(
            &self.molds,
            "the mold feature keeps the operands that CADIR has no form for as native options; the \
             loops of a shut-off surface stand in one boundary",
        ));
        notes.extend(SldprtLossCode::DesignWeldBeadNative.notes_about(
            &self.weld_beads,
            "the weld bead keeps its face sets, sizes and side words as native options",
        ));
        notes.extend(SldprtLossCode::DesignMemberLayoutNative.notes_about(
            &self.members,
            "the structural member keeps the placement of the profile, the words of the segments \
             and the trims as native options",
        ));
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
                &crate::resolved_features::stream_votes::StreamVotes::new(
                    context.read.objects.active_slot,
                ),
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
    stored_edges(features, context, out, |record| {
        if record.input_class.as_deref() != Some(EDGE_FLANGE_CLASS) {
            return None;
        }
        context.read.named(record, ExactProfiles::flange_edges)
    })
}

/// The edges that the walked chain of each of `hems` names, for the hems whose edges all have
/// names in the design.
pub(super) fn hem_edges(
    features: &[Feature],
    context: &Context<'_>,
    hems: &[Hem],
    out: &mut Out,
) -> BTreeMap<FeatureId, Vec<Picked>> {
    stored_edges(features, context, out, |record| {
        let hem = hems.iter().find(|hem| hem.feature == record.id)?;
        hem.edges.walked()
    })
}

/// The picks of the edges that `stored` gives for the record of each of `features`, where all of
/// them have names in the design.
fn stored_edges<'e>(
    features: &[Feature],
    context: &Context<'_>,
    out: &mut Out,
    stored: impl Fn(&records::Feature) -> Option<Vec<&'e WalkedEntity>>,
) -> BTreeMap<FeatureId, Vec<Picked>> {
    let geometry_hole_profiles = std::collections::HashMap::new();
    let mut edges = BTreeMap::new();
    for feature in features {
        let Some(record) = context.read.record(feature) else {
            continue;
        };
        let Some(stored) = stored(record) else {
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
