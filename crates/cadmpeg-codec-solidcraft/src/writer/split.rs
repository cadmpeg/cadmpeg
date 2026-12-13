// SPDX-License-Identifier: Apache-2.0
//! Lower a face split by a plane to `SolidCraft` `split_face`.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::ops::body::{Kept, PieceForm, Split, SplitMethod, SplitMode, SplitTool};
use cadmpeg_ir::design::selection::{Anchor, Picks};
use cadmpeg_ir::document::CadIr;
use serde_json::Value;

use super::lower::{Lineage, SplitFaceMeta};

pub(super) fn record(
    ir: &CadIr,
    lineage: &mut Lineage,
    split: &Split,
    item: &super::lower::LoweredFeature,
    ownership: super::planes::PlaneOwnership<'_>,
) -> Result<Value, CodecError> {
    let id = item.id;
    let feature = &item.feature.id;
    let name = item.feature.name.as_deref().unwrap_or("Split");
    let suppressed = item.suppressed;
    if !split.native_options.is_empty() || !split_settings_ok(&split.source_settings) {
        return Err(refuse("has unsupported options"));
    }
    let SplitMode::ByTools {
        targets,
        tools,
        method,
        kept,
    } = &split.mode
    else {
        return Err(refuse("is not a split by tools"));
    };
    if !matches!(method, None | Some(SplitMethod::Intersect)) {
        return Err(refuse("has an unsupported method"));
    }
    if !matches!(
        kept,
        None | Some(Kept::All {
            form: None | Some(PieceForm::Faces)
        })
    ) {
        return Err(refuse("does not keep the face pieces"));
    }
    let SplitTool::Plane(tool) = tools else {
        return Err(refuse("is not split by a plane"));
    };
    let Some(targets) = targets else {
        return Err(refuse("has no target faces"));
    };
    if targets.at != Anchor::Input || targets.native.is_some() {
        return Err(refuse("has unsupported targets"));
    }
    let Picks::Named(picks) = &targets.picks else {
        return Err(refuse("has unsupported targets"));
    };
    if picks.as_slice().is_empty() {
        return Err(refuse("has no target faces"));
    }
    let mut points = Vec::new();
    let mut face_names = Vec::new();
    let mut body = None;
    for pick in picks.as_slice() {
        let face = super::references::resolve_face(ir, lineage, pick, None)?;
        match &body {
            Some(body) if body != &face.body => {
                return Err(refuse("targets faces of more than one body"));
            }
            Some(_) => {}
            None => body = Some(face.body.clone()),
        }
        points.push(face.point);
        face_names.push(face.name);
    }
    let Some(body) = body else {
        return Err(refuse("has no target faces"));
    };
    let tool = super::planes::construction_plane_ref(ir, tool, lineage, ownership)?;
    if !suppressed {
        lineage.splits.insert(
            feature.clone(),
            SplitFaceMeta {
                target_id: id,
                body: body.clone(),
                plane_origin: tool.frame.origin,
                plane_normal: tool.frame.normal,
                faces: face_names.clone(),
            },
        );
    }
    Ok(json!({
        "id": id,
        "name": name,
        "suppressed": suppressed,
        "type": "split_face",
        "faces": points,
        "face_names": face_names,
        "body": body,
        "plane": tool.plane,
    }))
}

fn split_settings_ok(settings: &cadmpeg_ir::design::options::NativeOptions) -> bool {
    settings
        .keys()
        .all(|key| key.as_str() == "f3d:extend_splitting_tool")
}

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft split {message}"))
}
