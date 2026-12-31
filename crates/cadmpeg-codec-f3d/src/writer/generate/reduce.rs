// SPDX-License-Identifier: Apache-2.0
//! Content the source-less generator cannot encode (§3.4, "Content the target
//! cannot hold"). An item with an exact F3D form is converted to it; any other
//! is dropped or degraded with a loss naming it, and the rest of the document
//! is written.
//!
//! [`Reduction::prepare`] removes the families the generator never writes
//! before the first attempt. A face on a carrier F3D has no form for is
//! omitted there, and its body is written open without it; a body with no
//! writable face is left to the body fallback. An attempt that still fails
//! names the stage that failed, and [`Reduction::degrade`] takes the next
//! fallback for that stage. A failure that names the native records it
//! concerns drops those records alone (W1). Otherwise the fallbacks are
//! the native Design records, then every native record (W1), then the bodies
//! that cannot be written alone, then every body. An empty design is the last
//! form; only a failure to write that is returned. A failure of the design
//! scope's records or of the ASM history of its timeline items drops the
//! records it names and each record that needs them, then the next part of
//! the design scope's form, then the design scope.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::index::records::TopologyRecords;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::codec::write::{
    leave_out, output_empty, partial_topology_omitted, record_invalid, sorted_unique_ids,
    MissingStateForm, NativeDisposition, NativeDispositions,
};
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::edge_range::closure;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CurveId, EdgeId, Identity, IdentityKeyTail, LoopId, PcurveId, PointId, ShellId,
    VertexId,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::queries::body_reach::BodyIndex;
use cadmpeg_ir::queries::carrier_use::reach_bodies;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::schema::EntityKind;
use cadmpeg_ir::string_values::{string_values, strings_in};
use cadmpeg_ir::topology::shell_components::{Join, ShellArenas};
use cadmpeg_ir::topology::{
    BodyKind, Color, EdgeCarrier, EdgeEnds, FaceLoops, LoopBoundary, Point, ShellMember, Vertex,
};
use cadmpeg_ir::units::binding_allowance;
use cadmpeg_lower::curve_fits::{with_fitted_curves, FittedCurves};
use cadmpeg_lower::edge_ranges::{unstated_edge_ranges, vertex_positions};
use cadmpeg_lower::solved_form_pcurves::{redrawn_pcurves, undrawn_message};
use cadmpeg_lower::subset_lowering::{lower_subset_curves, SubsetLowering};
use serde_json::Value;

use crate::design_v11::configurations::rebase::rebased_features;
use crate::loss::named_records::NamedRecords;
use crate::loss::F3dLossCode;

use super::design::{Culprit, RecordFailure};
use super::native_geometry::{
    cacheless_curve_form, native_procedural_curve, native_procedural_surface, Carriers,
};
use super::presentation::deterministic_guid;

const BREP_ARENAS: &[&str] = &[
    "body_native_keys",
    "body_visibilities",
    "creation_timestamps",
    "edge_continuities",
    "edge_ownerships",
    "face_native_keys",
    "face_sidedness",
    "persistent_design_links",
    "persistent_subentity_tags",
    "sketch_curve_links",
    "tolerant_coedge_parameters",
    "tolerant_edge_tails",
    "tolerant_vertex_tails",
    "transform_hints",
    "vertex_ownerships",
    "wire_topologies",
];

const NEUTRAL_DESIGN_ARENAS: &[&str] = &[
    "design_body_bindings",
    "design_body_members",
    "design_types",
];

const NEUTRAL_SCOPE_ARENAS: &[&str] = &["design_feature_timelines", "design_parameters"];

const DESIGN_ARENAS_WITHOUT_FORM: &[&str] = &[
    "derived_references",
    "design_body_bindings",
    "design_body_bounds",
    "design_body_recipe_operands",
    "design_body_reference_tails",
    "design_canvas_images",
    "design_component_naming_spaces",
    "design_component_occurrences",
    "design_component_paths",
    "design_construction_operand_groups",
    "design_construction_operand_identities",
    "design_decal_images",
    "design_derived_contexts",
    "design_edge_identity_operands",
    "design_edge_operands",
    "design_edge_treatment_vertex_operands",
    "design_entity_selection_operands",
    "design_extrude_selection_groups",
    "design_extrude_selection_members",
    "design_face_operands",
    "design_feature_timelines",
    "design_fillet_radius_groups",
    "design_hidden_occurrences",
    "design_inline_meshes",
    "design_intent_failures",
    "design_joint_motions",
    "design_loft_legacy_body_carriers",
    "design_material_assignments",
    "design_mesh_features",
    "design_new_components",
    "design_placement_constructions",
    "design_profile_curve_selections",
    "design_sheet_metal_settings",
    "design_surface_trim_operations",
    "design_timeline_groups",
    "sketch_derivations",
    "sketch_geometry_groups",
    "sketch_surfaces",
    "xref_designs",
    "xref_references",
];

const SCOPE_ARENAS: &[&str] = &[
    "design_dimension_annotation_frames",
    "design_dimension_locus_groups",
    "design_dimension_locus_pairs",
    "design_dimension_null_locus_pairs",
    "design_dimension_presentation_frames",
    "design_dimension_recipe_records",
    "design_face_source_groups",
    "design_parameter_companions",
    "design_parameter_owners",
    "design_parameter_scopes",
    "design_sketch_placements",
];

const UNWRITTEN_ARENAS: &[&str] = &[
    "act_component_links",
    "act_entities",
    "act_guids",
    "act_registry_channels",
    "act_table_references",
    "cam_operations",
    "cam_setups",
    "cam_tools",
    "cam_setup_definitions",
    "cam_operation_definitions",
    "cam_tool_definitions",
    "cam_parameters",
    "cam_tool_documents",
    "mesh_surface_sentinels",
];

const SKETCH_RECORD_ARENAS: &[&str] = &[
    "design_record_headers",
    "sketch_curve_identities",
    "sketch_points",
    "sketch_relations",
    "sketch_texts",
];

/// The keys by which written records name the dropped records (W1).
#[derive(Clone, Default)]
pub(super) struct DroppedRecords {
    pub(super) sketch_records: BTreeSet<u32>,
    pub(super) curve_identities: BTreeSet<(u64, u64)>,
    pub(super) texts: BTreeSet<u32>,
    pub(super) body_entities: BTreeSet<u64>,
}

impl DroppedRecords {
    fn insert(&mut self, arena: &str, record: &cadmpeg_ir::NativeRecord) {
        let field = |name: &str| record.field(name).as_ref().and_then(Value::as_u64);
        let index = || field("record_index").and_then(|index| u32::try_from(index).ok());
        if SKETCH_RECORD_ARENAS.contains(&arena) {
            self.sketch_records.extend(index());
        }
        match arena {
            "sketch_curve_identities" => {
                if let (Some(primary), Some(secondary)) =
                    (field("primary_id"), field("secondary_id"))
                {
                    self.curve_identities.insert((primary, secondary));
                }
            }
            "sketch_texts" => self.texts.extend(index()),
            "body_visibilities" => self.body_entities.extend(field("entity_suffix")),
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Brep,
    Design,
    NeutralDesign,
    Terminal,
}

/// Native records an attempt cannot write as they stand, and why. The
/// writer drops them alone (cadir-v11.md §3.4, W1).
#[derive(Debug)]
pub(super) struct Unwritable {
    pub(super) reason: String,
    pub(super) records: BTreeSet<String>,
}

impl Unwritable {
    pub(super) fn of(reason: impl Into<String>, records: BTreeSet<String>) -> Option<Self> {
        (!records.is_empty()).then(|| Self {
            reason: reason.into(),
            records,
        })
    }
}

#[derive(Debug)]
pub(super) struct Failure {
    pub(super) stage: Stage,
    pub(super) error: CodecError,
    pub(super) culprit: Option<Culprit>,
    /// The native records that cause the failure, which the writer drops
    /// alone (W1), where it names them.
    pub(super) native: Option<Box<Unwritable>>,
}

impl Failure {
    pub(super) fn brep(error: CodecError) -> Self {
        Self {
            stage: Stage::Brep,
            error,
            culprit: None,
            native: None,
        }
    }

    pub(super) fn design(error: CodecError) -> Self {
        Self {
            stage: Stage::Design,
            error,
            culprit: None,
            native: None,
        }
    }

    pub(super) fn neutral_design(error: CodecError) -> Self {
        Self {
            stage: Stage::NeutralDesign,
            error,
            culprit: None,
            native: None,
        }
    }

    pub(super) fn history(error: CodecError, cause: Option<FeatureId>) -> Self {
        Self {
            stage: Stage::NeutralDesign,
            error,
            culprit: Some(Culprit::History(cause)),
            native: None,
        }
    }

    pub(super) fn records(failure: RecordFailure) -> Self {
        Self {
            stage: Stage::NeutralDesign,
            error: failure.error,
            culprit: failure.culprit,
            native: None,
        }
    }

    pub(super) fn unwritable(stage: Stage, unwritable: Unwritable) -> Self {
        Self {
            stage,
            error: CodecError::InvalidInput(format!(
                "F3D native records {}: {}",
                unwritable.reason,
                unwritable.records.iter().collect::<NamedRecords>()
            )),
            culprit: None,
            native: Some(Box::new(unwritable)),
        }
    }

    pub(super) fn terminal(error: CodecError) -> Self {
        Self {
            stage: Stage::Terminal,
            error,
            culprit: None,
            native: None,
        }
    }
}

#[derive(Clone)]
enum SketchShapes<'a> {
    Undecided,
    Omitted {
        before: Box<Reduction<'a>>,
        shapes: Vec<(String, String)>,
    },
    Written,
}

#[derive(Clone)]
pub(super) struct Reduction<'a> {
    ir: Cow<'a, CadIr>,
    ctx: &'a DecodeContext<'a>,
    token: NativeToken,
    losses: Vec<LossNote>,
    /// The `f3d` records are written but those a fallback drops (W1).
    native: NativeDispositions,
    design_dropped: bool,
    neutral_dropped: bool,
    trims_lowered: bool,
    /// The keys of the dropped records that other records name: no written
    /// record names them (W1).
    dropped: DroppedRecords,
    missing_states: MissingStateForm,
    fallback: super::design::Fallback,
    opened: BTreeMap<String, Vec<String>>,
    assumed_arcs: Vec<(EdgeId, LossNote)>,
    unheld: Option<Box<Reduction<'a>>>,
    sketch_shapes: SketchShapes<'a>,
    regenerated_parameters: Vec<(String, Option<ParameterId>)>,
}

impl<'a> Reduction<'a> {
    pub(super) fn new(
        ctx: &'a DecodeContext<'a>,
        token: NativeToken,
        ir: &'a CadIr,
        missing_states: MissingStateForm,
    ) -> Self {
        let mut native = NativeDispositions::dropped("which the F3D writer does not write");
        native.namespace("f3d", NativeDisposition::Written);
        Self {
            missing_states,
            ir: Cow::Borrowed(ir),
            ctx,
            token,
            losses: Vec::new(),
            native,
            design_dropped: false,
            neutral_dropped: false,
            trims_lowered: false,
            dropped: DroppedRecords::default(),
            fallback: super::design::Fallback::default(),
            opened: BTreeMap::new(),
            assumed_arcs: Vec::new(),
            unheld: None,
            sketch_shapes: SketchShapes::Undecided,
            regenerated_parameters: Vec::new(),
        }
    }

    pub(super) fn ir(&self) -> &CadIr {
        &self.ir
    }

    pub(super) fn writes_design(&self) -> bool {
        !self.design_dropped && self.ir.native.own(self.token).is_some()
    }

    pub(super) fn writes_neutral_design(&self) -> bool {
        !self.writes_design() && !self.neutral_dropped && self.ir.root_scope().is_some()
    }

    pub(super) fn drops_neutral_design(&self) -> bool {
        self.neutral_dropped
    }

    pub(super) fn fallback(&self) -> &super::design::Fallback {
        &self.fallback
    }

    pub(super) fn dropped(&self) -> &DroppedRecords {
        &self.dropped
    }

    pub(super) fn finish_configurations(&mut self, written: bool) {
        if written {
            return;
        }
        let dropped = self.remove_native_arenas(|arena| arena == "design_configurations");
        self.native.drop_records(
            "f3d",
            "because the written Design form holds no configuration table or rule document",
            dropped,
        );
        let configurations = self
            .ir
            .design
            .configurations
            .iter()
            .map(|configuration| configuration.id.to_string());
        self.losses.extend(named_loss(
            F3dLossCode::WriterConfigurationOmitted,
            "configuration",
            "the written Design form holds no configuration table or rule document",
            configurations,
        ));
    }

    pub(super) fn finish(mut self) -> (Vec<LossNote>, NativeDispositions) {
        self.drop_design_arenas_without_form();
        for (body, faces) in std::mem::take(&mut self.opened) {
            let Some(row) = self
                .ir
                .geometry
                .bodies
                .iter()
                .find(|row| row.id.as_str() == body)
            else {
                continue;
            };
            let kind = match row.kind {
                BodyKind::Solid => "solid",
                BodyKind::Sheet => "sheet",
                BodyKind::Wire => "wire",
                BodyKind::General => "general",
            };
            self.losses.push(F3dLossCode::WriterFaceOmitted.note(format!(
                "body {body} is written as a {kind} body without {} face(s) whose carriers F3D has no form for: {}",
                faces.len(),
                faces.iter().collect::<NamedRecords>()
            )));
        }
        let written = self
            .ir
            .geometry
            .edges
            .iter()
            .map(|edge| &edge.id)
            .collect::<HashSet<_>>();
        self.losses.extend(
            std::mem::take(&mut self.assumed_arcs)
                .into_iter()
                .filter(|(edge, _)| written.contains(edge))
                .map(|(_, note)| note),
        );
        let geometry = &self.ir.geometry;
        if geometry.faces.is_empty()
            && !geometry.shells.iter().any(|shell| {
                shell.wire_edges().next().is_some() || shell.free_vertices().next().is_some()
            })
        {
            self.losses.push(output_empty(
                "the F3D design is written with no body: the document holds no geometry the writer can encode",
            ));
        }
        let geometry = &self.ir.geometry;
        if geometry.bodies.is_empty()
            && geometry.regions.is_empty()
            && geometry.shells.is_empty()
            && geometry.faces.is_empty()
        {
            let unwritten = geometry_records_by_arena(geometry);
            if !unwritten.is_empty() {
                self.losses.push(F3dLossCode::WriterGeometryOmitted.note(format!(
                    "the design holds no body, region, shell or face, so its B-rep stream is the ASM header alone and these geometry records were not written: {}",
                    unwritten.join("; ")
                )));
            }
        } else {
            self.losses.extend(unranged_open_edges(geometry));
        }
        (self.losses, self.native)
    }

    pub(super) fn prepare(&mut self) -> Result<(), CodecError> {
        self.omit_partial_bodies()?;
        self.omit_stored_sketch_shapes()?;
        self.drop_unwritten_native();
        self.drop_past_tags();
        self.drop_rolled_back_native_design();
        self.write_sketches_beside_empty_native();
        self.drop_native_design_beside_neutral_timeline()?;
        self.drop_unwritable_asm_histories();
        if !self.writes_design() && !self.writes_neutral_design() {
            let dropped = self.remove_native_arenas(|arena| arena == "design_configurations");
            self.native.drop_records(
                "f3d",
                "because the written Design form holds no configuration table or rule document",
                dropped,
            );
        }
        self.drop_unwritten_arenas();
        self.strip_carrier_metadata();
        self.place_carriers();
        self.complete_vertex_free_edges()?;
        self.drop_pole_loops();
        self.write_point_edges_curveless();
        if !self.trims_lowered {
            self.state_edge_ranges()?;
            self.lower_trims();
        }
        self.write_attributes_in_their_native_form();
        self.fit_edge_curves()?;
        self.reduce_procedural_carriers()?;
        self.fit_cacheless_curves();
        self.open_shells_over_unwritable_carriers()?;
        self.write_pcurves()?;
        self.allocate_appearance_guids();
        self.drop_unwritable_appearances();
        self.separate_shared_appearance_guids();
        self.restore_sketch_shapes()
    }

    pub(super) fn degrade(
        &mut self,
        failure: Failure,
        writes_alone: impl Fn(&CadIr, Stage) -> bool,
    ) -> Result<(), CodecError> {
        let Failure {
            stage,
            error,
            culprit,
            native,
        } = failure;
        if error.is_fatal() {
            return Err(error);
        }
        if native.is_some_and(|unwritable| self.drop_unwritable(&unwritable)) {
            return self.prepare();
        }
        let reason = error.to_string();
        let progressed = match stage {
            Stage::Terminal => false,
            Stage::NeutralDesign => {
                let named = match culprit {
                    Some(culprit) => self.drop_records(&reason, &culprit)?,
                    None => false,
                };
                named || self.drop_design_part(&reason)? || self.drop_neutral_design(&reason)
            }
            Stage::Brep => {
                self.drop_unwritable_bodies(&reason, Stage::Brep, &writes_alone)?
                    || self.drop_native_design(&reason)
                    || self.drop_native(&reason)
                    || self.drop_every_body(&reason)?
            }
            Stage::Design => {
                self.drop_native_design(&reason)
                    || self.drop_native(&reason)
                    || self.drop_unwritable_bodies(&reason, Stage::Design, &writes_alone)?
                    || self.drop_every_body(&reason)?
            }
        };
        if !progressed {
            return Err(error);
        }
        self.prepare()
    }

    fn drop_unwritten_native(&mut self) {
        let Some(namespace) = self.ir.native.own(self.token) else {
            return;
        };
        if !UNWRITTEN_ARENAS.iter().any(|arena| {
            namespace
                .arenas()
                .get(*arena)
                .is_some_and(|rows| !rows.is_empty())
        }) {
            return;
        }
        for (cam, reason) in [
            (true, "that require retained CAM documents"),
            (
                false,
                "that the source-less generator has no form for (ACT records and mesh-surface sentinels need the retained MetaStream registry and ASM record)",
            ),
        ] {
            let dropped = self.remove_native_arenas(|arena| {
                UNWRITTEN_ARENAS.contains(&arena) && arena.starts_with("cam_") == cam
            });
            self.native.drop_records("f3d", reason, dropped);
        }
    }

    fn drop_past_tags(&mut self) {
        let is_past = |record: &cadmpeg_ir::NativeRecord| {
            cadmpeg_f3d_native::records::sketch_links::is_past_tag_id(record.id())
        };
        let holds_one = self
            .ir
            .native
            .own(self.token)
            .and_then(|namespace| namespace.arenas().get("persistent_subentity_tags"))
            .is_some_and(|tags| tags.iter().any(is_past));
        if holds_one {
            let dropped = self.remove_native_records(is_past);
            self.native.drop_records(
                "f3d",
                "that tag a face or an edge of a body outside the current model",
                dropped,
            );
        }
    }

    fn drop_unwritten_arenas(&mut self) {
        let ir = &self.ir;
        if ir.geometry.subds.is_empty()
            && ir.model.assets.is_empty()
            && ir.model.tessellations.is_empty()
        {
            return;
        }
        let ir = self.ir.to_mut();
        // A cage's body is not written without its cage (§5.6).
        let cage_bodies = cadmpeg_ir::codec::write::remove_cage_bodies(ir);
        let subds = std::mem::take(&mut ir.geometry.subds);
        let assets = std::mem::take(&mut ir.model.assets);
        let tessellations = std::mem::take(&mut ir.model.tessellations);
        self.losses.extend(
            named_loss(
                F3dLossCode::WriterSubdOmitted,
                "subdivision surface",
                "the source-less F3D generator has no T-spline form",
                subds.iter().map(|row| row.id.to_string()),
            )
            .map(|mut loss| {
                loss.message
                    .push_str(&cadmpeg_ir::codec::write::cage_bodies_clause(&cage_bodies));
                loss
            }),
        );
        self.losses.extend(named_loss(
            F3dLossCode::WriterAssetOmitted,
            "document asset",
            "the source-less F3D generator writes no asset",
            assets.iter().map(|row| row.id.to_string()),
        ));
        self.losses.extend(named_loss(
            F3dLossCode::WriterTessellationOmitted,
            "tessellation",
            "the display mesh is not written: Fusion tessellates the B-rep it reads",
            tessellations.iter().map(|row| row.id.to_string()),
        ));
    }

    fn strip_carrier_metadata(&mut self) {
        let geometry = &self.ir.geometry;
        let tolerant = if geometry
            .coedges
            .iter()
            .any(|coedge| coedge.use_curve.is_some())
        {
            self.tolerant_use_curve_coedges()
        } else {
            HashSet::new()
        };
        let associations = geometry
            .surfaces
            .iter()
            .filter(|row| row.source_object.is_some())
            .map(|row| row.id.to_string())
            .chain(
                geometry
                    .curves
                    .iter()
                    .filter(|row| row.source_object.is_some())
                    .map(|row| row.id.to_string()),
            )
            .collect::<Vec<_>>();
        let tolerances = geometry
            .faces
            .iter()
            .filter(|face| face.tolerance.is_some())
            .map(|face| face.id.to_string())
            .chain(
                geometry
                    .coedges
                    .iter()
                    .filter(|coedge| {
                        coedge.use_curve.is_some() && !tolerant.contains(coedge.id.as_str())
                    })
                    .map(|coedge| coedge.id.to_string()),
            )
            .collect::<BTreeSet<_>>();
        if associations.is_empty() && tolerances.is_empty() {
            return;
        }
        clear_carrier_metadata(&mut self.ir.to_mut().geometry, |coedge| {
            !tolerances.contains(coedge)
        });
        self.losses.extend(named_loss(
            F3dLossCode::WriterSourceAssociationOmitted,
            "carrier source-object association",
            "the F3D B-rep stream has no field for it",
            associations,
        ));
        self.losses.extend(named_loss(
            F3dLossCode::WriterGeometryOmitted,
            "face tolerance or coedge use curve",
            "the source-less F3D generator writes neither without its native tolerant record; the target uses the model tolerance",
            tolerances,
        ));
    }

    fn place_carriers(&mut self) {
        let geometry = &self.ir.geometry;
        let surfaces = geometry
            .surfaces
            .iter()
            .enumerate()
            .filter_map(|(at, row)| match row.geometry.solved()?.flattened()? {
                Cow::Owned(written) => Some((at, written)),
                Cow::Borrowed(_) => None,
            })
            .collect::<Vec<_>>();
        let curves = geometry
            .curves
            .iter()
            .enumerate()
            .filter_map(|(at, row)| match row.geometry.solved()?.flattened()? {
                Cow::Owned(written) => Some((at, written)),
                Cow::Borrowed(_) => None,
            })
            .collect::<Vec<_>>();
        if surfaces.is_empty() && curves.is_empty() {
            return;
        }
        let geometry = &mut self.ir.to_mut().geometry;
        for (at, written) in surfaces {
            match &mut geometry.surfaces[at].geometry {
                SurfaceGeometry::Solved(solved) => *solved = written,
                SurfaceGeometry::Procedural { cache, .. } => *cache = Some(written),
            }
        }
        for (at, written) in curves {
            match &mut geometry.curves[at].geometry {
                CurveGeometry::Solved(solved) => *solved = written,
                CurveGeometry::Procedural { cache, .. } => *cache = Some(written),
            }
        }
    }

    fn tolerant_use_curve_coedges(&self) -> HashSet<String> {
        let Some(native) = self.ir.native.own(self.token).and_then(|namespace| {
            cadmpeg_f3d_native::native::F3dNative::load_inner(self.ctx, namespace).ok()
        }) else {
            return HashSet::new();
        };
        native
            .tolerant_coedge_parameters
            .iter()
            .filter(|parameters| {
                matches!(
                    parameters.extension,
                    cadmpeg_asm::brep::records::TolerantCoedgeExtension::EmbeddedCurve {
                        target: None,
                        ..
                    }
                )
            })
            .map(|parameters| parameters.coedge.as_str().to_owned())
            .collect()
    }

    fn write_attributes_in_their_native_form(&mut self) {
        let geometry = &self.ir.geometry;
        let translucent = |color: &Option<Color>| color.is_some_and(|color| color.a() != 1.0);
        let empty = |name: &Option<String>| name.as_deref() == Some("");
        if !geometry
            .bodies
            .iter()
            .any(|body| translucent(&body.color) || empty(&body.name))
            && !geometry
                .faces
                .iter()
                .any(|face| translucent(&face.color) || empty(&face.name))
        {
            return;
        }
        let opaque = |color: &mut Option<Color>| -> bool {
            let Some(current) = *color else { return false };
            if current.a() == 1.0 {
                return false;
            }
            *color = Color::new(current.r(), current.g(), current.b(), 1.0);
            true
        };
        let mut made_opaque = Vec::new();
        let geometry = &mut self.ir.to_mut().geometry;
        for body in &mut geometry.bodies {
            if empty(&body.name) {
                body.name = None;
            }
            if opaque(&mut body.color) {
                made_opaque.push(body.id.to_string());
            }
        }
        for face in &mut geometry.faces {
            if empty(&face.name) {
                face.name = None;
            }
            if opaque(&mut face.color) {
                made_opaque.push(face.id.to_string());
            }
        }
        self.losses.extend(named_loss(
            F3dLossCode::WriterAppearanceOmitted,
            "direct colour transparency",
            "the F3D colour attribute holds opaque RGB; the colour is written opaque",
            made_opaque,
        ));
    }

    /// A closed edge on a point carrier with no stated range collapses to its
    /// vertex. ASM stores a collapsed edge with a null curve reference
    /// (asm.md §6.3, `degenerate_curve`), so such an edge whose vertex lies at
    /// the point within the coincidence allowance is written curveless.
    fn write_point_edges_curveless(&mut self) {
        let linear = self.ir.tolerances.linear;
        let geometry = &self.ir.geometry;
        let vertices = vertex_positions(geometry);
        let points = geometry
            .curves
            .iter()
            .filter_map(|curve| Some((curve.id.as_str(), curve.geometry.solved()?.single_point()?)))
            .collect::<HashMap<_, _>>();
        let collapsed = geometry
            .edges
            .iter()
            .enumerate()
            .filter(|(_, edge)| {
                let (Some(curve), Some(ends), None) =
                    (edge.curve(), edge.ends.as_ref(), edge.param_range())
                else {
                    return false;
                };
                let (Some(point), Some((position, tolerance))) = (
                    points.get(curve.as_str()),
                    vertices.get(ends.start.as_str()),
                ) else {
                    return false;
                };
                ends.start == ends.end
                    && position.distance(*point)
                        <= binding_allowance(
                            linear,
                            &[
                                edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
                                *tolerance,
                            ],
                        )
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if collapsed.is_empty() {
            return;
        }
        let geometry = &mut self.ir.to_mut().geometry;
        for index in collapsed {
            geometry.edges[index].carrier = EdgeCarrier::Free;
        }
    }

    /// An edge that states no parameter range spans its vertices; the
    /// F3D edge record stores the range, so the writer states the vertices'
    /// parameters on the carrier ([`unstated_edge_ranges`], with the coincidence
    /// allowance of f3d.md §2: the edge's, the vertex's own and the cache-fit
    /// tolerances). A raised vertex tolerance is charged
    /// `geometry.vertex-tolerance-widened`, and an edge over one arc of a
    /// curve that passes a vertex twice `writer.edge-range-assumed` if it is
    /// still written at [`Self::finish`]. A line or conic edge ranged between
    /// its vertices' feet charges a loss naming the distance and, because the
    /// output's validation finds the vertex off its curve,
    /// `export:record.invalid` naming the edge (cadir-v11.md §3.4).
    fn state_edge_ranges(&mut self) -> Result<(), CodecError> {
        let named = std::cell::LazyCell::new(|| self.named_edge_uses());
        let Some(plan) = unstated_edge_ranges(
            self.ctx,
            &ModelIndex::new_model_only(&self.ir),
            &self.ir.geometry,
            |_| true,
            |edge| named.contains(&edge.id.to_string()),
        )?
        else {
            return Ok(());
        };
        self.losses
            .extend(plan.widened_texts(" mm").map(|(vertex, text)| {
                F3dLossCode::VertexToleranceWidened.note(format!("vertex {vertex}: {text}"))
            }));
        self.losses
            .extend(plan.off_curve_texts(" mm").map(|(edge, text)| {
                F3dLossCode::WriterGeometryOmitted.note(format!(
                    "edge {edge}: {text}; its range is stated from the vertices' feet on the curve"
                ))
            }));
        self.assumed_arcs
            .extend(plan.assumed_arc_texts().map(|(edge, text)| {
                (
                    edge.clone(),
                    F3dLossCode::WriterEdgeRangeAssumed.note(format!("edge {edge}: {text}")),
                )
            }));
        let invalid = plan
            .off_curve
            .iter()
            .map(|(edge, _)| edge.to_string())
            .collect::<Vec<_>>();
        plan.apply(self.ir.to_mut());
        if !invalid.is_empty() {
            self.losses.push(record_invalid(
                EntityKind::Edge,
                format!(
                    "{} edge(s) are written with a vertex off their curve, ranged between the vertices' feet: {}",
                    invalid.len(),
                    invalid.iter().collect::<NamedRecords>()
                ),
            ));
        }
        Ok(())
    }

    fn named_edge_uses(&self) -> std::collections::HashSet<String> {
        let mut names = std::collections::HashSet::new();
        if let Some(namespace) = self.ir.native.own(self.token) {
            for record in namespace.arenas().values().flatten() {
                if let Ok(fields) = record.fields() {
                    for value in fields.values() {
                        names.extend(strings_in(value));
                    }
                }
            }
        }
        for coedge in &self.ir.geometry.coedges {
            if coedge.use_curve.is_some() || names.contains(&coedge.id.to_string()) {
                names.insert(coedge.edge.to_string());
            }
        }
        names
    }

    /// A body that does not state every region, shell, face, or loop is not
    /// written: F3D's body records hold no partial form (§3.4, Content the
    /// target cannot hold).
    fn omit_partial_bodies(&mut self) -> Result<(), CodecError> {
        let geometry = &self.ir.geometry;
        let lists = geometry.child_lists();
        let (partial, kept): (Vec<_>, Vec<_>) = geometry
            .bodies
            .iter()
            .partition(|body| lists.complete_body_shells(&body.id).is_none());
        if partial.is_empty() {
            return Ok(());
        }
        let losses = partial_topology_omitted("F3D", geometry, "the body is not written");
        let kept = kept
            .into_iter()
            .map(|body| body.id.to_string())
            .collect::<Vec<_>>();
        let kept = kept.iter().map(String::as_str).collect::<BTreeSet<_>>();
        let unreachable = retain_bodies(self.ctx, self.ir.to_mut(), &kept)?;
        self.losses.extend(losses);
        self.charge_removed(
            &unreachable,
            &BTreeSet::new(),
            "their bodies do not state every region, shell, face, or loop",
        );
        Ok(())
    }

    fn omit_stored_sketch_shapes(&mut self) -> Result<(), CodecError> {
        if !matches!(self.sketch_shapes, SketchShapes::Undecided) || !self.writes_neutral_design() {
            return Ok(());
        }
        let shapes = stored_sketch_shapes(&self.ir, &self.fallback);
        if shapes.is_empty() || shapes.len() == self.ir.geometry.bodies.len() {
            return Ok(());
        }
        self.omit_sketch_shapes(shapes)
    }

    /// Leave out the bodies of `shapes`, pairs of a body and its sketch, and
    /// keep the state before for [`Self::restore_sketch_shapes`].
    fn omit_sketch_shapes(&mut self, shapes: Vec<(String, String)>) -> Result<(), CodecError> {
        let omitted = shapes
            .iter()
            .map(|(body, _)| body.clone())
            .collect::<Vec<_>>();
        let omitted_ids = omitted.iter().map(String::as_str).collect::<HashSet<_>>();
        let bodies = self
            .ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.to_string())
            .filter(|body| !omitted_ids.contains(body.as_str()))
            .collect::<Vec<_>>();
        self.sketch_shapes = SketchShapes::Omitted {
            before: Box::new(self.clone()),
            shapes,
        };
        self.retain_reporting_bodies(
            &bodies.iter().map(String::as_str).collect(),
            &omitted,
            "it is the stored shape of a sketch, and the Sketch item holds its curves",
        )
    }

    fn restore_sketch_shapes(&mut self) -> Result<(), CodecError> {
        let SketchShapes::Omitted { shapes, .. } = &self.sketch_shapes else {
            return Ok(());
        };
        let still_omitted = if self.writes_neutral_design() {
            let written = super::design::written_sketch_records(&self.ir, &self.fallback);
            shapes
                .iter()
                .filter(|(_, sketch)| written.contains(sketch.as_str()))
                .cloned()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        if still_omitted.len() == shapes.len() {
            return Ok(());
        }
        if let SketchShapes::Omitted { before, .. } =
            std::mem::replace(&mut self.sketch_shapes, SketchShapes::Written)
        {
            *self = Self {
                sketch_shapes: SketchShapes::Written,
                ..*before
            };
        }
        if !still_omitted.is_empty() {
            self.omit_sketch_shapes(still_omitted)?;
        }
        self.prepare()
    }

    fn drop_pole_loops(&mut self) {
        let geometry = &self.ir.geometry;
        let outer = geometry
            .faces
            .iter()
            .filter_map(|face| match &face.loops {
                FaceLoops::Classified { outer, .. } => Some(outer.as_str()),
                FaceLoops::PartialClassified { outer, .. } => {
                    outer.as_ref().map(cadmpeg_ir::ids::LoopId::as_str)
                }
                FaceLoops::Unspecified { .. } | FaceLoops::PartialUnspecified { .. } => None,
            })
            .collect::<HashSet<_>>();
        let poles = geometry
            .loops
            .iter()
            .filter(|row| {
                matches!(row.boundary, LoopBoundary::Vertex { .. })
                    && !outer.contains(row.id.as_str())
            })
            .map(|row| row.id.clone())
            .collect::<HashSet<_>>();
        if poles.is_empty() {
            return;
        }
        let geometry = &mut self.ir.to_mut().geometry;
        remove_loops(geometry, &poles);
        let used = geometry
            .edges
            .iter()
            .flat_map(|edge| edge.vertices().cloned().collect::<Vec<_>>())
            .chain(
                geometry
                    .shells
                    .iter()
                    .flat_map(|shell| shell.free_vertices().cloned().collect::<Vec<_>>()),
            )
            .chain(geometry.loops.iter().filter_map(|row| match &row.boundary {
                LoopBoundary::Vertex { vertex, .. } => Some(vertex.clone()),
                LoopBoundary::Ring(_) => None,
            }))
            .collect::<HashSet<_>>();
        geometry.vertices.retain(|vertex| used.contains(&vertex.id));
        let points = geometry
            .vertices
            .iter()
            .map(|vertex| vertex.point.clone())
            .collect::<HashSet<_>>();
        geometry.points.retain(|point| points.contains(&point.id));
        self.losses.extend(named_loss(
            F3dLossCode::WriterGeometryOmitted,
            "pole loop",
            "ASM states a surface singularity by its surface and stores no vertex loop for it",
            poles.iter().map(ToString::to_string),
        ));
    }

    /// A vertex-free edge (§5.6) is written in the exact form F3D stores, one
    /// vertex at its closed curve's start. An edge whose curve does not close
    /// there is omitted with a loss, with the loop it alone bounds.
    fn complete_vertex_free_edges(&mut self) -> Result<(), CodecError> {
        let geometry = &self.ir.geometry;
        if geometry.edges.iter().all(|edge| edge.ends.is_some()) {
            return Ok(());
        }
        let linear = self.ir.tolerances.linear;
        let records = TopologyRecords::new(geometry);
        let mut starts = Vec::new();
        let mut omitted = Vec::new();
        for (index, edge) in geometry.edges.iter().enumerate() {
            if edge.ends.is_some() {
                continue;
            }
            let fit = edge
                .curve()
                .and_then(|curve| records.curves(curve.as_str()))
                .and_then(|curve| curve.geometry.procedural_construction())
                .and_then(|construction| {
                    records
                        .procedural_curves(construction.as_str())?
                        .cache_fit_tolerance()
                });
            let allowance = binding_allowance(
                linear,
                &[
                    edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
                    fit.map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
                ],
            );
            let start =
                closed_curve_start(edge, &records, allowance, self.ctx)?.and_then(|position| {
                    let point = PointId::mint(format!("{}/start-point", edge.id))
                        .map_err(|error| error.to_string())?;
                    let vertex = VertexId::mint(format!("{}/start-vertex", edge.id))
                        .map_err(|error| error.to_string())?;
                    Ok((point, vertex, position))
                });
            match start {
                Ok(start) => starts.push((index, start)),
                Err(reason) => omitted.push((edge.id.clone(), reason)),
            }
        }
        let geometry = &mut self.ir.to_mut().geometry;
        for (index, (point, vertex, position)) in starts {
            geometry
                .points
                .push(Point::new(point.clone(), position, None));
            let edge = &mut geometry.edges[index];
            geometry.vertices.push(Vertex {
                tolerance: edge.tolerance,
                ..Vertex::new(vertex.clone(), point)
            });
            edge.ends = Some(EdgeEnds::new(vertex.clone(), vertex));
        }
        for (edge, reason) in omitted {
            if omit_vertex_free_edge(geometry, &edge) {
                self.losses.push(F3dLossCode::WriterGeometryOmitted.note(format!(
                    "edge {edge} has no vertex and was omitted with the loop it alone bounds: {reason}"
                )));
            }
        }
        Ok(())
    }

    fn lower_trims(&mut self) {
        self.trims_lowered = true;
        let SubsetLowering { ir, unlowered } = lower_subset_curves(&self.ir, |_| true);
        if let Cow::Owned(lowered) = ir {
            self.ir = Cow::Owned(lowered);
        }
        if unlowered.is_empty() {
            return;
        }
        let geometry = &mut self.ir.to_mut().geometry;
        let curve_positions = geometry
            .curves
            .iter()
            .enumerate()
            .map(|(index, curve)| (curve.id.clone(), index))
            .collect::<HashMap<_, _>>();
        let mut constructions = HashSet::new();
        let mut messages = Vec::new();
        for subset in unlowered {
            let Some(&position) = curve_positions.get(&subset.curve) else {
                continue;
            };
            let curve = &mut geometry.curves[position];
            let Some(solved) = curve.geometry.solved_cache().cloned() else {
                continue;
            };
            curve.geometry = CurveGeometry::Solved(solved);
            constructions.insert(subset.construction.clone());
            messages.push(format!(
                "procedural construction {} was reduced to the solved geometry of carrier {}: {}",
                subset.construction, subset.curve, subset.error
            ));
        }
        if !constructions.is_empty() {
            geometry
                .procedural_curves
                .retain(|row| !constructions.contains(&row.id));
            self.charge_procedural_reduced(messages);
        }
    }

    fn charge_procedural_reduced(&mut self, messages: impl IntoIterator<Item = String>) {
        self.losses.extend(
            messages
                .into_iter()
                .map(|message| F3dLossCode::WriterProceduralReduced.note(message)),
        );
    }

    fn fit_edge_curves(&mut self) -> Result<(), CodecError> {
        let named = std::cell::LazyCell::new(|| self.named_edge_uses());
        let FittedCurves {
            ir,
            curves,
            assumptions,
        } = with_fitted_curves(
            self.ctx,
            Cow::Borrowed(&self.ir),
            |definition| cacheless_curve_form(definition).is_none(),
            |edge| named.contains(&edge.id.to_string()),
        )?;
        if let Cow::Owned(ir) = ir {
            self.ir = Cow::Owned(ir);
        }
        self.losses.extend(
            assumptions
                .into_iter()
                .map(|text| F3dLossCode::WriterEdgeRangeAssumed.note(text)),
        );
        if !curves.is_empty() {
            let fitted: Vec<_> = curves.iter().map(CurveId::as_str).collect();
            self.losses.push(F3dLossCode::WriterEdgeCurvesFitted.note(format!(
                "{} edge curve(s) state only a construction that F3D has no form for, and are written as curves fitted to it within the model tolerance: {}",
                fitted.len(),
                fitted.iter().collect::<NamedRecords>()
            )));
        }
        Ok(())
    }

    fn reduce_procedural_carriers(&mut self) -> Result<(), CodecError> {
        loop {
            let reductions = procedural_reductions(&self.ir);
            if reductions.is_empty() {
                return Ok(());
            }
            let mut surfaces = HashSet::new();
            let mut curves = HashSet::new();
            for reduction in &reductions {
                match &reduction.carrier {
                    Carrier::Surface(id) => {
                        surfaces.insert(id.clone());
                    }
                    Carrier::Curve(id) => {
                        curves.insert(id.clone());
                    }
                    Carrier::None => {}
                }
            }
            let constructions = reductions
                .iter()
                .map(|reduction| reduction.construction.as_str())
                .collect::<HashSet<_>>();
            let redrawn = redrawn_pcurves(
                EvaluationAdmission::Write(self.ctx),
                &self.ir,
                |surface, _| surfaces.contains(surface.id.as_str()),
            )?;
            let ir = self.ir.to_mut();
            let undrawn = redrawn.apply(ir);
            self.losses.extend(
                undrawn_message("F3D", &undrawn)
                    .map(|message| F3dLossCode::WriterPcurveOmitted.note(message)),
            );
            let geometry = &mut ir.geometry;
            for surface in &mut geometry.surfaces {
                if surfaces.contains(surface.id.as_str()) {
                    if let Some(solved) = surface.geometry.solved_cache().cloned() {
                        surface.geometry = SurfaceGeometry::Solved(solved);
                    }
                }
            }
            for curve in &mut geometry.curves {
                if curves.contains(curve.id.as_str()) {
                    if let Some(solved) = curve.geometry.solved_cache().cloned() {
                        curve.geometry = CurveGeometry::Solved(solved);
                    }
                }
            }
            geometry
                .procedural_surfaces
                .retain(|row| !constructions.contains(row.id.as_str()));
            geometry
                .procedural_curves
                .retain(|row| !constructions.contains(row.id.as_str()));
            let messages = reductions
                .into_iter()
                .map(|reduction| match &reduction.carrier {
                    Carrier::None => format!(
                        "procedural construction {} was not written: {}",
                        reduction.construction, reduction.reason
                    ),
                    Carrier::Surface(id) | Carrier::Curve(id) => format!(
                        "procedural construction {} was reduced to the solved geometry of carrier {id}: {}",
                        reduction.construction, reduction.reason
                    ),
                })
                .collect::<Vec<_>>();
            self.charge_procedural_reduced(messages);
        }
    }

    fn fit_cacheless_curves(&mut self) {
        let model = Carriers::new(&self.ir.geometry);
        let ranges = super::smbh::edge_curve_ranges(&self.ir.geometry);
        let candidates = self
            .ir
            .geometry
            .curves
            .iter()
            .filter(|curve| {
                matches!(
                    curve.geometry,
                    CurveGeometry::Procedural { cache: None, .. }
                ) && matches!(
                    super::smbh::curve_has_no_form(&model, curve, ranges.get(&curve.id).copied()),
                    Ok(true)
                )
            })
            .map(|curve| curve.id.clone())
            .collect::<Vec<_>>();
        if candidates.is_empty() {
            return;
        }
        let mut approx = cadmpeg_ir::eval::approximation::Approximator::new(&self.ir, self.ctx);
        let mut fitted = Vec::new();
        for id in candidates {
            if let Some(solved) = approx
                .exact_intersection(id.as_str())
                .or_else(|| approx.curve(id.as_str()))
            {
                fitted.push((id, solved));
            }
        }
        if fitted.is_empty() {
            return;
        }
        let geometry = &mut self.ir.to_mut().geometry;
        let curve_positions = geometry
            .curves
            .iter()
            .enumerate()
            .map(|(index, curve)| (curve.id.clone(), index))
            .collect::<HashMap<_, _>>();
        let mut constructions = HashSet::new();
        let mut messages = Vec::new();
        for (curve_id, solved) in fitted {
            let Some(&position) = curve_positions.get(&curve_id) else {
                continue;
            };
            let CurveGeometry::Procedural { construction, .. } =
                &geometry.curves[position].geometry
            else {
                continue;
            };
            let construction_id = construction.clone();
            geometry.curves[position].geometry = CurveGeometry::Solved(solved);
            constructions.insert(construction_id.clone());
            messages.push(format!(
                "cacheless procedural curve {curve_id} ({construction_id}) was fitted as a spline carrier"
            ));
        }
        if !constructions.is_empty() {
            geometry
                .procedural_curves
                .retain(|row| !constructions.contains(&row.id));
            self.charge_procedural_reduced(messages);
        }
    }

    fn open_shells_over_unwritable_carriers(&mut self) -> Result<(), CodecError> {
        let unwritable = unwritable_faces(&self.ir);
        if unwritable.is_empty() {
            return Ok(());
        }
        let faces = unwritable
            .values()
            .flatten()
            .map(|(face, _)| face.as_str())
            .collect::<HashSet<_>>();
        let left_out = leave_out(
            &mut self.ir.to_mut().geometry,
            |face| faces.contains(face.id.as_str()),
            |_| false,
        );

        let bodies = self
            .ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.to_string())
            .collect::<Vec<_>>();
        let kept = bodies.iter().map(String::as_str).collect::<BTreeSet<_>>();
        let unreachable = retain_bodies(self.ctx, self.ir.to_mut(), &kept)?;
        let geometry = &mut self.ir.to_mut().geometry;
        split_shells(geometry, &left_out.opened_shells);
        // A whole face closes no body that lost a face.
        let kinds = super::preconditions::derived_body_kinds(geometry, |_| true);
        for (body, kind) in geometry.bodies.iter_mut().zip(kinds) {
            if left_out.opened_bodies.contains(&body.id) {
                body.kind = kind;
            }
        }
        self.charge_removed(
            &unreachable,
            &left_out.ids().map(str::to_owned).collect(),
            "their faces are on carriers F3D has no form for",
        );
        for (body, faces) in unwritable {
            self.opened.entry(body).or_default().extend(
                faces
                    .into_iter()
                    .map(|(face, carrier)| format!("face {face} ({carrier})")),
            );
        }
        Ok(())
    }

    fn write_pcurves(&mut self) -> Result<(), CodecError> {
        if self.ir.geometry.pcurves.is_empty() {
            return Ok(());
        }
        let native = self
            .ir
            .native
            .own(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec))
            .and_then(|namespace| {
                cadmpeg_f3d_native::native::F3dNative::load_inner(self.ctx, namespace).ok()
            });
        self.separate_pcurve_uses(native.as_ref())?;
        self.drop_unwritable_pcurves(native.as_ref())
    }

    /// Gives each use its own copy of a pcurve that two edges cover at different
    /// parameters.
    fn separate_pcurve_uses(
        &mut self,
        native: Option<&cadmpeg_f3d_native::native::F3dNative>,
    ) -> Result<(), CodecError> {
        let shared = super::smbh::pcurves_with_different_uses(&self.ir.geometry, native)?;
        if shared.is_empty() {
            return Ok(());
        }
        let geometry = &mut self.ir.to_mut().geometry;
        let sources = geometry
            .pcurves
            .iter()
            .filter(|pcurve| shared.contains(&pcurve.id))
            .map(|pcurve| (pcurve.id.clone(), pcurve.clone()))
            .collect::<HashMap<_, _>>();
        let mut uses = HashMap::<PcurveId, usize>::new();
        for use_ in geometry
            .coedges
            .iter_mut()
            .flat_map(|coedge| &mut coedge.pcurves)
        {
            let Some(source) = sources.get(&use_.pcurve) else {
                continue;
            };
            let earlier = uses.entry(source.id.clone()).or_default();
            if *earlier > 0 {
                let mut copy = source.clone();
                copy.id = PcurveId::mint(format!("{}/use-{earlier}", source.id))
                    .map_err(CodecError::malformed)?;
                use_.pcurve.clone_from(&copy.id);
                geometry.pcurves.push(copy);
            }
            *earlier = earlier.checked_add(1_usize).ok_or_else(|| {
                CodecError::NotImplemented("pcurve copy count overflows usize".into())
            })?;
        }
        Ok(())
    }

    fn drop_unwritable_pcurves(
        &mut self,
        native: Option<&cadmpeg_f3d_native::native::F3dNative>,
    ) -> Result<(), CodecError> {
        let unwritable = super::smbh::unwritable_pcurves(&self.ir.geometry, native)?;
        if unwritable.is_empty() {
            return Ok(());
        }
        let ids = unwritable
            .iter()
            .map(|(id, _)| id.as_str().to_owned())
            .collect::<HashSet<_>>();
        let geometry = &mut self.ir.to_mut().geometry;
        for coedge in &mut geometry.coedges {
            coedge
                .pcurves
                .retain(|use_| !ids.contains(use_.pcurve.as_str()));
        }
        geometry
            .pcurves
            .retain(|pcurve| !ids.contains(pcurve.id.as_str()));
        let mut by_reason = std::collections::BTreeMap::<String, BTreeSet<String>>::new();
        for (id, error) in unwritable {
            by_reason
                .entry(error.to_string())
                .or_default()
                .insert(id.to_string());
        }
        for (reason, ids) in by_reason {
            self.losses.push(F3dLossCode::WriterPcurveOmitted.note(format!(
                "{} pcurve(s) were omitted with their coedge uses, and Fusion recomputes them ({reason}): {}",
                ids.len(),
                ids.into_iter().collect::<NamedRecords>()
            )));
        }
        Ok(())
    }

    fn allocate_appearance_guids(&mut self) {
        if self
            .ir
            .model
            .appearances
            .iter()
            .all(|appearance| appearance.visual_guid.is_some() || appearance.asset_guid.is_some())
        {
            return;
        }
        let mut allocated = Vec::new();
        for appearance in &mut self.ir.to_mut().model.appearances {
            if appearance.visual_guid.is_none() && appearance.asset_guid.is_none() {
                let guid = deterministic_guid("appearance", appearance.id.as_str());
                appearance.asset_guid = Some(guid.clone());
                if crate::materials::encode_protein(appearance).is_ok() {
                    allocated.push(format!("{} as {guid}", appearance.id));
                }
            }
        }
        if !allocated.is_empty() {
            self.losses.push(F3dLossCode::WriterAppearanceGuidAllocated.note(format!(
                "{} appearance(s) state no asset GUID; each Protein asset is written under a GUID the writer allocates from the appearance id: {}",
                allocated.len(),
                allocated.iter().collect::<NamedRecords>()
            )));
        }
    }

    fn drop_unwritable_appearances(&mut self) {
        let unwritable = self
            .ir
            .model
            .appearances
            .iter()
            .filter_map(|appearance| {
                crate::materials::encode_protein(appearance)
                    .err()
                    .map(|error| (appearance.id.to_string(), error))
            })
            .collect::<Vec<_>>();
        if unwritable.is_empty() {
            return;
        }
        let ids = unwritable
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<HashSet<_>>();
        let appearances = std::mem::take(&mut self.ir.to_mut().model.appearances);
        self.ir.to_mut().model.appearances = appearances
            .into_iter()
            .filter(|appearance| !ids.contains(appearance.id.as_str()))
            .collect();
        for (id, error) in unwritable {
            self.losses.push(
                F3dLossCode::WriterAppearanceOmitted
                    .note(format!("appearance {id} was not written: {error}")),
            );
        }
    }

    fn separate_shared_appearance_guids(&mut self) {
        let mut written = HashMap::<String, Vec<u8>>::new();
        let mut separate = Vec::new();
        for (index, appearance) in self.ir.model.appearances.iter().enumerate() {
            let Some(guid) = appearance
                .visual_guid
                .as_deref()
                .or(appearance.asset_guid.as_deref())
            else {
                continue;
            };
            let Ok(asset) = crate::materials::encode_protein(appearance) else {
                continue;
            };
            match written.get(guid) {
                Some(first) if *first != asset => separate.push(index),
                Some(_) => {}
                None => {
                    written.insert(guid.to_owned(), asset);
                }
            }
        }
        if separate.is_empty() {
            return;
        }
        let appearances = &mut self.ir.to_mut().model.appearances;
        let mut replaced = Vec::new();
        for index in separate {
            let Some(appearance) = appearances.get_mut(index) else {
                continue;
            };
            let guid = deterministic_guid("appearance", appearance.id.as_str());
            let slot = if appearance.visual_guid.is_some() {
                &mut appearance.visual_guid
            } else {
                &mut appearance.asset_guid
            };
            if let Some(stated) = slot.replace(guid.clone()) {
                replaced.push(format!("{} from {stated} to {guid}", appearance.id));
            }
        }
        if !replaced.is_empty() {
            self.losses.push(F3dLossCode::WriterAppearanceGuidAllocated.note(format!(
                "{} appearance(s) state a GUID that an earlier appearance holds for a different asset; each is written under a GUID the writer allocates from its id: {}",
                replaced.len(),
                replaced.iter().collect::<NamedRecords>()
            )));
        }
    }

    /// Write no native Design record from here on. A native Design states
    /// the features of the state it stores; the Design stream written from
    /// the neutral records stores the state of the active row (f3d.md §1.2).
    fn leave_native_design(&mut self) {
        self.design_dropped = true;
        if let Some(rebased) = rebased_features(&self.ir) {
            self.ir = Cow::Owned(rebased);
        }
    }

    fn drop_native_design(&mut self, reason: &str) -> bool {
        self.writes_design()
            && self.drop_design_stream(&format!(
                "of the Design stream, because the source-less generator cannot write them consistently ({reason})"
            ))
    }

    /// Write the design from its neutral records: remove every native record
    /// the B-rep stream is not written from. The records the neutral Design
    /// stream writes again are regenerated (W3), and the others are dropped.
    /// Returns whether it removed one.
    fn drop_design_stream(&mut self, reason: &str) -> bool {
        let regenerated = self.neutral_regenerated_arenas();
        if regenerated.contains(&"design_parameters") {
            let records = self.native_parameter_records();
            self.regenerated_parameters.extend(records);
        }
        let rewritten = self.remove_native_arenas(|arena| regenerated.contains(&arena));
        let configurations = !self.neutral_dropped && self.ir.root_scope().is_some();
        let dropped = self.remove_native_arenas(|arena| {
            !(BREP_ARENAS.contains(&arena) || configurations && arena == "design_configurations")
        });
        let progressed = !dropped.is_empty() || !rewritten.is_empty();
        if progressed {
            self.leave_native_design();
            for arena in regenerated {
                self.native
                    .arena("f3d", arena, NativeDisposition::Regenerated);
            }
        }
        self.native.drop_records("f3d", reason, dropped);
        progressed
    }

    fn native_parameter_records(&self) -> Vec<(String, Option<ParameterId>)> {
        let Some(records) = self
            .ir
            .native
            .own(self.token)
            .and_then(|namespace| namespace.arenas().get("design_parameters"))
        else {
            return Vec::new();
        };
        records
            .iter()
            .map(|record| {
                let parameter = record
                    .field("record_index")
                    .as_ref()
                    .and_then(Value::as_u64)
                    .and_then(|index| u32::try_from(index).ok())
                    .map(|index| {
                        cadmpeg_f3d_native::ids::neutral_parameter_id_of(record.id(), index)
                    });
                (record.id().to_owned(), parameter)
            })
            .collect()
    }

    pub(super) fn declare_regenerated_parameters(
        &mut self,
        restated: Option<&BTreeSet<ParameterId>>,
    ) {
        let mut records = std::mem::take(&mut self.regenerated_parameters);
        if restated.is_some() {
            records.extend(self.native_parameter_records());
        } else if records.is_empty() {
            return;
        }
        self.native
            .arena("f3d", "design_parameters", NativeDisposition::Regenerated);
        let unrestated = records
            .into_iter()
            .filter(|(_, parameter)| {
                !parameter
                    .as_ref()
                    .is_some_and(|parameter| restated.is_some_and(|set| set.contains(parameter)))
            })
            .map(|(id, _)| id)
            .collect::<Vec<_>>();
        self.native.drop_records(
            "f3d",
            "because no written parameter record restates their neutral parameters",
            unrestated,
        );
    }

    fn neutral_regenerated_arenas(&self) -> Vec<&'static str> {
        let mut arenas = NEUTRAL_DESIGN_ARENAS.to_vec();
        if !self.neutral_dropped && self.ir.root_scope().is_some() {
            arenas.extend(NEUTRAL_SCOPE_ARENAS);
        }
        arenas
    }

    fn drop_design_arenas_without_form(&mut self) {
        if !self.writes_design() {
            return;
        }
        for arena in DESIGN_ARENAS_WITHOUT_FORM {
            self.native.drop_arena(
                "f3d",
                arena,
                "because the source-less Design stream has no form for these records",
            );
        }
        for arena in SCOPE_ARENAS {
            self.native.drop_arena(
                "f3d",
                arena,
                "because the source-less Design stream writes no feature scope, and these records are feature scopes or records that a scope, a parameter owner or a parameter companion holds",
            );
        }
    }

    /// Drop every ASM history record where the generator cannot write the
    /// history tail of its one B-rep stream (W1).
    fn drop_unwritable_asm_histories(&mut self) {
        let Some(namespace) = self.ir.native.own(self.token) else {
            return;
        };
        let arena_len = |name: &str| namespace.arenas().get(name).map_or(0, Vec::len);
        let reason = match arena_len("asm_histories") {
            0 => return,
            1 if arena_len("asm_history_records") != 0 => return,
            1 => "of 1 ASM history stream(s) whose bulletin boards and records were not retained (the generator writes a history tail from its records)".to_owned(),
            histories => format!("of {histories} ASM history streams (the generator writes the bodies in one B-rep stream, whose history tail holds one history, and the records do not state which history that stream continues)"),
        };
        let dropped = self.remove_native_arenas(|arena| arena.starts_with("asm_"));
        self.native.drop_records("f3d", &reason, dropped);
    }

    fn drop_unwritable(&mut self, unwritable: &Unwritable) -> bool {
        let dropped = self.remove_native_records(|record| unwritable.records.contains(record.id()));
        let progressed = !dropped.is_empty();
        self.native.drop_records("f3d", &unwritable.reason, dropped);
        progressed
    }

    /// A native design whose timeline is rolled back is written from its
    /// neutral records, which give the features after the marker the form
    /// that `missing_states` selects (cadir-v11.md §3.4, Features without
    /// their state). The generator writes no feature scope from native
    /// records.
    fn drop_rolled_back_native_design(&mut self) {
        if !self.writes_design() {
            return;
        }
        let first = match rolled_back_from(&self.ir) {
            Some(Member::Feature(feature)) => feature.to_string(),
            Some(Member::Container(container)) => container.to_string(),
            None => return,
        };
        let form = match self.missing_states {
            MissingStateForm::GeometryTrue => "geometry-true",
            MissingStateForm::HistoryTrue => "history-true",
        };
        self.drop_design_stream(&format!(
            "of the Design stream, because the generator writes the design's timeline, rolled back before {first}, from its neutral records in the {form} form"
        ));
        self.leave_native_design();
    }

    fn write_sketches_beside_empty_native(&mut self) {
        let empty = self
            .ir
            .native
            .own(self.token)
            .is_some_and(|namespace| namespace.arenas().values().all(Vec::is_empty));
        if self.writes_design()
            && empty
            && self.ir.root_scope().is_some()
            && (!self.ir.design.sketches.is_empty() || !self.ir.design.spatial_sketches.is_empty())
        {
            self.leave_native_design();
        }
    }

    /// Write a timeline from the neutral records (W2). A scope that states
    /// no timeline keeps its native Design records.
    fn drop_native_design_beside_neutral_timeline(&mut self) -> Result<(), CodecError> {
        if !self.writes_design() || !super::design::states_timeline(&self.ir) {
            return Ok(());
        }
        let rebased = rebased_features(&self.ir);
        let ir = rebased.as_ref().unwrap_or(&self.ir);
        let timeline = match super::design::plan(
            ir,
            self.missing_states,
            &self.ctx.policy().limits,
            &self.fallback,
        ) {
            Ok(plan) => plan.is_some_and(|plan| plan.writes_timeline() || plan.writes_features()),
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(_) => false,
        };
        if timeline {
            self.drop_design_stream(
                "of the Design stream, which the generator writes from the design's neutral records because it writes the design's timeline only from them",
            );
        }
        Ok(())
    }

    fn drop_design_part(&mut self, reason: &str) -> Result<bool, CodecError> {
        let dropped = self.writes_neutral_design()
            && self.fallback.drop_next(
                &self.ir,
                self.missing_states,
                &self.ctx.policy().limits,
                reason,
            )?;
        if dropped && self.fallback.drops_items() {
            self.unhold();
        }
        Ok(dropped)
    }

    fn drop_records(&mut self, reason: &str, culprit: &Culprit) -> Result<bool, CodecError> {
        if !self.writes_neutral_design() {
            return Ok(false);
        }
        let earlier = self.fallback.clone();
        if !self.fallback.drop_records(
            &self.ir,
            self.missing_states,
            &self.ctx.policy().limits,
            culprit,
            reason,
        )? {
            return Ok(false);
        }
        if self.fallback.drops_items() {
            self.unhold();
        } else {
            self.hold(&earlier)?;
        }
        Ok(true)
    }

    fn hold(&mut self, earlier: &super::design::Fallback) -> Result<(), CodecError> {
        let Some(scope) = self.ir.root_scope() else {
            return Ok(());
        };
        let definition = scope.definition.clone();
        let Some(held) = super::design::held_state(
            &self.ir,
            scope,
            self.missing_states,
            &self.ctx.policy().limits,
            earlier,
            &self.fallback,
        )?
        else {
            return Ok(());
        };
        if self.unheld.is_none() {
            self.unheld = Some(Box::new(self.clone()));
        }
        let reason = format!(
            "the history-true design writes the state of the items before {} at its timeline marker",
            held.before
        );
        let dropped = self
            .ir
            .geometry
            .bodies
            .iter()
            .filter(|body| !held.state.bodies.contains(&body.id))
            .map(|body| body.id.as_str().to_owned())
            .collect::<Vec<_>>();
        let kept = held
            .state
            .bodies
            .iter()
            .map(|body| body.as_str().to_owned())
            .collect::<Vec<_>>();
        if let Some(scope) = self
            .ir
            .to_mut()
            .design
            .scopes
            .iter_mut()
            .find(|scope| scope.definition == definition)
        {
            scope.current = vec![held.state];
        }
        let kept = kept.iter().map(String::as_str).collect();
        self.retain_reporting_bodies(&kept, &dropped, &reason)
    }

    fn unhold(&mut self) {
        if let Some(unheld) = self.unheld.take() {
            let fallback = std::mem::take(&mut self.fallback);
            *self = *unheld;
            self.fallback = fallback;
        }
    }

    fn drop_neutral_design(&mut self, reason: &str) -> bool {
        if !self.writes_neutral_design() {
            return false;
        }
        self.unhold();
        self.neutral_dropped = true;
        self.losses
            .extend(super::design::dropped_records(&self.ir, reason));
        for arena in NEUTRAL_SCOPE_ARENAS {
            self.native.drop_arena(
                "f3d",
                arena,
                &format!("because the F3D writer writes no design ({reason})"),
            );
        }
        true
    }

    fn drop_native(&mut self, reason: &str) -> bool {
        if self.ir.native.own(self.token).is_none() {
            return false;
        }
        let configurations = !self.neutral_dropped && self.ir.root_scope().is_some();
        if configurations {
            let dropped = self.remove_native_arenas(|arena| arena != "design_configurations");
            if dropped.is_empty() {
                return false;
            }
            self.leave_native_design();
            self.native.drop_records("f3d", &format!("because the source-less generator cannot write the document with them ({reason})"), dropped);
            return true;
        }
        self.leave_native_design();
        let namespace = self
            .ir
            .to_mut()
            .native
            .own_remove(self.token)
            .unwrap_or_default();
        let dropped = namespace
            .arenas()
            .values()
            .flatten()
            .map(|record| record.id().to_owned())
            .collect::<Vec<_>>();
        self.native.drop_records(
            "f3d",
            &format!(
                "because the source-less generator cannot write the document with them ({reason})"
            ),
            dropped,
        );
        true
    }

    fn drop_unwritable_bodies(
        &mut self,
        reason: &str,
        stage: Stage,
        writes_alone: &impl Fn(&CadIr, Stage) -> bool,
    ) -> Result<bool, CodecError> {
        let geometry = &self.ir.geometry;
        let bodies = geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<Vec<_>>();
        if bodies.is_empty() {
            return Ok(false);
        }
        let index = BodyIndex::new(geometry);
        // Bisect: a group that writes clears its bodies; a failing group is
        // halved until each failing body stands alone. Each half is cut from
        // the records of its group, so a small group costs little.
        let mut unwritable = Vec::new();
        let mut pending = vec![(bodies.as_slice(), None::<Rc<CadIr>>)];
        while let Some((group, whole)) = pending.pop() {
            let records = whole.as_deref().map_or(geometry, |whole| &whole.geometry);
            let used = reach_bodies(self.ctx, &index, records, group)?;
            let mut alone = CadIr::empty();
            alone.tolerances = self.ir.tolerances;
            alone.geometry = records.subset(|id| used.contains(id));
            if writes_alone(&alone, stage) {
                continue;
            }
            if let [body] = group {
                unwritable.push(body.to_string());
                continue;
            }
            let whole = Some(Rc::new(alone));
            let mid = group.len().checked_div(2_usize).ok_or_else(|| {
                CodecError::NotImplemented("body split midpoint overflows usize".into())
            })?;
            let (first, second) = group.split_at(mid);
            pending.push((second, whole.clone()));
            pending.push((first, whole));
        }
        if unwritable.is_empty() {
            let kept = bodies.iter().map(BodyId::as_str).collect();
            let removed = self.retain(&kept, reason)?;
            return Ok(!removed.is_empty());
        }
        let unwritable_set = unwritable
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>();
        let kept = bodies
            .iter()
            .map(BodyId::as_str)
            .filter(|body| !unwritable_set.contains(body))
            .collect();
        self.retain_reporting_bodies(&kept, &unwritable, reason)?;
        Ok(true)
    }

    fn drop_every_body(&mut self, reason: &str) -> Result<bool, CodecError> {
        let bodies = self
            .ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.as_str().to_owned())
            .collect::<Vec<_>>();
        let geometry = &self.ir.geometry;
        if bodies.is_empty()
            && geometry.faces.is_empty()
            && geometry.surfaces.is_empty()
            && geometry.curves.is_empty()
            && geometry.points.is_empty()
            && geometry.pcurves.is_empty()
        {
            return Ok(false);
        }
        self.retain_reporting_bodies(&BTreeSet::new(), &bodies, reason)?;
        Ok(true)
    }

    fn retain_reporting_bodies(
        &mut self,
        kept: &BTreeSet<&str>,
        dropped_bodies: &[String],
        reason: &str,
    ) -> Result<(), CodecError> {
        for body in dropped_bodies {
            self.losses
                .push(F3dLossCode::WriterBodyOmitted.note(format!(
                "body {body} was not written, with the topology and geometry only it uses: {reason}"
            )));
        }
        let mut removed = retain_bodies(self.ctx, self.ir.to_mut(), kept)?;
        let omitted = dropped_bodies
            .iter()
            .filter(|body| removed.remove(body.as_str()))
            .cloned()
            .collect();
        self.charge_removed(&removed, &omitted, reason);
        Ok(())
    }

    /// Keep `kept` bodies and what they use; report the geometry no written
    /// body uses, and drop the native records that name a removed entity (W1).
    fn retain(
        &mut self,
        kept: &BTreeSet<&str>,
        reason: &str,
    ) -> Result<BTreeSet<String>, CodecError> {
        let removed = retain_bodies(self.ctx, self.ir.to_mut(), kept)?;
        self.charge_removed(&removed, &BTreeSet::new(), reason);
        Ok(removed)
    }

    /// Report the `unreachable` records no written body uses, and drop the
    /// native records that name them or the `omitted` records (W1).
    fn charge_removed(
        &mut self,
        unreachable: &BTreeSet<String>,
        omitted: &BTreeSet<String>,
        reason: &str,
    ) {
        if !unreachable.is_empty() {
            self.losses.push(F3dLossCode::WriterGeometryOmitted.note(format!(
                "{} topology and geometry record(s) of omitted bodies, or used by no written body, were not written ({reason}): {}",
                unreachable.len(),
                unreachable.iter().collect::<NamedRecords>()
            )));
        }
        let named = unreachable.union(omitted).cloned().collect::<BTreeSet<_>>();
        if named.is_empty() {
            return;
        }
        let dropped = self.remove_native_records_naming(&named);
        self.native.drop_records(
            "f3d",
            "that name topology or geometry the write omits",
            dropped,
        );
    }

    fn remove_native_arenas(&mut self, remove: impl Fn(&str) -> bool) -> Vec<String> {
        let Some(namespace) = self.ir.to_mut().native.own_get_mut(self.token) else {
            return Vec::new();
        };
        let names = namespace
            .arenas()
            .keys()
            .filter(|name| remove(name.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        let mut dropped = Vec::new();
        for name in names {
            if let Some(records) = namespace.arenas_mut().remove(&name) {
                dropped.extend(records.iter().map(|record| record.id().to_owned()));
            }
        }
        dropped
    }

    fn remove_native_records_naming(&mut self, removed: &BTreeSet<String>) -> Vec<String> {
        self.remove_native_records(|record| {
            record.fields().map_or(true, |fields| {
                fields.values().any(|value| mentions(value, removed))
            })
        })
    }

    fn remove_native_records(
        &mut self,
        remove: impl Fn(&cadmpeg_ir::NativeRecord) -> bool,
    ) -> Vec<String> {
        let Some(namespace) = self.ir.to_mut().native.own_get_mut(self.token) else {
            return Vec::new();
        };
        let mut removed = Vec::new();
        for (arena, records) in namespace.arenas_mut() {
            records.retain(|record| {
                if !remove(record) {
                    return true;
                }
                removed.push(record.id().to_owned());
                self.dropped.insert(arena.as_str(), record);
                false
            });
        }
        removed
    }
}

fn closed_curve_start(
    edge: &cadmpeg_ir::topology::Edge,
    records: &TopologyRecords<'_>,
    allowance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Result<FinitePoint3, String>, CodecError> {
    let Some(curve) = edge.curve() else {
        return Ok(Err("it has no curve".into()));
    };
    let Some(solved) = records
        .curves(curve.as_str())
        .and_then(|curve| curve.geometry.solved())
    else {
        return Ok(Err(format!("its curve {curve} has no solved form")));
    };
    let range = match edge.param_range() {
        Some(range) => range.get(),
        None => match solved.closed_traversal_range() {
            Some(range) => range.endpoints(),
            None => return Ok(Err(format!("its curve {curve} has no closed traversal"))),
        },
    };
    let Some((first, gap)) = closure(EvaluationAdmission::Write(ctx), solved, range)? else {
        return Ok(Err(format!(
            "its curve {curve} does not evaluate at its ends"
        )));
    };
    if gap > allowance {
        return Ok(Err(format!(
            "its curve {curve} does not close over the edge"
        )));
    }
    Ok(Ok(first))
}

/// Remove `loops` with their coedges, and the parameter curves that only these
/// use.
fn remove_loops(geometry: &mut Topology, loops: &HashSet<LoopId>) {
    fn pcurves(geometry: &Topology, of: impl Fn(&LoopId) -> bool) -> HashSet<PcurveId> {
        let coedges = (geometry.coedges.iter())
            .filter(|row| of(&row.owner_loop))
            .flat_map(|row| &row.pcurves);
        let poles = (geometry.loops.iter())
            .filter(|row| of(&row.id))
            .filter_map(|row| match &row.boundary {
                LoopBoundary::Vertex { pcurves, .. } => Some(pcurves),
                LoopBoundary::Ring(_) => None,
            });
        (coedges.chain(poles.flatten()))
            .map(|row| row.pcurve.clone())
            .collect()
    }

    let removed = pcurves(geometry, |id| loops.contains(id));
    let kept = pcurves(geometry, |id| !loops.contains(id));
    for face in &mut geometry.faces {
        match &mut face.loops {
            FaceLoops::Unspecified { loops: members }
            | FaceLoops::PartialUnspecified { loops: members } => {
                members.retain(|id| !loops.contains(id));
            }
            FaceLoops::Classified { inner, .. } => inner.retain(|id| !loops.contains(id)),
            FaceLoops::PartialClassified { outer, inner } => {
                inner.retain(|id| !loops.contains(id));
                outer.take_if(|id| loops.contains(id));
            }
        }
    }
    geometry.loops.retain(|row| !loops.contains(&row.id));
    geometry
        .coedges
        .retain(|row| !loops.contains(&row.owner_loop));
    geometry
        .pcurves
        .retain(|row| !removed.contains(&row.id) || kept.contains(&row.id));
}

fn omit_vertex_free_edge(geometry: &mut Topology, edge: &EdgeId) -> bool {
    let coedges = geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.edge == *edge)
        .map(|coedge| (coedge.id.clone(), coedge.owner_loop.clone()))
        .collect::<Vec<_>>();
    let coedge_ids = coedges.iter().map(|(id, _)| id).collect::<HashSet<_>>();
    let loops = coedges
        .iter()
        .map(|(_, owner)| owner)
        .collect::<HashSet<_>>();
    for row in geometry.loops.iter().filter(|row| loops.contains(&row.id)) {
        let LoopBoundary::Ring(ring) = &row.boundary else {
            return false;
        };
        if ring
            .coedges()
            .iter()
            .any(|coedge| !coedge_ids.contains(coedge))
        {
            return false;
        }
        let outer = geometry.faces.iter().any(|face| {
            face.id == row.face
                && matches!(&face.loops, FaceLoops::Classified { outer, .. } if *outer == row.id)
        });
        if outer {
            return false;
        }
    }
    let loops = loops.into_iter().cloned().collect::<HashSet<_>>();
    remove_loops(geometry, &loops);
    for shell in &mut geometry.shells {
        shell
            .members
            .retain(|member| !matches!(member, ShellMember::WireEdge { id } if id == edge));
    }
    geometry.edges.retain(|row| row.id != *edge);
    true
}

fn unwritable_faces(ir: &CadIr) -> BTreeMap<String, Vec<(String, String)>> {
    let geometry = &ir.geometry;
    let model = Carriers::new(geometry);
    let surfaces = geometry
        .surfaces
        .iter()
        .filter(|surface| matches!(super::smbh::surface_has_no_form(&model, surface), Ok(true)))
        .map(|surface| surface.id.as_str())
        .collect::<HashSet<_>>();
    let curve_ranges = super::smbh::edge_curve_ranges(geometry);
    let curves = geometry
        .curves
        .iter()
        .filter(|curve| {
            let range = curve_ranges.get(&curve.id).copied();
            matches!(
                super::smbh::curve_has_no_form(&model, curve, range),
                Ok(true)
            )
        })
        .map(|curve| curve.id.as_str())
        .collect::<HashSet<_>>();
    if surfaces.is_empty() && curves.is_empty() {
        return BTreeMap::new();
    }
    let edge_curves = geometry
        .edges
        .iter()
        .filter_map(|edge| {
            let curve = edge.curve()?.as_str();
            curves.contains(curve).then_some((edge.id.as_str(), curve))
        })
        .collect::<HashMap<_, _>>();
    let records = TopologyRecords::new(geometry);
    let owners = geometry.body_owners();
    let mut written = HashSet::new();
    let mut unwritable = BTreeMap::<String, Vec<(String, String)>>::new();
    for face in &geometry.faces {
        let Some(body) = owners.of_face(face) else {
            continue;
        };
        let carrier = if surfaces.contains(face.surface.as_str()) {
            Some(format!("surface {}", face.surface))
        } else {
            face.loops
                .stated()
                .filter_map(|id| records.loops(id.as_str()))
                .flat_map(cadmpeg_ir::topology::Loop::coedges)
                .filter_map(|coedge| {
                    records
                        .coedges(coedge.as_str())
                        .map(|coedge| coedge.edge.as_str())
                })
                .find_map(|edge| {
                    edge_curves
                        .get(edge)
                        .map(|curve| format!("edge {edge} on curve {curve}"))
                })
        };
        match carrier {
            Some(carrier) => unwritable
                .entry(body.to_string())
                .or_default()
                .push((face.id.to_string(), carrier)),
            None => {
                written.insert(body.as_str());
            }
        }
    }
    unwritable.retain(|body, _| written.contains(body.as_str()));
    unwritable
}

fn stored_sketch_shapes(ir: &CadIr, fallback: &super::design::Fallback) -> Vec<(String, String)> {
    let Some(scope) = ir.root_scope() else {
        return Vec::new();
    };
    let geometry = &ir.geometry;
    let wires = geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Wire && scope.unproduced.contains(&body.id))
        .map(|body| &body.id)
        .collect::<Vec<_>>();
    if wires.is_empty() {
        return Vec::new();
    }
    let sketches = super::design::written_sketch_records(ir, fallback);
    let sources = geometry
        .curves
        .iter()
        .filter_map(|curve| {
            let source = curve.source_object.as_ref()?;
            source
                .instance_path
                .is_empty()
                .then_some((&curve.id, source.object_id.as_str()))
        })
        .collect::<HashMap<_, _>>();
    let sources = geometry
        .edges
        .iter()
        .filter_map(|edge| Some((&edge.id, *sources.get(edge.curve()?)?)))
        .collect::<HashMap<_, _>>();
    let owners = geometry.body_owners();
    let mut read = HashMap::<_, BTreeSet<Option<&str>>>::new();
    for shell in &geometry.shells {
        if let Some(body) = owners.of_shell(&shell.id) {
            read.entry(body)
                .or_default()
                .extend(shell.wire_edges().map(|edge| sources.get(edge).copied()));
        }
    }
    wires
        .into_iter()
        .filter_map(|body| {
            let mut sources = read.get(body)?.iter();
            let source = (*sources.next()?)?;
            (sources.next().is_none() && sketches.contains(source))
                .then(|| (body.to_string(), source.to_owned()))
        })
        .collect()
}

fn split_shells(geometry: &mut Topology, shells: &BTreeSet<ShellId>) {
    let mut used = geometry
        .shells
        .iter()
        .map(|shell| shell.id.clone())
        .collect::<HashSet<_>>();
    ShellArenas {
        faces: &mut geometry.faces,
        loops: &geometry.loops,
        coedges: &geometry.coedges,
        edges: &geometry.edges,
        shells: &mut geometry.shells,
        regions: &mut geometry.regions,
    }
    .split_shells(
        Join::EdgeOrVertex,
        |shell| shells.contains(&shell.id),
        |shell, mut ordinal, _| {
            let mut extra = String::new();
            loop {
                let id = ShellId::from(Identity::from(shell).with_key_tail(
                    &IdentityKeyTail::percent_encode(&format!("/component-{ordinal}{extra}")),
                ));
                if used.insert(id.clone()) {
                    break id;
                }
                match ordinal.checked_add(1_usize) {
                    Some(next) => ordinal = next,
                    None => {
                        extra.push_str("-next");
                        ordinal = 0_usize;
                    }
                }
            }
        },
    );
}

fn mentions(value: &Value, removed: &BTreeSet<String>) -> bool {
    let mut found = false;
    let read = string_values(value, &mut |text| found |= removed.contains(text));
    found || read.is_err()
}

pub(super) fn named_loss<I: IntoIterator<Item = String>>(
    code: F3dLossCode,
    family: &str,
    reason: &str,
    ids: I,
) -> Option<LossNote> {
    let ids = sorted_unique_ids(ids)?;
    Some(code.note(format!(
        "{} {family} record(s) were not written, because {reason}: {}",
        ids.len(),
        ids.join(", ")
    )))
}

enum Carrier {
    Surface(String),
    Curve(String),
    None,
}

struct ProceduralReduction {
    construction: String,
    carrier: Carrier,
    reason: String,
}

fn procedural_reductions(ir: &CadIr) -> Vec<ProceduralReduction> {
    let geometry = &ir.geometry;
    let model = Carriers::new(geometry);
    let mut reductions = Vec::new();
    let mut scratch = Vec::new();
    let mut surface_carriers = HashMap::<&str, Vec<&cadmpeg_ir::geometry::Surface>>::new();
    for surface in &geometry.surfaces {
        if let Some(construction) = surface.geometry.procedural_construction() {
            surface_carriers
                .entry(construction.as_str())
                .or_default()
                .push(surface);
        }
    }
    for procedural in &geometry.procedural_surfaces {
        let carriers = surface_carriers
            .get(procedural.id.as_str())
            .map_or(&[][..], Vec::as_slice);
        let Some((surface, rest)) = carriers.split_first() else {
            reductions.push(ProceduralReduction {
                construction: procedural.id.to_string(),
                carrier: Carrier::None,
                reason: "no surface carries it".into(),
            });
            continue;
        };
        if !rest.is_empty() {
            for extra in rest
                .iter()
                .filter(|extra| extra.geometry.solved_cache().is_some())
            {
                reductions.push(ProceduralReduction {
                    construction: procedural.id.to_string(),
                    carrier: Carrier::Surface(extra.id.to_string()),
                    reason: "more than one surface carries it".into(),
                });
            }
            continue;
        }
        scratch.clear();
        let reason = match surface.geometry.solved_cache() {
            Some(SolvedSurfaceGeometry::Nurbs(_)) => {
                native_procedural_surface(&mut scratch, &model, surface)
                    .err()
                    .map(|error| error.to_string())
            }
            Some(
                SolvedSurfaceGeometry::Plane(_)
                | SolvedSurfaceGeometry::Cylinder(_)
                | SolvedSurfaceGeometry::Cone(_)
                | SolvedSurfaceGeometry::Sphere(_)
                | SolvedSurfaceGeometry::Torus(_),
            ) => Some("F3D retains no construction on an analytic carrier".into()),
            _ => None,
        };
        if let Some(reason) = reason {
            reductions.push(ProceduralReduction {
                construction: procedural.id.to_string(),
                carrier: Carrier::Surface(surface.id.to_string()),
                reason,
            });
        }
    }
    let mut curve_carriers = HashMap::<&str, Vec<&cadmpeg_ir::geometry::Curve>>::new();
    for curve in &geometry.curves {
        if let Some(construction) = curve.geometry.procedural_construction() {
            curve_carriers
                .entry(construction.as_str())
                .or_default()
                .push(curve);
        }
    }
    for procedural in &geometry.procedural_curves {
        let carriers = curve_carriers
            .get(procedural.id.as_str())
            .map_or(&[][..], Vec::as_slice);
        let Some((curve, rest)) = carriers.split_first() else {
            reductions.push(ProceduralReduction {
                construction: procedural.id.to_string(),
                carrier: Carrier::None,
                reason: "no curve carries it".into(),
            });
            continue;
        };
        if !rest.is_empty() {
            for extra in rest
                .iter()
                .filter(|extra| extra.geometry.solved_cache().is_some())
            {
                reductions.push(ProceduralReduction {
                    construction: procedural.id.to_string(),
                    carrier: Carrier::Curve(extra.id.to_string()),
                    reason: "more than one curve carries it".into(),
                });
            }
            continue;
        }
        scratch.clear();
        let reason = match curve.geometry.solved_cache() {
            Some(SolvedCurveGeometry::Nurbs(_)) => {
                native_procedural_curve(&mut scratch, &model, curve, false)
                    .err()
                    .map(|error| error.to_string())
            }
            Some(_) => Some("F3D retains no construction on an analytic carrier".into()),
            None => None,
        };
        if let Some(reason) = reason {
            reductions.push(ProceduralReduction {
                construction: procedural.id.to_string(),
                carrier: Carrier::Curve(curve.id.to_string()),
                reason,
            });
        }
    }
    reductions
}

macro_rules! for_each_geometry_arena {
    ($apply:ident) => {
        $apply!(
            bodies,
            regions,
            shells,
            faces,
            loops,
            coedges,
            edges,
            vertices,
            points,
            surfaces,
            curves,
            pcurves,
            procedural_surfaces,
            procedural_curves
        )
    };
}

pub(super) fn geometry_records_by_arena(geometry: &Topology) -> Vec<String> {
    let mut arenas = Vec::new();
    macro_rules! list {
        ($($field:ident),*) => {$(
            if !geometry.$field.is_empty() {
                arenas.push(format!(
                    "{} {}: {}",
                    geometry.$field.len(),
                    stringify!($field),
                    geometry
                        .$field
                        .iter()
                        .map(|row| row.id.as_str())
                        .collect::<NamedRecords>()
                ));
            }
        )*};
    }
    for_each_geometry_arena!(list);
    arenas
}

pub(super) fn geometry_records_outside(geometry: &Topology, kept: &Topology) -> Vec<String> {
    let mut arenas = Vec::new();
    macro_rules! list {
        ($($field:ident),*) => {$(
            let mut by_id = std::collections::HashMap::new();
            for row in &kept.$field {
                by_id.entry(row.id.as_str()).or_insert_with(Vec::new).push(row);
            }
            let outside = geometry
                .$field
                .iter()
                .filter(|row| by_id.get(row.id.as_str()).is_none_or(|rows| !rows.contains(row)))
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>();
            if !outside.is_empty() {
                arenas.push(format!(
                    "{} {}: {}",
                    outside.len(),
                    stringify!($field),
                    outside.iter().collect::<NamedRecords>()
                ));
            }
        )*};
    }
    for_each_geometry_arena!(list);
    arenas
}

fn unranged_open_edges(geometry: &Topology) -> Option<LossNote> {
    let edges = geometry
        .edges
        .iter()
        .filter(|edge| {
            edge.param_range().is_none()
                && edge.curve().is_some()
                && edge
                    .ends
                    .as_ref()
                    .is_some_and(|ends| ends.start != ends.end)
        })
        .map(|edge| edge.id.as_str())
        .collect::<Vec<_>>();
    if edges.is_empty() {
        return None;
    }
    Some(record_invalid(
        EntityKind::Edge,
        format!(
            "{} open edge(s) are written with the parameter range [0, 1]: the writer finds no range on the curve from the start vertex to the end vertex: {}",
            edges.len(),
            edges.iter().collect::<NamedRecords>()
        ),
    ))
}

fn clear_carrier_metadata(geometry: &mut Topology, keeps_use_curve: impl Fn(&str) -> bool) {
    for surface in &mut geometry.surfaces {
        surface.source_object = None;
    }
    for curve in &mut geometry.curves {
        curve.source_object = None;
    }
    for face in &mut geometry.faces {
        face.tolerance = None;
    }
    for coedge in &mut geometry.coedges {
        if !keeps_use_curve(coedge.id.as_str()) {
            coedge.use_curve = None;
        }
    }
}

pub(super) fn without_native_carrier_metadata(target: &CadIr) -> Cow<'_, CadIr> {
    let geometry = &target.geometry;
    let carries = geometry
        .surfaces
        .iter()
        .any(|row| row.source_object.is_some())
        || geometry
            .curves
            .iter()
            .any(|row| row.source_object.is_some())
        || geometry.faces.iter().any(|face| face.tolerance.is_some())
        || geometry
            .coedges
            .iter()
            .any(|coedge| coedge.use_curve.is_some());
    if !carries {
        return Cow::Borrowed(target);
    }
    let mut target = target.clone();
    clear_carrier_metadata(&mut target.geometry, |_| false);
    Cow::Owned(target)
}

fn retain_bodies(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    kept: &BTreeSet<&str>,
) -> Result<BTreeSet<String>, CodecError> {
    let geometry = &ir.geometry;
    let bodies = geometry.bodies.iter().map(|body| &body.id);
    let used = reach_bodies(
        ctx,
        &BodyIndex::new(geometry),
        geometry,
        bodies.filter(|body| kept.contains(body.as_str())),
    )?;
    let mut removed = BTreeSet::new();
    macro_rules! remove {
        ($($field:ident),*) => {$(
            for row in &geometry.$field {
                if !used.contains(row.id.as_str()) {
                    removed.insert(row.id.as_str().to_owned());
                }
            }
        )*};
    }
    for_each_geometry_arena!(remove);
    if !removed.is_empty() {
        ir.geometry.cut_to(|id| !removed.contains(id));
    }
    Ok(removed)
}

fn rolled_back_from(ir: &CadIr) -> Option<&Member> {
    ir.design
        .containers
        .iter()
        .find_map(|container| match container {
            Container::Ordered {
                members,
                rollback: Some(Rollback::Before(before)),
                ..
            } if members.contains(before) => Some(before),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::{BREP_ARENAS, DESIGN_ARENAS_WITHOUT_FORM, SCOPE_ARENAS, UNWRITTEN_ARENAS};

    const DESIGN_ARENAS: &[&str] = &[
        "asm_bulletin_boards",
        "asm_delta_states",
        "asm_entity_changes",
        "asm_face_boundaries",
        "asm_histories",
        "asm_history_records",
        "construction_recipes",
        "design_body_members",
        "design_configurations",
        "design_entity_headers",
        "design_parameters",
        "design_record_headers",
        "design_types",
        "lost_edge_references",
        "persistent_references",
        "sketch_curve_identities",
        "sketch_points",
        "sketch_relations",
        "sketch_texts",
    ];

    #[test]
    fn each_native_arena_has_one_disposition() {
        for arena in cadmpeg_f3d_native::native::F3D_ARENA_NAMES {
            let lists = [
                SCOPE_ARENAS,
                BREP_ARENAS,
                DESIGN_ARENAS,
                DESIGN_ARENAS_WITHOUT_FORM,
                UNWRITTEN_ARENAS,
                &["display_poses"],
            ]
            .iter()
            .filter(|list| list.contains(arena))
            .count();
            assert_eq!(lists, 1, "{arena}");
        }
    }

    #[test]
    fn restore_sketch_shapes_restores_only_unwritten_sketch_wires() {
        use super::{Reduction, SketchShapes};
        use cadmpeg_ir::codec::write::MissingStateForm;
        use cadmpeg_ir::design::construction::{
            Construction, ConstructionInput, FrameValue, InputReference, InputRole, Relation,
            Subject,
        };
        use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
        use cadmpeg_ir::design::evaluation::EvaluationStatus;
        use cadmpeg_ir::design::feature::FeatureOperation;
        use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchId};
        use cadmpeg_ir::design::ops::sketch::{Sketch, SketchPlane, SketchSolve};
        use cadmpeg_ir::design::refs::Member;
        use cadmpeg_ir::design::scope::DesignScope;
        use cadmpeg_ir::design::selection::{
            Anchor, Members, PickTarget, Picked, Picks, PrincipalEntity, Selection,
        };
        use cadmpeg_ir::ids::{BodyId, Identity, ProductDefinitionId};
        use cadmpeg_ir::math::{Point3, Vector3};
        use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
        use cadmpeg_ir::topology::{Body, BodyKind};

        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture");
        let wire_a = BodyId::mint("test:brep:body#wire-a").unwrap();
        let wire_b = BodyId::mint("test:brep:body#wire-b").unwrap();
        ir.geometry
            .bodies
            .push(Body::new(wire_a.clone(), BodyKind::Wire));
        ir.geometry
            .bodies
            .push(Body::new(wire_b.clone(), BodyKind::Wire));

        let def_id = ProductDefinitionId::mint("test:design:def#0").unwrap();
        let timeline_id = ContainerId::mint("test:design:container#timeline").unwrap();
        let frame = FrameValue {
            origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            x_axis: UnitVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap(),
            y_axis: UnitVector3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
            z_axis: UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        };
        let xy_input = ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(Selection::new(
                Anchor::Input,
                Picks::Named(
                    Members::new(vec![Picked::new(PickTarget::Principal {
                        entity: PrincipalEntity::XyPlane,
                        container: None,
                    })])
                    .expect("one pick"),
                ),
            ))),
            ..ConstructionInput::new()
        };
        let make_sketch = |name: &str, placed_feature: bool| {
            let fid = FeatureId::mint(format!("test:design:feature#{name}")).unwrap();
            let sid = SketchId::mint(format!("test:design:sketch#{name}")).unwrap();
            let mut feat = cadmpeg_test_support::design::bare_feature(
                fid.clone(),
                FeatureOperation::Sketch(sid.clone()),
            );
            if placed_feature {
                feat.placement = Some(Box::new(Construction {
                    inputs: Vec::new(),
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved: Some(frame.clone()),
                    resolved_in: std::collections::BTreeMap::new(),
                }));
            }
            let mut sketch = Sketch::new(
                sid,
                fid.clone(),
                SketchPlane::Placed(Box::new(Construction {
                    inputs: vec![xy_input.clone()],
                    resolved: Some(frame.clone()),
                    after: Vec::new(),
                    solution: None,
                    mode: None,
                    resolved_in: std::collections::BTreeMap::new(),
                })),
                SketchSolve::new(EvaluationStatus::Current),
            );
            sketch.native_ref = Some(Identity::new(format!("f3d:design:sketch#{name}")).unwrap());
            (fid, feat, sketch)
        };
        let (fid_a, feat_a, sketch_a) = make_sketch("a", false);
        let (fid_b, feat_b, sketch_b) = make_sketch("b", true);
        ir.design.features.extend([feat_a, feat_b]);
        ir.design.sketches.extend([sketch_a, sketch_b]);
        ir.design.containers.push(Container::Ordered {
            name: None,
            id: timeline_id.clone(),
            kind: OrderedKind::Timeline,
            members: vec![Member::Feature(fid_a), Member::Feature(fid_b)],
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            placement: None,
        });
        let mut scope = DesignScope::new(def_id);
        scope.roots.push(timeline_id);
        ir.design.scopes.push(scope);

        let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
        let mut omitted_ir = ir.clone();
        omitted_ir
            .geometry
            .bodies
            .retain(|body| body.id != wire_a && body.id != wire_b);

        crate::test_support::with_decode_context(|ctx| {
            let before = Reduction::new(ctx, token, &ir, MissingStateForm::GeometryTrue);
            let mut reduction =
                Reduction::new(ctx, token, &omitted_ir, MissingStateForm::GeometryTrue);
            reduction.sketch_shapes = SketchShapes::Omitted {
                before: Box::new(before),
                shapes: vec![
                    (wire_a.to_string(), "f3d:design:sketch#a".to_owned()),
                    (wire_b.to_string(), "f3d:design:sketch#b".to_owned()),
                ],
            };
            reduction
                .restore_sketch_shapes()
                .expect("partial sketch-shape restore");
            let remaining = reduction
                .ir
                .geometry
                .bodies
                .iter()
                .map(|body| body.id.as_str())
                .collect::<Vec<_>>();
            assert!(
                !remaining.contains(&wire_a.as_str()),
                "written sketch wire should stay omitted: {remaining:?}"
            );
            assert!(
                remaining.contains(&wire_b.as_str()),
                "unwritten sketch wire should be restored: {remaining:?}"
            );
        });
    }

    #[test]
    fn named_loss_deduplicates_repeated_ids() {
        let note = super::named_loss(
            crate::loss::F3dLossCode::WriterDesignRecordOmitted,
            "test",
            "repeated",
            ["b".to_owned(), "a".to_owned(), "b".to_owned()],
        )
        .expect("nonempty loss");
        assert_eq!(
            note.message,
            "2 test record(s) were not written, because repeated: a, b"
        );
    }
}
