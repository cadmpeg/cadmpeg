// SPDX-License-Identifier: Apache-2.0
//! The roles of drawing objects by their runtime type, and the links they
//! target.

use crate::native::DrawingRecord;
use cadmpeg_core::CodecError;
use cadmpeg_ir::drawings::DrawingId;
use std::collections::HashMap;

pub(crate) struct LinkTargets {
    drawings: HashMap<String, (DrawingId, Role)>,
}

impl LinkTargets {
    pub(crate) fn new(drawings: &[DrawingRecord]) -> Result<Self, CodecError> {
        let mut targets = Self {
            drawings: HashMap::new(),
        };
        for record in drawings {
            let Some(role) = role_of(record.kind.as_str()) else {
                continue;
            };
            targets.drawings.insert(
                record.object.clone(),
                (neutral_drawing_id(&record.object)?, role),
            );
        }
        Ok(targets)
    }

    pub(crate) fn id(&self, object: &str) -> Option<&DrawingId> {
        self.drawings.get(object).map(|(id, _)| id)
    }

    pub(crate) fn drawing(&self, link: &crate::native::LinkTarget) -> Option<&(DrawingId, Role)> {
        if link.document().is_some() {
            return None;
        }
        self.drawings.get(link.object()?)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Sheet,
    Template,
    View,
    Group,
    Clip,
    Native,
}

pub(crate) fn role_of(runtime: &str) -> Option<Role> {
    match runtime {
        "TechDraw::DrawPage" | "TechDraw::DrawPagePython" => Some(Role::Sheet),
        "TechDraw::DrawTemplate"
        | "TechDraw::DrawTemplatePython"
        | "TechDraw::DrawSVGTemplate"
        | "TechDraw::DrawSVGTemplatePython"
        | "TechDraw::DrawDXFTemplate"
        | "TechDraw::DrawParametricTemplate"
        | "TechDraw::DrawParametricTemplatePython" => Some(Role::Template),
        "TechDraw::DrawViewClip" | "TechDraw::DrawViewClipPython" => Some(Role::Clip),
        "TechDraw::DrawProjGroup" => Some(Role::Group),
        "TechDraw::DrawViewPart"
        | "TechDraw::DrawViewPartPython"
        | "TechDraw::DrawViewMulti"
        | "TechDraw::DrawViewMultiPython"
        | "TechDraw::DrawViewArch"
        | "TechDraw::DrawViewDraft"
        | "TechDraw::DrawViewDraftPython"
        | "TechDraw::DrawViewSpreadsheet"
        | "TechDraw::DrawViewSpreadsheetPython"
        | "TechDraw::DrawBrokenView"
        | "TechDraw::DrawBrokenViewPython"
        | "TechDraw::DrawProjGroupItem"
        | "TechDraw::DrawViewSection"
        | "TechDraw::DrawViewSectionPython"
        | "TechDraw::DrawComplexSection"
        | "TechDraw::DrawComplexSectionPython"
        | "TechDraw::DrawViewDetail"
        | "TechDraw::DrawViewDetailPython" => Some(Role::View),
        "TechDraw::DrawView"
        | "TechDraw::DrawViewPython"
        | "TechDraw::DrawViewCollection"
        | "TechDraw::DrawHatch"
        | "TechDraw::DrawHatchPython"
        | "TechDraw::DrawGeomHatch"
        | "TechDraw::DrawGeomHatchPython"
        | "TechDraw::DrawTile"
        | "TechDraw::DrawTilePython"
        | "TechDraw::DrawTileWeld"
        | "TechDraw::DrawTileWeldPython" => Some(Role::Native),
        _ => None,
    }
}

pub(crate) fn neutral_drawing_id(object: &str) -> Result<DrawingId, CodecError> {
    DrawingId::mint(crate::native::model_id("drawing", object, "entity"))
        .map_err(CodecError::malformed)
}
