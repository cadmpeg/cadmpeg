// SPDX-License-Identifier: Apache-2.0
//! The identities that native records hold, and their rename.
//!
//! A native record keeps arbitrary source text, which can start as an
//! identity does. The field names of its arena say which members are
//! identities.

use std::borrow::Cow;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::serde_erase::from_json_str;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::native::push_json_str;
use cadmpeg_ir::NativeRecord;

#[derive(Clone, Copy)]
enum FieldRule {
    Root(&'static str),
    Any(&'static str),
    Under(&'static str, &'static str),
}

fn identity_fields(arena: &str) -> &'static [FieldRule] {
    use FieldRule::{Any, Root, Under};
    match arena {
        "asm_bulletin_boards"
        | "asm_delta_states"
        | "asm_entity_changes"
        | "asm_face_boundaries"
        | "asm_history_records" => &[Root("parent")],
        "body_native_keys" | "body_visibilities" | "design_body_bindings" | "transform_hints" => {
            &[Root("body")]
        }
        "creation_timestamps"
        | "persistent_design_links"
        | "persistent_subentity_tags"
        | "sketch_curve_links" => &[Under("target", "value"), Under("target", "id")],
        "design_body_bounds" => &[Root("body_binding_ids")],
        "design_body_recipe_operands" => &[
            Any("recipe_id"),
            Any("candidate_faces"),
            Any("preceding_candidate_faces"),
        ],
        "design_construction_operand_groups" => &[Any("lost_edge_references")],
        "design_dimension_recipe_records" => &[
            Any("recipe_id"),
            Any("matching_edge_operand_ids"),
            Any("candidate_faces"),
            Any("candidate_edges"),
            Any("alternate_selector_faces"),
            Any("alternate_selector_edges"),
        ],
        "design_edge_identity_operands" => &[Any("resolution_identity_id"), Any("history_id")],
        "design_edge_operands" => &[
            Any("recipe_id"),
            Any("candidate_faces"),
            Any("candidate_edges"),
            Any("alternate_selector_faces"),
            Any("alternate_selector_edges"),
            Any("result_candidate_faces"),
            Any("preceding_candidate_faces"),
            Any("terminal_candidate_faces"),
            Any("changed_candidate_faces"),
            Any("result_faces"),
            Any("preceding_faces"),
            Any("result_face_boundary_ids"),
            Any("preceding_face_boundary_ids"),
            Any("preceding_support_face_boundary_ids"),
        ],
        "design_edge_treatment_vertex_operands" => &[
            Any("recipe_id"),
            Any("candidate_faces"),
            Any("candidate_edges"),
            Any("alternate_selector_faces"),
            Any("alternate_selector_edges"),
        ],
        "design_entity_selection_operands" => &[Any("history_id")],
        "design_extrude_selection_members" => &[Any("operand_identity_ids"), Any("history_id")],
        "design_face_operands" => &[
            Any("recipe_id"),
            Any("candidate_faces"),
            Any("candidate_edges"),
            Any("alternate_selector_faces"),
            Any("alternate_selector_edges"),
            Any("unreferenced_candidate_faces"),
            Any("alternate_selector_candidate_faces"),
            Any("past_candidate_faces"),
            Any("preceding_candidate_faces"),
            Any("changed_candidate_faces"),
            Any("resolved_active_face"),
        ],
        "design_hidden_occurrences" => &[Root("stream")],
        "design_inline_meshes" => &[Any("tessellation_id")],
        "design_mesh_features" => &[Any("tessellation_id"), Any("asset")],
        "design_parameter_companions" => &[Any("owned_recipe_ids")],
        "design_parameter_scopes" => &[
            Any("history_id"),
            Any("operand_id"),
            Any("point_native_id"),
            Any("recipe_id"),
            Any("candidate_faces"),
            Any("candidate_edges"),
            Any("alternate_selector_faces"),
            Any("alternate_selector_edges"),
            Root("form_cages"),
            Root("output_bodies"),
            Root("unbound_outputs"),
            Under("placed_occurrences", "occurrences"),
            Under("placed_occurrences", "mirror_seed"),
            Under("captured_positions", "occurrence"),
            Under("product_owner", "value"),
            Under("profile", "value"),
            Under("profile", "sketch"),
            Under("profile", "entity"),
            Under("selected", "value"),
            Under("selected", "sketch"),
            Under("selected", "entity"),
            Under("form_evidence", "direct_references"),
            Under("form_evidence", "reference_runs"),
            Under("form_evidence", "source"),
            Under("form_evidence", "reference"),
            Under("form_evidence", "value"),
            Under("form_evidence", "paths"),
            Under("form_evidence", "cage"),
        ],
        "display_poses" => &[Under("binding", "occurrence")],
        "edge_continuities" | "tolerant_edge_tails" => &[Root("edge")],
        "edge_ownerships" => &[Root("edge"), Root("owner_coedge")],
        "face_native_keys" | "face_sidedness" => &[Root("face")],
        "mesh_surface_sentinels" => &[Root("surface")],
        "sketch_derivations" => &[Any("record_id")],
        "tolerant_coedge_parameters" => &[Root("coedge")],
        "tolerant_vertex_tails" => &[Root("vertex")],
        "unknowns" => &[Root("links")],
        "vertex_ownerships" => &[Root("owning_edge"), Root("vertex")],
        "wire_topologies" => &[Root("edges"), Root("free_vertex"), Root("shell")],
        "xref_references" => &[Under("placement_source", "stream")],
        _ => &[],
    }
}

pub(crate) fn rescope_record(
    ctx: &DecodeContext<'_>,
    record: &NativeRecord,
    arena: &str,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<NativeRecord, CodecError> {
    let id = match scope(record.id()) {
        Some(renamed) => Identity::new(renamed).map_err(CodecError::malformed)?,
        None => record.identity().clone(),
    };
    rescope_record_with_id(ctx, record, arena, id, scope)
}

pub(crate) fn rescope_record_with_id(
    ctx: &DecodeContext<'_>,
    record: &NativeRecord,
    arena: &str,
    id: Identity,
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<NativeRecord, CodecError> {
    let rules = identity_fields(arena);
    if rules.is_empty() {
        return record.with_rescoped_id(ctx, id).map_err(CodecError::from);
    }
    if let Some(fields_json) = record.stored_fields_json() {
        return match rename_fields(fields_json, rules, scope)? {
            Some(renamed_fields) => record
                .with_rescoped_fields(ctx, id, renamed_fields)
                .map_err(CodecError::from),
            None => record.with_rescoped_id(ctx, id).map_err(CodecError::from),
        };
    }
    let text = record.canonical_json_view();
    let (text, depth) = rename_full(&text, id.as_str(), rules, scope)?;
    NativeRecord::from_canonical_identity(ctx, id, text, depth).map_err(CodecError::from)
}

struct Open<'t> {
    member: &'t str,
    named: bool,
}

impl Open<'_> {
    #[inline]
    fn named(open: &[Open<'_>], fields: &[FieldRule]) -> bool {
        let Some((object, holders)) = open.split_last() else {
            return false;
        };
        let member = object.member;
        fields.iter().any(|rule| match *rule {
            FieldRule::Root(name) => holders.is_empty() && name == member,
            FieldRule::Any(name) => name == member,
            FieldRule::Under(holder, name) => {
                name == member && holders.iter().any(|open| open.member == holder)
            }
        })
    }
}

#[inline]
fn scan_json_string_end(bytes: &[u8], mut at: usize) -> (usize, bool) {
    let mut has_escape = false;
    while let Some(offset) = memchr::memchr2(b'"', b'\\', &bytes[at..]) {
        let hit = at + offset;
        if bytes[hit] == b'"' {
            return (hit, has_escape);
        }
        has_escape = true;
        at = (hit + 2).min(bytes.len());
    }
    (bytes.len(), has_escape)
}

fn rename_fields(
    text: &str,
    fields: &[FieldRule],
    scope: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<String>, CodecError> {
    let bytes = text.as_bytes();
    let mut out: Option<String> = None;
    let mut copied = 0;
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
            }
            b'[' => {
                let (member, named) = open
                    .last()
                    .map_or(("", false), |holder| (holder.member, holder.named));
                open.push(Open { member, named });
            }
            b'}' | b']' => {
                open.pop();
            }
            b'"' => {
                let (end, has_escape) = scan_json_string_end(bytes, at);
                let held = text.get(start + 1..end).unwrap_or_default();
                at = (end + 1).min(bytes.len());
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
                if open.last().is_some_and(|holder| holder.named) {
                    let held = if has_escape {
                        Cow::Owned(
                            from_json_str::<String>(&text[start..at])
                                .map_err(CodecError::malformed)?,
                        )
                    } else {
                        Cow::Borrowed(held)
                    };
                    if let Some(renamed) = scope(&held) {
                        let buf = out.get_or_insert_with(|| String::with_capacity(text.len() + 32));
                        buf.push_str(&text[copied..start]);
                        push_json_str(buf, &renamed);
                        copied = at;
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(mut buf) = out {
        buf.push_str(&text[copied..]);
        Ok(Some(buf))
    } else {
        Ok(None)
    }
}

fn rename_full(
    text: &str,
    id: &str,
    fields: &[FieldRule],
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
                let (end, has_escape) = scan_json_string_end(bytes, at);
                let held = text.get(start + 1..end).unwrap_or_default();
                at = (end + 1).min(bytes.len());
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
                        let held = if has_escape {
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
                    push_json_str(&mut out, &renamed);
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
