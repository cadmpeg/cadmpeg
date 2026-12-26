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
    if !split.native_options.is_empty() {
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
    if targets.at != Anchor::Input {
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
        if pick.context.is_some() || pick.domain.is_some() {
            return Err(refuse("has unsupported target context or domain"));
        }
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

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft split {message}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writer::lower::{LoweredFeature, ProducerMeta};
    use crate::writer::planes::PlaneOwnership;
    use cadmpeg_ir::design::construction::{Construction, PlaneValue};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::names::{GenerationRole, NameKind, TopoName};
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::selection::{PickTarget, SetSelection};
    use cadmpeg_ir::units::UnitVector3;
    use cadmpeg_test_support::design;

    #[test]
    fn a_plane_split_ignores_arbitrary_source_settings_but_refuses_native_options() {
        let mut ir = design::cube();
        let cylinder = design::feature_id("Cylinder");
        let mut targets: SetSelection = design::picked(PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            feature: cylinder.clone(),
            role: Some(GenerationRole::End),
            generator: None,
            index: None,
        }));
        targets.native = Some(vec!["group".to_owned()].try_into().unwrap());
        let mut split = Split {
            mode: SplitMode::ByTools {
                targets: Some(targets),
                tools: SplitTool::Plane(Box::new(Construction {
                    inputs: vec![],
                    after: vec![],
                    mode: None,
                    solution: None,
                    resolved: Some(PlaneValue {
                        origin: design::frame(UnitVector3::Z_AXIS).origin,
                        normal: UnitVector3::Y_AXIS,
                        x_axis: UnitVector3::X_AXIS,
                    }),
                    resolved_in: std::collections::BTreeMap::new(),
                })),
                method: Some(SplitMethod::Intersect),
                kept: Some(Kept::All {
                    form: Some(PieceForm::Faces),
                }),
            },
            native_options: std::collections::BTreeMap::new(),
            source_settings: std::collections::BTreeMap::new(),
        };
        design::push_feature(
            &mut ir,
            "Split",
            FeatureOperation::Split(Box::new(split.clone())),
        );
        let item = LoweredFeature {
            feature: ir.design.features[0].clone(),
            id: 2,
            suppressed: false,
            rolled_back: false,
            in_placed_container: false,
        };
        let mut lineage = Lineage::default();
        lineage.producers.insert(
            cylinder,
            ProducerMeta::PrimitiveCylinder {
                target_id: 1,
                body: "Body1".into(),
                base: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
            },
        );
        let ownership = PlaneOwnership {
            non_root_component: false,
            body_components: &std::collections::BTreeMap::new(),
        };
        let mut write = |split: &Split| record(&ir, &mut lineage, split, &item, ownership);
        let expected = write(&split).unwrap();
        split.source_settings.insert(
            cadmpeg_ir::codec_name!("test:display"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
        assert_eq!(write(&split).unwrap(), expected);
        split.native_options = std::mem::take(&mut split.source_settings);
        assert!(write(&split).is_err());
    }
}
