// SPDX-License-Identifier: Apache-2.0
//! The operation of a feature, stated from its record.

mod body;
mod chamfer_witness;
pub(super) mod datum;
mod draft_witness;
mod dressup;
mod extrude;
mod hole;
mod offset_witness;
mod pattern;
mod picks;
pub(super) mod revolve;
mod sizes;
mod sketch_chain;
pub(super) mod source;
mod surface;
mod sweep_witness;
mod swept;
mod thread;

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId, SketchId};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;

use super::break_corner;
use super::profile_check::Difference;
use super::swept::{changes_body, Context};
use super::typed::listed;
use crate::loss::SldprtLossCode;
use crate::records;
pub(super) use swept::{BOOLEAN_FIELD, UNREAD_BOOLEAN};

/// What the operations pick in other documents.
#[derive(Default)]
pub(super) struct Foreign {
    /// The assemblies that the picks run through, by id.
    pub(super) definitions: BTreeMap<ProductDefinitionId, ProductDefinition>,
    /// The feature of each such pick.
    picked: Vec<FeatureId>,
    /// The features of the picks that name a configuration.
    configured: Vec<FeatureId>,
}

/// What the readers of a part's operations state besides the operations.
#[derive(Default)]
pub(super) struct Out {
    datums: datum::Losses,
    extrudes: extrude::Losses,
    revolves: revolve::Losses,
    lofts: swept::LoftLosses,
    /// The sweeps of a generated circle that join the bodies, though no
    /// record states that they merge.
    sweep_merges: Vec<FeatureId>,
    sweep_options: Vec<FeatureId>,
    /// The body splits taken to keep every piece.
    split_pieces: Vec<FeatureId>,
    body_deletions: Vec<FeatureId>,
    /// The sweeps whose path runs against some of its curves.
    sweep_paths: Vec<FeatureId>,
    sweep_laws: Vec<FeatureId>,
    /// The sweeps whose options, which state a thin wall, were not read.
    sweep_walls: Vec<FeatureId>,
    /// The addressed Drafts whose operand roles come from the wrapper order.
    draft_roles: Vec<FeatureId>,
    /// The chamfers whose two distances come from the record order.
    chamfer_orders: Vec<FeatureId>,
    /// The chamfers of several edges whose reference faces follow that of one.
    chamfer_references: Vec<FeatureId>,
    /// The chamfers whose reference face rests on the flag byte of their edge.
    chamfer_flags: Vec<FeatureId>,
    /// The chamfers whose edges are the edge references of their mark
    /// records.
    chamfer_record_edges: Vec<FeatureId>,
    /// Records whose lane disagrees with a history attribute.
    pub(super) configuration_conflicts: std::collections::HashSet<String>,
    /// The kind of each parameter that an operand binds.
    pub(super) bound: Vec<(ParameterId, ValueKind)>,
    /// The parameters a fillet bound as its conic ratio.
    pub(super) conic_ratio: Vec<ParameterId>,
    /// The fillets that name no `D1` among several dimensions.
    fillet_radii: Vec<FeatureId>,
    /// The operands that a feature's record states and the operation does
    /// not.
    unread: Vec<(FeatureId, &'static str)>,
    sketch_pattern_layouts: Vec<(FeatureId, usize)>,
    sketch_pattern_counts: Vec<(FeatureId, usize, Option<usize>)>,
    /// The features that pick what the decoder does not resolve.
    native: Vec<FeatureId>,
    pub(super) foreign: Foreign,
    /// The holes whose start face a face reference of the placement sketch
    /// names, where the decoder cannot measure that face against the
    /// placement.
    unmeasured_hole_starts: Vec<FeatureId>,
    /// The holes whose start face the datum plane that the placement sketch
    /// names supplies.
    datum_hole_starts: Vec<FeatureId>,
    /// The holes whose start face the plane of the placement sketch supplies.
    plane_starts: Vec<FeatureId>,
    /// The holes whose start face the one face of the stored body that holds
    /// every point of a 3D position sketch supplies.
    point_starts: Vec<FeatureId>,
    /// The holes that store body identifiers beside the bodies that they name.
    hole_body_ids: Vec<FeatureId>,
    /// The holes whose bodies the chains of their identifiers give.
    hole_chains: Vec<FeatureId>,
    /// The holes whose own faces in the stored solid pass through some but
    /// not all of their position-sketch points.
    hole_positions: Vec<FeatureId>,
    /// The holes whose own faces pass through every point of their position
    /// sketch that no curve uses, and through no other point.
    free_positions: Vec<FeatureId>,
    /// The patterns whose seeds the hops of their copy faces name.
    face_named_seeds: Vec<FeatureId>,
    /// The linear and mirror patterns whose seeds no copy face names, so the
    /// copy identities name them.
    copied_seeds: Vec<FeatureId>,
    /// The features whose object names their bodies beside the stored
    /// identifiers or paths of bodies.
    named_bodies: Vec<FeatureId>,
    /// The patterns whose copy faces name a producer that no single earlier
    /// history record carries, so the roster omits that entry.
    partly_named_seeds: Vec<FeatureId>,
    /// The circular patterns whose stored copies contradict the axis that
    /// their objects state.
    contradicted_axes: Vec<FeatureId>,
    placed_axes: Vec<FeatureId>,
    unstated_axes: Vec<FeatureId>,
    /// The scales whose center word `0` is read as the centroid.
    centroid_centers: Vec<FeatureId>,
    /// The scales whose center word `1` is read as the model origin.
    origin_centers: Vec<FeatureId>,
    /// The fields whose value no record of their feature stores.
    pub(super) inferred: Vec<(FeatureId, &'static str)>,
    /// The planar surfaces whose boundary the two defining component paths of
    /// their interval supply.
    planar_boundaries: Vec<FeatureId>,
    /// The surface extensions whose method rests on whether they make faces.
    extension_methods: Vec<FeatureId>,
}

impl Out {
    /// The sketches that an extrude or a revolve picks, with the feature and
    /// name of each pick.
    pub(super) fn picked_sketches(&self) -> Vec<(FeatureId, Option<String>, SketchId)> {
        self.extrudes
            .profiles
            .picked
            .iter()
            .chain(self.revolves.profiles.picked.iter())
            .cloned()
            .collect()
    }

    /// The extrudes whose `Sketch` pick's closed regions differ from the
    /// stored profile loops, with their name and how they differ.
    pub(super) fn extrude_profiles_differ(
        &self,
    ) -> Vec<(FeatureId, Option<String>, Vec<Difference>)> {
        self.extrudes.profiles.differs.clone()
    }

    pub(super) fn notes(&self) -> Vec<LossNote> {
        let mut notes = self.datums.notes();
        for (feature, points, instances) in &self.sketch_pattern_counts {
            let instances =
                instances.map_or_else(|| "unread".to_owned(), |count| count.to_string());
            notes.push(SldprtLossCode::DesignOperandUnread.note(format!(
                "{feature}: the skipped instances of a sketch-driven pattern are unread; \
                 stored sketch points: {points}; stored instances including seed: {instances}"
            )));
        }
        for (feature, at) in &self.sketch_pattern_layouts {
            notes.push(SldprtLossCode::FeatureArchiveLayoutAssumed.note(format!(
                "{feature}: moSketchPattern_c at +{at}: assume the declared profile component \
                 and closing reference position define the point layout; the reference selection \
                 method stays unread"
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
                 body back to the one that made it, and that one names the body"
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
                    listed(
                        self.fillet_radii
                            .iter()
                            .map(|feature| feature.as_str().to_owned())
                    )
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
        if !self.extension_methods.is_empty() {
            notes.push(SldprtLossCode::DesignExtensionMethodAssumed.note(format!(
                "{} surface extensions store no method that the decoder reads: {}. Assumed: one \
                 that makes no face of its own continues the surface of each edge, and one that \
                 does runs on tangent to it.",
                self.extension_methods.len(),
                listed(self.extension_methods.iter().map(|id| id.as_str().to_owned())),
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
        if !self.centroid_centers.is_empty() {
            let features = self.centroid_centers.iter();
            notes.push(SldprtLossCode::DesignScaleCenterAssumed.note(format!(
                "{} scales store center word 0, which is read as the centroid of the scaled \
                 bodies; the reading is assumed until stored parts settle it (EV-249): {}",
                self.centroid_centers.len(),
                listed(features.map(|feature| feature.as_str().to_owned()))
            )));
        }
        if !self.origin_centers.is_empty() {
            let features = self.origin_centers.iter();
            notes.push(SldprtLossCode::DesignScaleCenterAssumed.note(format!(
                "{} scales store center word 1, which is read as the model origin; the reading \
                 is assumed until stored parts settle it (EV-249): {}",
                self.origin_centers.len(),
                listed(features.map(|feature| feature.as_str().to_owned()))
            )));
        }
        if !self.split_pieces.is_empty() {
            let features = self.split_pieces.iter();
            notes.push(SldprtLossCode::DesignSplitPiecesAssumed.note(format!(
                "no field that states whether a body split consumes a piece is known; {} body \
                 splits are taken to keep every piece: {}",
                self.split_pieces.len(),
                listed(features.map(|feature| feature.as_str().to_owned()))
            )));
        }
        if !self.sweep_paths.is_empty() {
            let features = self.sweep_paths.iter();
            notes.push(
                SldprtLossCode::FeatureSweepPathOrientationAssumed.note(format!(
                "{} sweeps read a path of a sketch whose curves do not all run one way, or close; the \
                 path runs the way of most of them, and a closed path starts at its first curve: {}",
                self.sweep_paths.len(),
                listed(features.map(|feature| feature.as_str().to_owned()))
            )),
            );
        }
        if !self.sweep_options.is_empty() {
            notes.push(SldprtLossCode::FeatureSweepOptionsRetained.note(format!(
                "Sweep guide curves, path alignment and cap settings remain in native records: {}",
                listed(self.sweep_options.iter().map(|feature| feature.as_str().to_owned()))
            )));
        }
        if !self.body_deletions.is_empty() {
            let features = self.body_deletions.iter();
            notes.push(SldprtLossCode::DesignBodyRetentionAssumed.note(format!(
                "{} body deletions store no compact mode field, and no other field that states \
                 whether they delete or keep their selected bodies is known; they are taken to \
                 delete them: {}",
                self.body_deletions.len(),
                listed(features.map(|feature| feature.as_str().to_owned()))
            )));
        }
        if !self.sweep_walls.is_empty() {
            notes.push(SldprtLossCode::FeatureSweepOptionsRetained.note(format!(
                "Sweep options that state a thin wall were not read and remain in native records: {}",
                listed(self.sweep_walls.iter().map(|feature| feature.as_str().to_owned()))
            )));
        }
        if !self.sweep_laws.is_empty() {
            let features = self.sweep_laws.iter();
            notes.push(SldprtLossCode::DesignSweepLawAssumed.note(format!(
                "the options of {} sweeps refer to no curve but the path, and no field that states \
                 the law of the section is known; the section is taken to follow the path without a twist, as in each \
                 sweep whose solid shows its law: {}",
                self.sweep_laws.len(),
                listed(features.map(|feature| feature.as_str().to_owned()))
            )));
        }
        if !self.sweep_merges.is_empty() {
            let features = self.sweep_merges.iter();
            notes.push(SldprtLossCode::FeatureSweepMergeAssumed.note(format!(
                "{} sweeps of a generated circle join the bodies, though no record states that \
                 they merge: {}",
                self.sweep_merges.len(),
                listed(features.map(|feature| feature.as_str().to_owned()))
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
                listed(features.map(|feature| feature.as_str().to_owned()))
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
                    listed(features.map(|feature| feature.as_str().to_owned()))
                )),
            );
        }
        if !self.chamfer_flags.is_empty() {
            let features = self.chamfer_flags.iter();
            notes.push(SldprtLossCode::FeatureChamferReferenceAssumed.note(format!(
                "{} chamfers take their reference face by the flag byte before their edge, \
                 which no stored point of their dimension confirms: {}",
                self.chamfer_flags.len(),
                listed(features.map(|feature| feature.as_str().to_owned()))
            )));
        }
        if !self.chamfer_references.is_empty() {
            let features = self.chamfer_references.iter();
            notes.push(SldprtLossCode::FeatureChamferReferenceAssumed.note(format!(
                "{} chamfers of several edges state the reference face of one edge; every other \
                 edge is taken to have its reference face on the same side of the selected or \
                 shared face: {}",
                self.chamfer_references.len(),
                listed(features.map(|feature| feature.as_str().to_owned()))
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
                    listed(features.map(|feature| feature.as_str().to_owned()))
                )),
            );
        }
        let mut foreign = |code: SldprtLossCode, features: &[FeatureId], what: &str| {
            if !features.is_empty() {
                notes.push(code.note(format!(
                    "{} operands are entities of another document of the assembly that the part \
                     is edited in; {what}: {}",
                    features.len(),
                    listed(features.iter().map(|feature| feature.as_str().to_owned()))
                )));
            }
        };
        foreign(
            SldprtLossCode::DesignInContextCopyUnread,
            &self.foreign.picked,
            "the geometry that the part backs up with the reference stays in the native stream",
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
                listed(features.map(|feature| feature.as_str().to_owned()))
            )));
        }
        let profiles = self
            .unread
            .iter()
            .filter(|(_, operand)| *operand == "the profile of an extrude")
            .map(|(feature, _)| feature.as_str().to_owned())
            .collect::<Vec<_>>();
        if !profiles.is_empty() {
            notes.push(SldprtLossCode::DesignExtrudeProfileUnresolved.note(format!(
                "extrudes without a resolved profile sketch or region selection: {}",
                listed(profiles.into_iter())
            )));
        }
        let mut operands = Vec::<(&str, Vec<&FeatureId>)>::new();
        for (feature, operand) in &self.unread {
            match operands.iter_mut().find(|(known, _)| known == operand) {
                Some((_, features)) => features.push(feature),
                None => operands.push((operand, vec![feature])),
            }
        }
        for (operand, features) in &operands {
            let code = match *operand {
                "the seeds of a pattern" => SldprtLossCode::DesignPatternSeedsUnread,
                "the axis of a circular pattern" => SldprtLossCode::DesignPatternAxisUnread,
                "the count of a pattern" => SldprtLossCode::DesignPatternCountUnread,
                "the angle of a circular pattern" => SldprtLossCode::DesignPatternAngleUnread,
                "the spacing interpretation of a circular pattern" => {
                    SldprtLossCode::DesignPatternSpacingNative
                }
                _ => continue,
            };
            notes.push(code.note(format!(
                "{operand}: {}",
                listed(features.iter().map(|feature| feature.as_str().to_owned()))
            )));
        }
        notes.extend(operand_note(&self.unread));
        notes
    }

    /// The operands that no record states, by feature.
    pub(super) fn unread_operands(&self) -> Vec<(FeatureId, &'static str)> {
        self.unread.clone()
    }
}

/// Whether the class of `record` adds the material that its solid sweeps.
pub(super) fn adds_material(record: &records::Feature) -> bool {
    matches!(
        record.input_class.as_deref(),
        Some("moRevolution_c" | "moRevolutionThin_c" | "moSweep_c" | "moBlend_c" | "moNetBlend_c")
    )
}

/// The note of the operands `unread` that the operations do not state, by operand.
pub(super) fn operand_note(unread: &[(FeatureId, &'static str)]) -> Option<LossNote> {
    let mut operands = Vec::<(&str, Vec<&FeatureId>)>::new();
    for (feature, operand) in unread {
        match operands.iter_mut().find(|(known, _)| known == operand) {
            Some((_, features)) => features.push(feature),
            None => operands.push((operand, vec![feature])),
        }
    }
    let operands = operands
        .iter()
        .map(|(operand, features)| {
            let features = features.iter().map(|feature| feature.as_str().to_owned());
            format!("{operand}: {}", listed(features))
        })
        .collect::<Vec<_>>();
    (!operands.is_empty()).then(|| {
        SldprtLossCode::DesignOperandUnread.note(format!(
            "operands of features that the decoder does not read: {}",
            operands.join("; ")
        ))
    })
}

/// A feature, its record, and what its operands are read from.
pub(super) struct Reader<'a> {
    feature: &'a Feature,
    record: &'a records::Feature,
    context: &'a Context<'a>,
    geometry_hole_profiles: &'a std::collections::HashMap<String, &'a records::Feature>,
    /// Whether an earlier unsuppressed member makes or changes a body.
    body: bool,
    out: &'a mut Out,
}

impl Reader<'_> {
    /// State that the record holds `operand`, which the operation does not
    /// state.
    fn unread(&mut self, operand: &'static str) {
        let unread = (self.feature.id.clone(), operand);
        if self.out.unread.last() != Some(&unread) {
            self.out.unread.push(unread);
        }
    }

    /// State that a fillet names no `D1` among several dimensions, so the one
    /// dimension that is not the conic ratio supplies the radius.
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

    /// State that the operation's field at `path` holds what no record of the
    /// feature stores.
    fn inferred(&mut self, path: &'static str) {
        self.out.inferred.push((self.feature.id.clone(), path));
    }
}

/// State the operation of each `Unresolved` feature whose record a reader
/// reads, and mark the feature where an operand stays unread.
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
    for feature in features {
        let before = body;
        body |= changes_body(feature, context.read);
        if matches!(
            &feature.definition.operation,
            FeatureOperation::Native { .. }
        ) {
            if let Some(record) = context.read.record(feature) {
                native_parents(context, feature, record);
            }
        }
        let FeatureOperation::Unresolved { family, .. } = feature.definition.operation else {
            continue;
        };
        let Some(record) = context.read.record(feature) else {
            continue;
        };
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
            // A feature without dimensions of its own shows those of its sketch.
            let shown = !record.parameters.is_empty()
                && context.read.children(record).iter().any(|sketch| {
                    let mut own = record.parameters.iter();
                    own.all(|(name, text)| sketch.parameters.get(name) == Some(text))
                });
            let mut names = record.parameters.keys().map(NonBlankString::as_str);
            let free = !shown
                && names.any(|name| {
                    let parameter = context.entries.owned(&feature.id, name);
                    parameter.is_some_and(|parameter| {
                        let mut held = out.bound[bound..].iter().map(|(held, _)| held);
                        !((offset && name == "D1") || held.any(|held| held == parameter))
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
    out
}

/// What the records of the break corners of `features` state.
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

/// Preserve the ordering of features named in an untyped operation's native paths.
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

/// The operation of `family` that the record states; `None` for a sketch,
/// which `sketch::project` states, and for a datum whose record states neither
/// a reference nor a value.
fn read(family: OperationFamily, reader: Reader<'_>) -> Option<FeatureOperation> {
    if let Some(form) = source::SourceForm::of(reader.record) {
        return Some(source::read(form, reader));
    }
    match family {
        OperationFamily::Combine => Some(body::combine(reader)),
        OperationFamily::DeleteBodies => Some(body::delete_bodies(reader)),
        OperationFamily::DeleteFaces => Some(body::delete_faces(reader)),
        OperationFamily::Flex => Some(body::flex(reader)),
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
            if reader.record.input_class.as_deref() == Some("moSweepThread_c") =>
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

    #[test]
    fn unresolved_extrude_profile_has_a_specific_loss() {
        let mut out = Out::default();
        out.unread.push((
            "sldprt:model:feature#1:1"
                .to_owned()
                .try_into()
                .expect("feature identity"),
            "the profile of an extrude",
        ));
        let notes = out.notes();
        assert!(notes
            .iter()
            .any(|note| { note.code == SldprtLossCode::DesignExtrudeProfileUnresolved.kind() }));
        assert!(notes
            .iter()
            .any(|note| { note.code == SldprtLossCode::DesignOperandUnread.kind() }));
    }
}
