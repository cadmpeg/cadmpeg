// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchId};
use cadmpeg_ir::design::names::{NameKind, TopoName};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LoopNesting, NativeOption, Targets,
};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks, SketchRegion};

use super::parameters::{LengthValue, Parameters};
use super::{expressions, unsupported};
use crate::builder::{FcstdDocumentBuilder, FcstdPropertyValue};
use crate::writer::synthesis::value;

#[derive(Default)]
pub(super) struct Bodies {
    results: BTreeMap<FeatureId, usize>,
    containers: BTreeMap<ContainerId, usize>,
    count: usize,
}

impl Bodies {
    pub(super) fn len(&self) -> usize {
        self.count
    }

    fn cut_target(
        &self,
        targets: Option<&Targets>,
        owner: Option<&ContainerId>,
    ) -> Result<usize, CodecError> {
        let target = match targets {
            None => owner.and_then(|id| self.containers.get(id)).copied(),
            Some(Targets::All) if self.count == 1 => Some(0),
            Some(Targets::Selected(selection))
                if matches!(selection.at, Anchor::Input | Anchor::Current) =>
            {
                let Picks::Named(picks) = &selection.picks else {
                    return Err(unsupported("Cut target is unresolved"));
                };
                let [pick] = picks.as_slice() else {
                    return Err(unsupported("Cut needs one target"));
                };
                if pick.context.is_some() || pick.domain.is_some() {
                    return Err(unsupported("Cut target must be a local whole body"));
                }
                match &pick.target {
                    PickTarget::FeatureResult(id)
                    | PickTarget::Feature(id)
                    | PickTarget::Entity(TopoName::Generated {
                        kind: NameKind::Body,
                        feature: id,
                        role: None,
                        generator: None,
                        index: None,
                    }) => self.results.get(id),
                    PickTarget::ContainerResult(id) => self.containers.get(id),
                    _ => None,
                }
                .copied()
            }
            _ => None,
        };
        let index = target.ok_or_else(|| unsupported("Cut needs one resolved target body"))?;
        if owner.is_some_and(|id| self.containers.get(id) != Some(&index)) {
            return Err(unsupported("Cut target conflicts with its Body container"));
        }
        Ok(index)
    }

    pub(super) fn lower(
        &mut self,
        id: &FeatureId,
        owner: Option<&ContainerId>,
        extrude: &Extrude,
        parameters: &Parameters,
    ) -> Result<(usize, Sweep), CodecError> {
        if !matches!(extrude.output.body, Some(BodyForm::Solid)) {
            return Err(unsupported(
                "Extrude requires a solid output, without thin walls or sheets",
            ));
        }
        let (body, cut) = match &extrude.output.boolean {
            Some(Boolean::NewBody) => {
                let index = self.count;
                if owner.is_some_and(|id| self.containers.insert(id.clone(), index).is_some()) {
                    return Err(unsupported(
                        "multiple NewBody features in one Body container",
                    ));
                }
                self.count += 1;
                (index, false)
            }
            Some(Boolean::Apply {
                op: BooleanOp::Cut,
                targets,
            }) => (self.cut_target(targets.as_ref(), owner)?, true),
            _ => return Err(unsupported("Extrude requires NewBody or Cut")),
        };
        let reversed = match &extrude.direction {
            Some(ExtrudeDirection::ProfileNormal { reversed: None }) => false,
            Some(ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(reversed)),
            }) => *reversed,
            _ => {
                return Err(unsupported(
                    "Extrude requires a fixed profile-normal direction",
                ))
            }
        };
        if !matches!(extrude.origin, None | Some(ExtrudeOrigin::ProfilePlane)) {
            return Err(unsupported("Extrude origin must be the profile plane"));
        }
        if extrude.draft.is_some() {
            return Err(unsupported("Extrude draft is unsupported"));
        }
        if extrude.fit.is_some()
            || !matches!(extrude.outside, None | Some(Dimension::Literal(false)))
            || extrude.sheet_cut.is_some()
        {
            return Err(unsupported(
                "Extrude fit, outside, or sheet cut is unsupported",
            ));
        }
        // One loop has no inner wires. These selectors cannot affect the admitted profile.
        let unsupported_option =
            extrude
                .native_options
                .iter()
                .any(|(key, option)| match (key.as_str(), option) {
                    ("fcstd:InnerWireTaper", NativeOption::Integer(Dimension::Literal(0))) => false,
                    ("fcstd:FaceMakerClass", NativeOption::Text(Dimension::Literal(name))) => {
                        name.as_str() != "Part::FaceMakerUnified"
                    }
                    _ => true,
                });
        if unsupported_option || !extrude.source_settings.is_empty() {
            return Err(unsupported("Extrude has unsupported source options"));
        }
        let allow_multi_face = match extrude.loops {
            None | Some(LoopNesting::Alternate) => true,
            Some(LoopNesting::OneLevel) => false,
            _ => return Err(unsupported("Extrude loop nesting rule is unsupported")),
        };
        let length = match &extrude.span {
            Some(Span::Between { start, end }) => match (start.as_ref(), end.as_ref()) {
                (Limit::AtOrigin, Limit::Amount(amount)) => parameters.length(amount)?,
                _ => {
                    return Err(unsupported(
                        "Extrude requires one blind length from the origin",
                    ))
                }
            },
            Some(Span::Symmetric { .. }) => return Err(unsupported("symmetric Extrude span")),
            None => return Err(unsupported("missing Extrude span")),
        };
        if length.mm <= 0.0 {
            return Err(unsupported("Extrude length must be positive"));
        }
        self.results.insert(id.clone(), body);
        Ok((
            body,
            Sweep {
                length,
                reversed: reversed ^ cut,
                allow_multi_face,
            },
        ))
    }
}

pub(super) fn profile(extrude: &Extrude) -> Result<(&SketchId, Option<&SketchRegion>), CodecError> {
    let Picks::Named(picks) = &extrude.profile.picks else {
        return Err(unsupported("unresolved Extrude profile"));
    };
    let [pick] = picks.as_slice() else {
        return Err(unsupported("Extrude requires one profile region"));
    };
    if pick.context.is_some()
        || pick.domain.is_some()
        || !matches!(extrude.profile.at, Anchor::Input | Anchor::Current)
    {
        return Err(unsupported("profile needs a resolved local sketch"));
    }
    match &pick.target {
        PickTarget::Sketch(id) => Ok((id, None)),
        PickTarget::SketchRegion { sketch, region } => Ok((sketch, Some(region))),
        _ => Err(unsupported("Extrude requires a sketch or sketch region")),
    }
}

pub(super) struct Sweep {
    length: LengthValue,
    reversed: bool,
    allow_multi_face: bool,
}

impl Sweep {
    pub(super) fn emit(
        &self,
        builder: &mut FcstdDocumentBuilder,
        name: &str,
        profile: &str,
        base: Option<&str>,
        refine: Option<bool>,
    ) -> Result<(), CodecError> {
        let kind = if base.is_some() {
            "PartDesign::Pocket"
        } else {
            "PartDesign::Pad"
        };
        builder
            .add_object(name, kind)?
            .add_dependency(name, profile)?
            .add_property(
                name,
                "Profile",
                "App::PropertyLinkSub",
                vec![value(
                    "LinkSub",
                    &[("value", profile.to_owned()), ("count", "0".into())],
                    vec![],
                )],
            )?;
        if let Some(base) = base {
            builder.add_dependency(name, base)?.add_property(
                name,
                "BaseFeature",
                "App::PropertyLink",
                vec![FcstdPropertyValue::attribute("Link", "value", base)],
            )?;
        }
        for property in ["Type", "SideType"] {
            builder.add_property(
                name,
                property,
                "App::PropertyEnumeration",
                vec![FcstdPropertyValue::attribute("Integer", "value", "0")],
            )?;
        }
        for (property, flag) in [
            ("Reversed", self.reversed),
            ("AlongSketchNormal", true),
            ("UseCustomVector", false),
            ("Midplane", false),
            ("AllowMultiFace", self.allow_multi_face),
            ("Refine", refine.unwrap_or(true)),
        ] {
            builder.add_property(
                name,
                property,
                "App::PropertyBool",
                vec![FcstdPropertyValue::attribute(
                    "Bool",
                    "value",
                    flag.to_string(),
                )],
            )?;
        }
        builder.add_property(
            name,
            "Length",
            "App::PropertyLength",
            vec![FcstdPropertyValue::attribute(
                "Float",
                "value",
                self.length.mm.to_string(),
            )],
        )?;
        if let Some(expression) = &self.length.expression {
            expressions(builder, name, &[("Length".into(), expression.clone())])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_test_support::design;

    #[test]
    fn a_cut_uses_the_selected_body_and_inverts_the_profile_sense() {
        let ir = design::cube();
        let parameters = Parameters::lower(&[], &ir.design.scopes[0].definition).unwrap();
        let mut bodies = Bodies::default();
        let pad = design::extrusion(design::sketch_id("Profile"), Boolean::NewBody, 10.0);
        for (index, name) in ["First", "Second"].iter().enumerate() {
            let (body, sweep) = bodies
                .lower(&design::feature_id(name), None, &pad, &parameters)
                .unwrap();
            assert_eq!(body, index);
            assert!(!sweep.reversed);
        }
        for reversed in [false, true] {
            let mut pocket = design::extrusion(
                design::sketch_id("Bore"),
                Boolean::Apply {
                    op: BooleanOp::Cut,
                    targets: Some(Targets::Selected(design::picked(
                        PickTarget::FeatureResult(design::feature_id("First")),
                    ))),
                },
                3.0,
            );
            pocket.direction = Some(ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(reversed)),
            });
            let (body, sweep) = bodies
                .lower(
                    &design::feature_id(if reversed { "Top" } else { "Bottom" }),
                    None,
                    &pocket,
                    &parameters,
                )
                .unwrap();
            assert_eq!(body, 0);
            assert_eq!(sweep.reversed, !reversed);
        }
    }
}
