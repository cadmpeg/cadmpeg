//! Phase 1 of the Design graph: the Design records that geometry and product
//! projection read.
//!
//! Design-intent decoding reads [`ProductPrereqs`] and never writes it.

use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::{decode::DecodeContext, CodecError};

use crate::container::{self, BrepFacts, ContainerScan};
use crate::design::decode::parameters::UnparsedParameterRecords;
use crate::native::F3dNative;
use crate::records::{
    bodies::{DesignBodyBinding, DesignBodyMember},
    decal::DesignRecordHeader,
    entity_header::{DesignEntityHeader, DesignFeatureTimeline, SegmentType},
    feature::{assembly_features::DesignComponentOccurrence, scope::DesignParameterScope},
    parameters::{DesignParameter, DesignParameterOwner},
    recipes::{ConstructionRecipe, DesignComponentNamingSpace},
    references::DesignMaterialAssignment,
};
use crate::xref::XrefTable;

/// Design records that geometry and product projection read.
#[derive(Debug)]
pub(super) struct ProductPrereqs {
    pub(super) given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    pub(super) construction_recipes: Vec<ConstructionRecipe>,
    pub(super) design_material_assignments: Vec<DesignMaterialAssignment>,
    pub(super) design_types: Vec<SegmentType>,
    pub(super) design_parameters: Vec<DesignParameter>,
    /// Per-stream counts of typed parameter frames that match no parameter
    /// grammar; the session reports them as losses.
    pub(super) design_parameter_unparsed: Vec<UnparsedParameterRecords>,
    /// Per-stream counts of decoded parameters whose compact expression
    /// trailer sets byte 3; the session reports them as losses.
    pub(super) design_parameter_trailer_flags:
        Vec<crate::design::decode::parameters::StreamParameterCount>,
    /// Per-stream counts of decoded parameters whose nine-byte or ten-byte
    /// expression trailer sets the driven flag; the session reports them as
    /// losses.
    pub(super) design_parameter_driven_flags:
        Vec<crate::design::decode::parameters::StreamParameterCount>,
    /// Per-stream counts of decoded compact null-owner parameters; the
    /// session reports them as losses.
    pub(super) design_parameter_null_owners:
        Vec<crate::design::decode::parameters::StreamParameterCount>,
    /// Per-stream counts of decoded parameters that set the header flag; the
    /// session reports them as losses.
    pub(super) design_parameter_header_flags:
        Vec<crate::design::decode::parameters::StreamParameterCount>,
    /// Native parameter identities retained without an interpreted owner frame.
    pub(super) design_parameter_owner_unparsed: Vec<String>,
    /// Per-stream counts of decoded owners whose compact trailer sets its
    /// final flag byte; the session reports them as losses.
    pub(super) design_parameter_owner_trailer_flags:
        Vec<crate::design::decode::parameters::StreamParameterCount>,
    /// Non-equivalent duplicate scope envelopes that admission did not
    /// decode; the session reports them as losses.
    pub(super) design_superseded_scope_envelopes:
        crate::design::decode::scopes::parameter_scope::SupersededScopeEnvelopes,
    pub(super) design_entity_headers: Vec<DesignEntityHeader>,
    /// Headers of the records that entity headers index. Sketch relations
    /// decode from this set only.
    pub(super) design_record_headers: Vec<DesignRecordHeader>,
    /// Headers of the parameter-owner records that entity headers do not
    /// index.
    pub(super) design_owner_record_headers: Vec<DesignRecordHeader>,
    pub(super) design_parameter_owners: Vec<DesignParameterOwner>,
    pub(super) design_component_occurrences: Vec<DesignComponentOccurrence>,
    pub(super) design_superseded_component_occurrences: usize,
    /// Component-path carriers whose elements are all local records.
    pub(super) design_component_paths: Vec<crate::records::component_path::DesignComponentPath>,
    /// Local occurrences that two or more component-path carriers name.
    pub(super) design_ambiguous_current_poses: usize,
    pub(super) design_component_occurrence_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// Scopes after history-bound variant admission, before design-intent
    /// binding.
    pub(super) design_parameter_scopes: Vec<DesignParameterScope>,
    /// The scope record of each persistent identity, by Design stream.
    pub(super) design_persistent_identities: std::collections::HashMap<
        String,
        crate::design::decode::scope_tables::PersistentIdentities,
    >,
    pub(super) design_parameter_scope_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// Sheet-metal settings records, decoded before the scopes that link them.
    pub(super) design_sheet_metal_settings:
        Vec<crate::records::sheet_metal_settings::DesignSheetMetalSettings>,
    /// Sheet-metal settings records given up with their frames, which design
    /// intent gives up as parts with their losses.
    pub(super) design_sheet_metal_settings_given_up:
        Vec<crate::design::decode::record::GivenUpFrame>,
    pub(super) design_work_plane_inferred_axes: std::collections::HashMap<String, (u64, [u8; 2])>,
    /// Freedoms and limits of the joints whose motion records carry them.
    pub(super) design_joint_motions: Vec<crate::records::feature::joint_motion::DesignJointMotion>,
    /// Records of freedom entries that bind no joint record.
    pub(super) design_unbound_motions: Vec<crate::design::decode::joint_motion::SkippedMotion>,
    pub(super) design_ungrammatical_motions:
        Vec<crate::design::decode::joint_motion::SkippedMotion>,
    /// Motion records that bind no joint and that no other record replaces.
    pub(super) design_unnamed_motions: Vec<crate::design::decode::joint_motion::SkippedMotion>,
    /// Motion records that store a state, a limit or a freedom value for a
    /// joint of another document.
    pub(super) design_external_motions: Vec<crate::design::decode::joint_motion::SkippedMotion>,
    /// Occurrences that hidden-occurrence records name.
    pub(super) design_hidden_occurrences:
        Vec<crate::records::hidden_occurrences::DesignHiddenOccurrence>,
    /// Authored feature order, which tells top-level `Component Insert`
    /// scopes from internal operands. A decode failure that does not refuse
    /// the document stays here; design intent then does not run.
    pub(super) design_feature_timelines: Result<Vec<DesignFeatureTimeline>, CodecError>,
    pub(super) design_new_components:
        Vec<crate::records::feature::new_component::DesignNewComponent>,
    pub(super) design_timeline_groups:
        Vec<crate::records::feature::timeline_group::DesignTimelineGroup>,
    pub(super) design_record_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(super) design_component_naming_spaces: Vec<DesignComponentNamingSpace>,
    /// Registered component entities with no context-UUID binding in this
    /// document; the session reports them as a loss.
    pub(super) design_unbound_component_naming_spaces: usize,
    pub(super) design_body_bindings: Vec<DesignBodyBinding>,
    pub(super) design_body_members: Vec<DesignBodyMember>,
    /// Retained-byte allowance for ASM history binding, taken before phase 1.
    pub(super) history_retained_allowance: u64,
    /// Container reference table. A parse failure that does not refuse the
    /// document stays here for the product report.
    pub(super) xref: Result<Option<XrefTable>, crate::xref::XrefFailure>,
}

/// Keep in `timelines` only the item states that no scope of `scopes` states.
fn drop_scope_tails(timelines: &mut [DesignFeatureTimeline], scopes: &[DesignParameterScope]) {
    let stated = scopes
        .iter()
        .filter(|scope| scope.tail_flags.is_some())
        .filter_map(|scope| {
            Some((
                crate::ids::native_stream(&scope.id)?,
                u64::from(scope.record_index),
            ))
        })
        .collect::<std::collections::HashSet<_>>();
    for timeline in timelines {
        let Some(stream) = crate::ids::native_stream(timeline.id()).map(str::to_owned) else {
            continue;
        };
        timeline.drop_item_tails(|record| stated.contains(&(stream.as_str(), record)));
    }
}

impl ProductPrereqs {
    /// Container reference table, when it was decoded.
    pub(super) fn xref_table(&self) -> Option<&XrefTable> {
        self.xref.as_ref().ok().and_then(Option::as_ref)
    }

    /// Authored feature timelines, when they were decoded.
    pub(super) fn feature_timelines(&self) -> Option<&[DesignFeatureTimeline]> {
        self.design_feature_timelines.as_deref().ok()
    }

    /// Every phase-1 record header, sorted by identity.
    pub(super) fn record_headers(&self) -> Vec<DesignRecordHeader> {
        merged_record_headers(
            &self.design_record_headers,
            &self.design_owner_record_headers,
        )
    }

    /// Move every Design record into native storage and return the container
    /// reference outcome.
    pub(super) fn store(
        self,
        native: &mut F3dNative,
    ) -> Result<Option<XrefTable>, crate::xref::XrefFailure> {
        let Self {
            given_up: _,
            construction_recipes,
            design_material_assignments,
            design_types,
            design_parameters,
            design_parameter_unparsed: _,
            design_parameter_trailer_flags: _,
            design_parameter_driven_flags: _,
            design_parameter_null_owners: _,
            design_parameter_header_flags: _,
            design_parameter_owner_unparsed: _,
            design_parameter_owner_trailer_flags: _,
            design_superseded_scope_envelopes: _,
            design_entity_headers,
            design_record_headers,
            design_owner_record_headers,
            design_parameter_owners,
            design_component_occurrences,
            design_superseded_component_occurrences: _,
            design_component_paths,
            design_ambiguous_current_poses: _,
            design_component_occurrence_losses: _,
            design_parameter_scopes,
            design_persistent_identities: _,
            design_parameter_scope_losses: _,
            design_sheet_metal_settings: _,
            design_sheet_metal_settings_given_up: _,
            design_work_plane_inferred_axes: _,
            design_joint_motions,
            design_unbound_motions: _,
            design_ungrammatical_motions: _,
            design_unnamed_motions: _,
            design_external_motions: _,
            design_hidden_occurrences,
            design_feature_timelines,
            design_new_components,
            design_timeline_groups,
            design_record_losses: _,
            design_component_naming_spaces,
            design_unbound_component_naming_spaces: _,
            design_body_bindings,
            design_body_members,
            history_retained_allowance: _,
            xref,
        } = self;
        if let Ok(timelines) = design_feature_timelines {
            native.design_feature_timelines = timelines;
        }
        native.design_new_components = design_new_components;
        native.design_timeline_groups = design_timeline_groups;
        native.construction_recipes = construction_recipes;
        native.design_material_assignments = design_material_assignments;
        native.design_types = design_types;
        native.design_parameters = design_parameters;
        native.design_entity_headers = design_entity_headers;
        native.design_record_headers =
            merged_record_headers(&design_record_headers, &design_owner_record_headers);
        native.design_parameter_owners = design_parameter_owners;
        native.design_component_occurrences = design_component_occurrences;
        native.design_component_paths = design_component_paths;
        native.design_parameter_scopes = design_parameter_scopes;
        native.design_joint_motions = design_joint_motions;
        native.design_hidden_occurrences = design_hidden_occurrences;
        native.design_component_naming_spaces = design_component_naming_spaces;
        native.design_body_bindings = design_body_bindings;
        native.design_body_members = design_body_members;
        xref
    }
}

pub(super) use crate::design::decode::scopes::parameter_scope::PrereqMode;

#[cfg(test)]
/// Decode the product prerequisites of one Design document.
pub(super) fn decode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<ProductPrereqs, CodecError> {
    read(ctx, scan, PrereqMode::FullDesign)
}

/// Decode the product prerequisites required for `mode`.
pub(super) fn decode_with_mode(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    mode: PrereqMode,
) -> Result<ProductPrereqs, CodecError> {
    read(ctx, scan, mode)
}

fn decode_history_index(
    scan: &ContainerScan,
) -> Result<Vec<crate::history_records::AsmHistory>, CodecError> {
    let breps = container::history_breps(scan).collect::<Vec<_>>();
    let headers = Schedule::default().map(breps.len(), |at| {
        let brep = &breps[at];
        if let Some(cached) = &brep.cached_history_header {
            return Ok(match cached {
                container::CachedHistoryHeader::Decoded(index) => Some(index.history(&brep.name)),
                container::CachedHistoryHeader::Absent => None,
            });
        }
        scan.with_entry_bytes(&brep.name, |bytes| {
            Ok(crate::history_records::framing::HistoryHeaderIndex::read(
                bytes,
                history_ref_width(brep),
                brep.history_boundary.unwrap_or(0),
            )
            .map(|index| index.history(&brep.name)))
        })
    });
    let mut history_index = Vec::new();
    for header in headers {
        history_index.extend(header?);
    }
    Ok(history_index)
}

fn read(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    mode: PrereqMode,
) -> Result<ProductPrereqs, CodecError> {
    let full_design = mode == PrereqMode::FullDesign;
    let geometry_only = mode == PrereqMode::GeometryOnly;
    let workers = cadmpeg_core::parallelism();
    let (
        history_index,
        primary_given_up,
        recipes,
        types,
        parameters,
        headers,
        settings,
        timelines,
        naming_spaces,
        body_members,
        occurrences,
    ) = crate::scoped::scope(|scope| {
        macro_rules! scan_on {
            ($lane:literal, $read:expr) => {{
                let read = $read;
                let task = (workers > $lane).then(|| scope.spawn(read));
                move || {
                    task.map_or_else(read, |handle| {
                        handle
                            .join()
                            .unwrap_or_else(|error| std::panic::resume_unwind(error))
                    })
                }
            }};
        }
        let history_index = scan_on!(10, || if full_design {
            // Scope-variant admission reads state identities and chain links only.
            decode_history_index(scan)
        } else {
            Ok(Vec::new())
        });
        let primary_given_up = scan_on!(2, || {
            crate::design::decode::meta::primary_frames_given_up(scan)
        });
        let types = scan_on!(1, || crate::design::decode::meta::decode_types(scan));
        let recipes = scan_on!(3, || if geometry_only {
            Ok(Vec::new())
        } else {
            crate::design::decode::parameters::decode_recipes(scan)
        });
        let parameters = scan_on!(4, || if geometry_only {
            Ok(crate::design::decode::parameters::DecodedParameters::default())
        } else {
            crate::design::decode::parameters::decode_parameters(scan)
        });
        let headers = scan_on!(5, || if geometry_only {
            Ok(Vec::new())
        } else {
            crate::design::decode::sketch::decode_entity_headers(scan)
        });
        let settings = scan_on!(6, || {
            let mut given_up = Vec::new();
            let settings = if full_design {
                crate::design::decode::sheet_metal_settings::decode_settings(scan, &mut given_up)?
            } else {
                Vec::new()
            };
            Ok::<_, CodecError>((settings, given_up))
        });
        let timelines = scan_on!(7, || {
            let mut losses = Vec::new();
            let result = crate::design::decode::meta::decode_feature_timelines(scan, &mut losses);
            (result, losses)
        });
        let naming_spaces = scan_on!(8, || {
            let mut decoded = crate::design::decode::meta::decode_component_naming_spaces(scan)?;
            crate::design::decode::component_contexts::attach_body_contexts(
                scan,
                &mut decoded.spaces,
            )?;
            Ok::<_, CodecError>(decoded)
        });
        let body_members = scan_on!(9, || crate::design::decode::body::decode_body_members(scan));
        let occurrences = if workers > 1 {
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let local = ctx.checkpoint().resume(&arena);
            crate::design::decode::components::decode_component_occurrences(&local, scan)
                .ok()
                .map(|decoded| (decoded, local.take_trace()))
        } else {
            None
        };
        (
            history_index(),
            primary_given_up(),
            recipes(),
            types(),
            parameters(),
            headers(),
            settings(),
            timelines(),
            naming_spaces(),
            body_members(),
            occurrences,
        )
    });
    let history_index = history_index?;
    let primary_given_up = primary_given_up?;
    let construction_recipes = recipes?;
    let design_types = types?;
    let crate::design::decode::parameters::DecodedParameters {
        parameters: design_parameters,
        unparsed: design_parameter_unparsed,
        trailer_flags: design_parameter_trailer_flags,
        driven_flags: design_parameter_driven_flags,
        null_owners: design_parameter_null_owners,
        header_flags: design_parameter_header_flags,
    } = parameters?;
    let (design_entity_headers, design_record_headers, design_owner_record_headers, owners) =
        if geometry_only {
            (
                Vec::new(),
                Vec::new(),
                Vec::new(),
                crate::design::decode::parameters::DecodedParameterOwners::default(),
            )
        } else {
            let design_entity_headers = headers?;
            let design_record_headers =
                crate::design::decode::sketch::decode_record_headers(scan, &design_entity_headers)?;
            let design_owner_record_headers = related_record_headers(
                scan,
                &design_record_headers,
                &parameter_owner_indices(&design_parameters),
            )?;
            let owners = crate::design::decode::parameters::decode_parameter_owners(
                scan,
                &design_parameters,
                &merged_record_headers(&design_record_headers, &design_owner_record_headers),
            )?;
            (
                design_entity_headers,
                design_record_headers,
                design_owner_record_headers,
                owners,
            )
        };
    let crate::design::decode::parameters::DecodedParameterOwners {
        owners: design_parameter_owners,
        unparsed: design_parameter_owner_unparsed,
        trailer_flags: design_parameter_owner_trailer_flags,
    } = owners;
    let crate::design::decode::components::DecodedComponentOccurrences {
        occurrences: design_component_occurrences,
        superseded: design_superseded_component_occurrences,
        ambiguous_current_poses: design_ambiguous_current_poses,
        losses: design_component_occurrence_losses,
        given_up: design_component_occurrence_given_up,
        paths: design_component_paths,
    } = match occurrences {
        Some((occurrences, trace)) if ctx.accept_trace(&trace) => occurrences,
        _ => crate::design::decode::components::decode_component_occurrences(ctx, scan)?,
    };
    let (design_sheet_metal_settings, design_sheet_metal_settings_given_up) = settings?;
    let crate::design::decode::scopes::parameter_scope::DecodedParameterScopes {
        mut given_up,
        scopes: mut design_parameter_scopes,
        losses: design_parameter_scope_losses,
        work_plane_inferred_axes: design_work_plane_inferred_axes,
    } = crate::design::decode::scopes::parameter_scope::decode_parameter_scopes_with_mode(
        ctx,
        scan,
        &crate::design::decode::scopes::parameter_scope::ParameterScopeSources {
            entities: &design_entity_headers,
            types: &design_types,
            parameters: &design_parameters,
            parameter_owners: &design_parameter_owners,
            component_occurrences: &design_component_occurrences,
            recipes: &construction_recipes,
            sheet_metal_settings: &design_sheet_metal_settings,
        },
        mode,
    )?;
    let (joint_motions, admit_inputs) = crate::scoped::scope(|scope| {
        let scopes_ref = &design_parameter_scopes;
        let types_ref = &design_types;
        let joint_handle = (workers > 1 && !geometry_only).then(|| {
            scope.spawn(move || {
                crate::design::decode::joint_motion::decode_joint_motions(
                    scan, scopes_ref, types_ref,
                )
            })
        });
        let admit_inputs = if !geometry_only
            && (full_design
                || crate::design::decode::scopes::parameter_scope::has_duplicate_scope_keys(
                    &design_parameter_scopes,
                )) {
            let history_index = if full_design {
                history_index
            } else {
                decode_history_index(scan)?
            };
            let primary_frames =
                crate::design::decode::scopes::parameter_scope::design_primary_frame_offsets(scan)?;
            Some((history_index, primary_frames))
        } else {
            None
        };
        let motions = match joint_handle {
            Some(handle) => handle
                .join()
                .unwrap_or_else(|error| std::panic::resume_unwind(error))?,
            None if geometry_only => crate::design::decode::joint_motion::JointMotions::default(),
            None => crate::design::decode::joint_motion::decode_joint_motions(
                scan,
                &design_parameter_scopes,
                &design_types,
            )?,
        };
        Ok::<_, CodecError>((motions, admit_inputs))
    })?;
    let design_superseded_scope_envelopes =
        if let Some((history_index, primary_frames)) = admit_inputs {
            crate::design::decode::scopes::parameter_scope::admit_history_bound_scope_variants(
                ctx,
                &mut design_parameter_scopes,
                &history_index,
                &primary_frames,
            )?
        } else {
            crate::design::decode::scopes::parameter_scope::SupersededScopeEnvelopes::default()
        };
    let design_persistent_identities = if full_design {
        crate::design::decode::scope_tables::attach(ctx, scan, &mut design_parameter_scopes)?
    } else {
        std::collections::HashMap::new()
    };
    let mut design_record_losses = Vec::new();
    given_up.extend(crate::design::decode::record::give_up_frames(
        ctx,
        scan,
        primary_given_up
            .into_iter()
            .chain(design_component_occurrence_given_up),
    )?);
    let (design_feature_timelines_result, timeline_losses) = timelines;
    design_record_losses.extend(timeline_losses);
    let design_feature_timelines = match design_feature_timelines_result {
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Ok(mut timelines) => {
            drop_scope_tails(&mut timelines, &design_parameter_scopes);
            Ok(timelines)
        }
        other => other,
    };
    let design_new_components = if full_design {
        crate::design::decode::new_component::decode(ctx, scan, &mut design_record_losses)?
    } else {
        Vec::new()
    };
    let design_timeline_groups = if full_design {
        crate::design::decode::timeline_group::decode(ctx, scan, &mut design_record_losses)?
    } else {
        Vec::new()
    };
    let crate::design::decode::meta::DecodedComponentNamingSpaces {
        spaces: design_component_naming_spaces,
        unbound: design_unbound_component_naming_spaces,
        reference_contexts,
    } = naming_spaces?;
    if reference_contexts != 0 {
        design_record_losses.push(crate::loss::F3dLossCode::ComponentReferenceContextAssumed.note(
            format!("{reference_contexts} unnamed context-qualified reference(s) with a local component entity id are read in another naming space; the named definition selects the local context UUID."),
        ));
    }
    let design_body_members = body_members?;
    let mut xref_unread = Vec::new();
    let mut xref = match crate::xref::decode_with_scopes(
        ctx,
        scan,
        &design_parameter_scopes,
        &mut xref_unread,
    ) {
        Err(crate::xref::XrefFailure {
            error: error @ (CodecError::ResourceLimit(_) | CodecError::NotImplemented(_)),
            ..
        }) => {
            return Err(error);
        }
        other => other,
    };
    for failure in &xref_unread {
        given_up.extend(failure.give_up(ctx, scan)?);
    }
    let design_hidden_occurrences =
        crate::design::decode::hidden_occurrences::decode_hidden_occurrences(
            scan,
            &design_types,
            &design_component_occurrences,
            xref.as_ref()
                .ok()
                .and_then(Option::as_ref)
                .map_or(&[], |table| table.references.as_slice()),
        )?;
    if let Ok(Some(table)) = &mut xref {
        crate::design::decode::hidden_occurrences::record_contained(
            &mut table.references,
            &design_hidden_occurrences,
        );
    }
    Ok(ProductPrereqs {
        given_up,
        construction_recipes,
        design_material_assignments: Vec::new(),
        design_types,
        design_parameters,
        design_parameter_unparsed,
        design_parameter_trailer_flags,
        design_parameter_driven_flags,
        design_parameter_null_owners,
        design_parameter_header_flags,
        design_parameter_owner_unparsed,
        design_parameter_owner_trailer_flags,
        design_superseded_scope_envelopes,
        design_entity_headers,
        design_record_headers,
        design_owner_record_headers,
        design_parameter_owners,
        design_component_occurrences,
        design_superseded_component_occurrences,
        design_component_paths,
        design_ambiguous_current_poses,
        design_component_occurrence_losses,
        design_parameter_scopes,
        design_persistent_identities,
        design_parameter_scope_losses,
        design_sheet_metal_settings,
        design_sheet_metal_settings_given_up,
        design_work_plane_inferred_axes,
        design_joint_motions: joint_motions.motions,
        design_unbound_motions: joint_motions.unbound,
        design_ungrammatical_motions: joint_motions.ungrammatical,
        design_unnamed_motions: joint_motions.unnamed,
        design_external_motions: joint_motions.external,
        design_hidden_occurrences,
        design_feature_timelines,
        design_new_components,
        design_timeline_groups,
        design_record_losses,
        design_component_naming_spaces,
        design_unbound_component_naming_spaces,
        design_body_bindings: Vec::new(),
        design_body_members,
        history_retained_allowance: 0,
        xref,
    })
}

/// Reference width of one ASM history stream.
pub(super) fn history_ref_width(history_brep: &BrepFacts) -> cadmpeg_asm::kernel_header::RefWidth {
    history_brep
        .kernel
        .as_ref()
        .and_then(crate::container::KernelFraming::asm_header)
        .map_or(cadmpeg_asm::kernel_header::RefWidth::Eight, |header| {
            header.width
        })
}

/// Owner record of every Design parameter.
fn parameter_owner_indices(parameters: &[DesignParameter]) -> Vec<(String, u32)> {
    collect_related_indices(parameters.iter().filter_map(|parameter| {
        Some((
            crate::ids::native_stream(&parameter.id)?,
            parameter.owner_record_index()?,
        ))
    }))
}

pub(super) fn collect_related_indices<'a>(
    indices: impl IntoIterator<Item = (&'a str, u32)>,
) -> Vec<(String, u32)> {
    let mut collected = Vec::new();
    for (stream, index) in indices {
        let stream = stream.to_owned();
        collected.push((stream, index));
    }
    collected
}

/// Decode the headers of the related records that `existing` does not hold.
fn related_record_headers(
    scan: &ContainerScan,
    existing: &[DesignRecordHeader],
    indices: &[(String, u32)],
) -> Result<Vec<DesignRecordHeader>, CodecError> {
    let held = existing
        .iter()
        .filter_map(|record| Some((crate::ids::native_stream(&record.id)?, record.record_index)))
        .collect::<std::collections::HashSet<_>>();
    let mut wanted = Vec::new();
    for (stream, index) in indices {
        if !held.contains(&(stream.as_str(), *index)) {
            wanted.push((stream.clone(), *index));
        }
    }
    crate::design::decode::sketch::decode_related_record_headers(scan, &wanted)
}

/// Add the headers of related records that `headers` does not hold yet.
pub(super) fn append_related_record_headers(
    scan: &ContainerScan,
    headers: &mut Vec<DesignRecordHeader>,
    indices: &[(String, u32)],
) -> Result<(), CodecError> {
    let related = related_record_headers(scan, headers, indices)?;
    headers.extend(related);
    headers.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

/// Two disjoint header sets as one, sorted by identity.
pub(super) fn merged_record_headers(
    first: &[DesignRecordHeader],
    second: &[DesignRecordHeader],
) -> Vec<DesignRecordHeader> {
    let mut headers = first.iter().chain(second).cloned().collect::<Vec<_>>();
    headers.sort_by(|a, b| a.id.cmp(&b.id));
    headers
}

#[cfg(test)]
mod tests;
