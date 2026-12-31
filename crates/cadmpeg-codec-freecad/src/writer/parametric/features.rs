// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::names::{NameKind, TopoName};
use cadmpeg_ir::design::ops::shared::Span;
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeOption};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, LoopNesting, NativeOption, Targets,
};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks};
use cadmpeg_ir::scalar::UnitVector3;

use super::parameters::{LengthValue, Parameters};
use super::{expressions, local_settings, unsupported};
use crate::builder::{FcstdDocumentBuilder, FcstdPropertyValue};
use crate::writer::synthesis::value;

/// The index of the `PartDesign` Body that holds the stored geometry.
pub(super) const STORED_BODY: usize = 0;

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

    /// Makes the stored body the result of `id`, a feature that the stored
    /// geometry replaces, and of its Body container.
    pub(super) fn hold(&mut self, id: &FeatureId, owner: Option<&ContainerId>) {
        self.count = 1;
        self.results.insert(id.clone(), STORED_BODY);
        if let Some(owner) = owner {
            self.containers.insert(owner.clone(), STORED_BODY);
        }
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
        normal: Option<UnitVector3>,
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
        let Some(Dimension::Literal(reversed)) = extrude.normal_reversal(normal) else {
            return Err(unsupported(
                "Extrude requires a fixed profile-normal direction",
            ));
        };
        if let Some(option) = extrude.options().next() {
            return Err(unsupported(match option {
                ExtrudeOption::Origin => "Extrude origin must be the profile plane",
                ExtrudeOption::Draft => "Extrude draft is unsupported",
                ExtrudeOption::Fit | ExtrudeOption::Outside | ExtrudeOption::SheetCut => {
                    "Extrude fit, outside, or sheet cut is unsupported"
                }
            }));
        }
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
        if unsupported_option || local_settings(&extrude.source_settings).next().is_some() {
            return Err(unsupported("Extrude has unsupported source options"));
        }
        let allow_multi_face = match extrude.loops {
            None | Some(LoopNesting::Alternate) => true,
            Some(LoopNesting::OneLevel | LoopNesting::EveryLevel) => false,
            Some(LoopNesting::Independent) => {
                return Err(unsupported("Extrude loop nesting rule is unsupported"))
            }
        };
        let (length, against) = match &extrude.span {
            Some(Span::Symmetric { .. }) => return Err(unsupported("symmetric Extrude span")),
            Some(span) => {
                let (amount, against) = span.one_sided().ok_or_else(|| {
                    unsupported("Extrude requires one blind length from the origin")
                })?;
                (parameters.length(amount)?, against)
            }
            None => return Err(unsupported("missing Extrude span")),
        };
        if length.mm == 0.0 || !length.mm.is_finite() {
            return Err(unsupported("Extrude length must be nonzero"));
        }
        let (length, flipped) = if length.mm < 0.0 {
            (
                super::parameters::LengthValue {
                    mm: -length.mm,
                    expression: length.expression.map(|expr| format!("-({expr})")),
                    driven: length.driven,
                },
                true,
            )
        } else {
            (length, false)
        };
        self.results.insert(id.clone(), body);
        Ok((
            body,
            Sweep {
                length,
                reversed: reversed ^ against ^ cut ^ flipped,
                allow_multi_face,
            },
        ))
    }
}

pub(super) fn profile(extrude: &Extrude) -> Result<&PickTarget, CodecError> {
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
    Ok(&pick.target)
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
    use cadmpeg_ir::design::construction::Construction;
    use cadmpeg_ir::design::ops::shared::Limit;
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
    use cadmpeg_test_support::design;

    #[test]
    fn the_direction_defaults_to_the_normal_and_follows_the_side_of_the_span() {
        let ir = design::cube();
        let parameters =
            Parameters::lower(&[], &ir.design.scopes[0].definition, &mut Vec::new()).unwrap();
        let mut pad = design::extrusion(design::sketch_id("Profile"), Boolean::NewBody, 10.0);
        let along = pad.span.clone().expect("a span");
        let Span::Between { start, end } = along.clone() else {
            panic!("a blind span");
        };
        let turned = Span::Between {
            start: end,
            end: start,
        };
        assert!(matches!(&turned, Span::Between { end, .. } if **end == Limit::AtOrigin));
        for (stated, span, reversed) in [
            (None, along.clone(), false),
            (None, turned.clone(), true),
            (Some(true), along.clone(), true),
            (Some(true), turned, false),
        ] {
            pad.direction = stated.map(|reversed| ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(reversed)),
            });
            pad.span = Some(span);
            let (_, sweep) = Bodies::default()
                .lower(&design::feature_id("Pad"), None, &pad, None, &parameters)
                .unwrap();
            assert_eq!(sweep.reversed, reversed);
        }
        pad.direction = Some(ExtrudeDirection::Along {
            direction: Box::new(Construction::new(
                Vec::new(),
                Some(UnitVector3::Z_AXIS.negated()),
            )),
            lengths_along_normal: None,
        });
        pad.span = Some(along);
        let lower = |normal| {
            Bodies::default().lower(&design::feature_id("Pad"), None, &pad, normal, &parameters)
        };
        assert!(lower(Some(UnitVector3::Z_AXIS)).unwrap().1.reversed);
        assert!(lower(Some(UnitVector3::X_AXIS)).is_err());
    }

    #[test]
    fn a_cut_uses_the_selected_body_and_inverts_the_profile_sense() {
        let ir = design::cube();
        let parameters =
            Parameters::lower(&[], &ir.design.scopes[0].definition, &mut Vec::new()).unwrap();
        let mut bodies = Bodies::default();
        let pad = design::extrusion(design::sketch_id("Profile"), Boolean::NewBody, 10.0);
        for (index, name) in ["First", "Second"].iter().enumerate() {
            let (body, sweep) = bodies
                .lower(&design::feature_id(name), None, &pad, None, &parameters)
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
                    None,
                    &parameters,
                )
                .unwrap();
            assert_eq!(body, 0);
            assert_eq!(sweep.reversed, !reversed);
        }
    }
}
