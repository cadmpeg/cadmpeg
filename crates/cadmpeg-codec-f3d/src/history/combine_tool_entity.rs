// SPDX-License-Identifier: Apache-2.0
//! The body of a `Combine` tool whose selection stores the Design entity of
//! that body.

use super::combine_tools::component_of_context;
use cadmpeg_f3d_native::records::bodies::by_entity::BodyRows;
use cadmpeg_f3d_native::records::feature::combine::DesignCombineToolEntity;
use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;
use cadmpeg_ir::ids::BodyId;

/// The current body whose entity the selection of `tool` stores, or why there
/// is none.
pub(crate) fn entity_body<'a>(
    stream: &str,
    tool: &DesignCombineToolEntity,
    rows: &BodyRows<'a>,
    naming_spaces: &[DesignComponentNamingSpace],
) -> Result<&'a BodyId, &'static str> {
    let row = rows
        .row(stream, u64::from(tool.body_entity_suffix))
        .ok_or("the body map names no single body for it")?;
    let component = component_of_context(Some(stream), tool.context_id.as_str(), naming_spaces)
        .ok_or("the design holds no component with its context GUID")?;
    if !component.holds_blob(row.blob_name()) {
        return Err("the body map places the body outside the component of its context GUID");
    }
    row.body
        .as_ref()
        .ok_or("the body that the body map names is not current")
}
