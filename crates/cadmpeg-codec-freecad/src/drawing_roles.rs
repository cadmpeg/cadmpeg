// SPDX-License-Identifier: Apache-2.0
//! The roles of drawing objects by their runtime type, and the links they
//! target.

use crate::native::DrawingRecord;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::DrawingId;
use std::collections::HashMap;

#[derive(Default)]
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

/// Records that list each object through `Views`: clips/groups before sheets,
/// first record in document order winning within each tier.
pub(crate) fn listers(
    records: &[DrawingRecord],
    targets: &LinkTargets,
    allows: impl Fn(Role, &crate::native::LinkTarget) -> bool,
) -> HashMap<String, (DrawingId, Role)> {
    let mut out = HashMap::new();
    for sheets in [false, true] {
        for record in records {
            let Some(role) = role_of(record.kind.as_str()) else {
                continue;
            };
            if !matches!(role, Role::Group | Role::Clip | Role::Sheet)
                || (role == Role::Sheet) != sheets
            {
                continue;
            }
            let Some(own) = targets.id(&record.object) else {
                continue;
            };
            for link in record
                .relationships
                .get("Views")
                .into_iter()
                .flatten()
                .flatten()
                .filter(|link| allows(role, link))
            {
                if let Some(object) = link.object() {
                    out.entry(object.to_owned())
                        .or_insert_with(|| (own.clone(), role));
                }
            }
        }
    }
    out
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

pub(crate) struct Frames<'a> {
    drawings: std::collections::HashMap<&'a DrawingId, &'a cadmpeg_ir::drawings::Drawing>,
    listed: std::collections::HashMap<
        &'a DrawingId,
        (&'a DrawingId, Option<cadmpeg_ir::scalar::Angle>),
    >,
    sheet_scales:
        std::collections::HashMap<&'a DrawingId, Option<cadmpeg_ir::scalar::PositiveReal>>,
}

impl<'a> Frames<'a> {
    pub(crate) fn new(drawings: &'a [cadmpeg_ir::drawings::Drawing]) -> Self {
        use cadmpeg_ir::drawings::DrawingDefinition;
        use std::collections::HashMap;
        let mut listed = HashMap::new();
        for drawing in drawings {
            let items = match &drawing.definition {
                DrawingDefinition::Sheet(sheet) => &sheet.items,
                DrawingDefinition::ProjectionGroup(group) => &group.items,
                DrawingDefinition::Clip(clip) => &clip.items,
                _ => continue,
            };
            for item in items {
                listed
                    .entry(&item.drawing)
                    .or_insert((&drawing.id, item.rotation));
            }
        }
        let by_id = drawings
            .iter()
            .map(|drawing| (&drawing.id, drawing))
            .collect::<HashMap<_, _>>();
        let mut sheet_scales = HashMap::new();
        for drawing in drawings {
            cadmpeg_core::graph::follow(&drawing.id, &mut sheet_scales, |id| {
                let Some((lister, _)) = listed.get(id) else {
                    return std::ops::ControlFlow::Break(None);
                };
                match by_id.get(lister).map(|drawing| &drawing.definition) {
                    Some(DrawingDefinition::Sheet(sheet)) => {
                        std::ops::ControlFlow::Break(sheet.scale)
                    }
                    _ => std::ops::ControlFlow::Continue(*lister),
                }
            });
        }
        Self {
            drawings: by_id,
            listed,
            sheet_scales,
        }
    }

    pub(crate) fn scale(&self, id: &DrawingId) -> Option<cadmpeg_ir::scalar::PositiveReal> {
        use cadmpeg_ir::drawings::DrawingDefinition;
        let DrawingDefinition::View(view) = &self.drawings.get(id)?.definition else {
            return None;
        };
        let group = self.listed.get(id).and_then(|(lister, _)| {
            match &self.drawings.get(lister)?.definition {
                DrawingDefinition::ProjectionGroup(group) => Some(group),
                _ => None,
            }
        });
        view.scale_in_force(group, self.sheet_scales.get(id).copied().flatten())
    }

    pub(crate) fn is_upright(&self, id: &DrawingId) -> bool {
        self.listed
            .get(id)
            .is_some_and(|(_, rotation)| rotation.is_none_or(|angle| angle.get() == 0.0))
    }

    pub(crate) fn rotation(&self, id: &DrawingId) -> Option<f64> {
        self.listed
            .get(id)
            .and_then(|(_, rotation)| *rotation)
            .map(cadmpeg_ir::scalar::Angle::get)
    }
}
