// SPDX-License-Identifier: Apache-2.0
//! The identities that native records hold, and their rename.
//!
//! A native record keeps arbitrary source text, which can start as an
//! identity does. The field names of its arena say which members are
//! identities.

use std::borrow::Cow;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::serde_erase::{from_json_str, to_json_string};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::NativeRecord;

/// The members that hold identities in the records of `arena`, besides the
/// identity of the record. `name` is a member at any depth, `.name` a member
/// of the record itself, and `holder/name` a member at any depth in the value
/// of `holder`. A member holds one identity or an array of them.
fn identity_fields(arena: &str) -> &'static [&'static str] {
    match arena {
        "asm_bulletin_boards"
        | "asm_delta_states"
        | "asm_entity_changes"
        | "asm_face_boundaries"
        | "asm_history_records" => &[".parent"],
        "body_native_keys" | "body_visibilities" | "design_body_bindings" | "transform_hints" => {
            &[".body"]
        }
        "creation_timestamps"
        | "persistent_design_links"
        | "persistent_subentity_tags"
        | "sketch_curve_links" => &["target/value", "target/id"],
        "design_body_bounds" => &[".body_binding_ids"],
        "design_body_recipe_operands" => {
            &["recipe_id", "candidate_faces", "preceding_candidate_faces"]
        }
        "design_construction_operand_groups" => &["lost_edge_references"],
        "design_dimension_recipe_records" => &[
            "recipe_id",
            "matching_edge_operand_ids",
            "candidate_faces",
            "candidate_edges",
            "alternate_selector_faces",
            "alternate_selector_edges",
        ],
        "design_edge_identity_operands" => &["resolution_identity_id", "history_id"],
        "design_edge_operands" => &[
            "recipe_id",
            "candidate_faces",
            "candidate_edges",
            "alternate_selector_faces",
            "alternate_selector_edges",
            "result_candidate_faces",
            "preceding_candidate_faces",
            "terminal_candidate_faces",
            "changed_candidate_faces",
            "result_faces",
            "preceding_faces",
            "result_face_boundary_ids",
            "preceding_face_boundary_ids",
            "preceding_support_face_boundary_ids",
        ],
        "design_edge_treatment_vertex_operands" => &[
            "recipe_id",
            "candidate_faces",
            "candidate_edges",
            "alternate_selector_faces",
            "alternate_selector_edges",
        ],
        "design_entity_selection_operands" => &["history_id"],
        "design_extrude_selection_members" => &["operand_identity_ids", "history_id"],
        "design_face_operands" => &[
            "recipe_id",
            "candidate_faces",
            "candidate_edges",
            "alternate_selector_faces",
            "alternate_selector_edges",
            "unreferenced_candidate_faces",
            "alternate_selector_candidate_faces",
            "past_candidate_faces",
            "preceding_candidate_faces",
            "changed_candidate_faces",
            "resolved_active_face",
        ],
        "design_hidden_occurrences" => &[".stream"],
        "design_inline_meshes" => &["tessellation_id"],
        "design_mesh_features" => &["tessellation_id", "asset"],
        "design_parameter_companions" => &["owned_recipe_ids"],
        "design_parameter_scopes" => &[
            "history_id",
            "operand_id",
            "point_native_id",
            "recipe_id",
            "candidate_faces",
            "candidate_edges",
            "alternate_selector_faces",
            "alternate_selector_edges",
            ".form_cages",
            ".output_bodies",
            "placed_occurrences/occurrences",
            "placed_occurrences/mirror_seed",
            "captured_positions/occurrence",
            "product_owner/value",
            "profile/value",
            "profile/sketch",
            "profile/entity",
            "selected/value",
            "selected/sketch",
            "selected/entity",
            "form_evidence/direct_references",
            "form_evidence/reference_runs",
            "form_evidence/source",
            "form_evidence/reference",
            "form_evidence/value",
            "form_evidence/paths",
            "form_evidence/cage",
        ],
        "display_poses" => &["binding/occurrence"],
        "edge_continuities" | "tolerant_edge_tails" => &[".edge"],
        "edge_ownerships" => &[".edge", ".owner_coedge"],
        "face_native_keys" | "face_sidedness" => &[".face"],
        "mesh_surface_sentinels" => &[".surface"],
        "sketch_derivations" => &["record_id"],
        "tolerant_coedge_parameters" => &[".coedge"],
        "tolerant_vertex_tails" => &[".vertex"],
        "unknowns" => &[".links"],
        "vertex_ownerships" => &[".owning_edge", ".vertex"],
        "wire_topologies" => &[".edges", ".free_vertex", ".shell"],
        "xref_references" => &["placement_source/stream"],
        _ => &[],
    }
}

/// `record` of `arena` with its identity, and each identity that it holds, as
/// `scope` renames them. `scope` keeps an identity where it gives `None`.
pub(crate) fn rescope_record(
    ctx: &DecodeContext<'_>,
    record: &NativeRecord,
    arena: &str,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<NativeRecord, CodecError> {
    let id = scope(record.id()).unwrap_or_else(|| record.id().to_owned());
    let id = Identity::new(id).map_err(CodecError::malformed)?;
    let text = to_json_string(record).map_err(CodecError::malformed)?;
    let (text, depth) = rename(&text, id.as_str(), identity_fields(arena), scope)?;
    NativeRecord::from_canonical_identity(ctx, id, text, depth).map_err(CodecError::from)
}

/// An open object or array of the scanned text.
struct Open<'t> {
    /// The member that the scan reads in an object, or the member whose value
    /// an array is.
    member: &'t str,
    /// Whether the value of the member is an identity.
    named: bool,
}

impl Open<'_> {
    /// Whether one of `fields` names the member that `open` reads.
    fn named(open: &[Open<'_>], fields: &[&str]) -> bool {
        let Some((object, holders)) = open.split_last() else {
            return false;
        };
        fields.iter().any(|field| match field.split_once('/') {
            Some((holder, name)) => {
                name == object.member && holders.iter().any(|open| open.member == holder)
            }
            None => match field.strip_prefix('.') {
                Some(name) => holders.is_empty() && name == object.member,
                None => *field == object.member,
            },
        })
    }
}

/// `text`, the compact JSON of a record, with `id` as its identity and with
/// each identity in `fields` renamed, and the number of its nested levels.
fn rename(
    text: &str,
    id: &str,
    fields: &[&str],
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<(String, usize), CodecError> {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut depth = 0;
    let mut open = Vec::<Open<'_>>::with_capacity(8);
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let start = at;
        at += 1;
        match byte {
            b'{' => {
                open.push(Open {
                    member: "",
                    named: false,
                });
                depth = depth.max(open.len());
            }
            b'[' => {
                let (member, named) = open
                    .last()
                    .map_or(("", false), |holder| (holder.member, holder.named));
                open.push(Open { member, named });
                depth = depth.max(open.len());
            }
            b'}' | b']' => {
                open.pop();
            }
            b'"' => {
                while bytes.get(at).is_some_and(|byte| *byte != b'"') {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                let held = text.get(start + 1..at).unwrap_or_default();
                at += 1;
                if bytes.get(at) == Some(&b':') {
                    if let Some(object) = open.last_mut() {
                        object.member = held;
                    }
                    let named = Open::named(&open, fields);
                    if let Some(object) = open.last_mut() {
                        object.named = named;
                    }
                    continue;
                }
                let renamed = match open.as_slice() {
                    [record] if record.member == "id" => Some(Cow::Borrowed(id)),
                    [.., holder] if holder.named => {
                        let held = if held.contains('\\') {
                            Cow::Owned(
                                from_json_str::<String>(&text[start..at])
                                    .map_err(CodecError::malformed)?,
                            )
                        } else {
                            Cow::Borrowed(held)
                        };
                        scope(&held).map(Cow::Owned)
                    }
                    _ => None,
                };
                if let Some(renamed) = renamed {
                    out.push_str(&text[copied..start]);
                    out.push_str(&to_json_string(&*renamed).map_err(CodecError::malformed)?);
                    copied = at;
                }
            }
            _ => {}
        }
    }
    out.push_str(&text[copied..]);
    Ok((out, depth))
}

#[cfg(test)]
mod tests;
