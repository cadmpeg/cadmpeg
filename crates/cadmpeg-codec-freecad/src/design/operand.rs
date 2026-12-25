// SPDX-License-Identifier: Apache-2.0
//! Operands that several operations store in one form: a profile link, a
//! section list, and the boolean a solid feature applies.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::ids::{EdgeId, FaceId};

use super::shape_copy::ReadMirror;
use super::PropertyRecord;
use crate::native::LinkTarget;

const SKETCH_CARRIERS: [&str; 8] = [
    "Profile",
    "Sketch",
    "Base",
    "Source",
    "Sections",
    "Spine",
    "Path",
    "AuxiliarySpine",
];
pub(super) const PROFILE_CARRIERS: [&str; 4] = [
    SKETCH_CARRIERS[0],
    SKETCH_CARRIERS[1],
    SKETCH_CARRIERS[2],
    SKETCH_CARRIERS[3],
];
pub(super) const SECTION_CARRIERS: [&str; 2] = [SKETCH_CARRIERS[0], SKETCH_CARRIERS[4]];
pub(super) const PATH_CARRIERS: [&str; 2] = [SKETCH_CARRIERS[5], SKETCH_CARRIERS[6]];
pub(super) const AUXILIARY_CARRIER: &str = SKETCH_CARRIERS[7];

pub(super) fn is_sketch_carrier(name: &str) -> bool {
    SKETCH_CARRIERS.contains(&name)
}

/// The profile link, resolved to the sketch or feature it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadProfile {
    Sketch(SketchId),
    Feature(FeatureId),
    /// The link property, where the target is not a sketch or a feature.
    Native(String),
    Unresolved(String),
    /// Sub-elements of `whole` that `selection` names.
    Elements {
        whole: Box<ReadProfile>,
        selection: ReadSelection,
    },
}

impl ReadProfile {
    /// The profile whose sub-elements the link names, else the profile.
    pub(super) fn whole(&self) -> &Self {
        match self {
            Self::Elements { whole, .. } => whole,
            whole => whole,
        }
    }
}

/// The boolean a solid feature applies. An additive feature that starts its
/// body is `NewBody`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadBoolean {
    NewBody,
    Join,
    Cut,
    Intersect,
}

impl ReadBoolean {
    /// Whether the feature removes material from the body it changes.
    pub(super) fn removes(self) -> bool {
        match self {
            Self::NewBody | Self::Join => false,
            Self::Cut | Self::Intersect => true,
        }
    }

    /// The boolean of a solid feature of class `kind`. `Part::` revolutions,
    /// lofts, and sweeps are not body members, so they are a new body. A
    /// groove or a subtractive feature is a cut, also where it starts the body.
    pub(super) fn of(kind: &str, starts_body: bool) -> Self {
        if matches!(kind, "Part::Revolution" | "Part::Loft" | "Part::Sweep") {
            Self::NewBody
        } else if kind.contains("Groove") || kind.contains("Subtractive") {
            Self::Cut
        } else {
            Self::additive(starts_body)
        }
    }

    /// The boolean of an additive feature.
    pub(super) fn additive(starts_body: bool) -> Self {
        if starts_body {
            Self::NewBody
        } else {
            Self::Join
        }
    }
}

/// The design object a link names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadTarget {
    Sketch {
        feature: FeatureId,
        sketch: SketchId,
    },
    Datum(FeatureId),
    Feature(FeatureId),
}

impl ReadTarget {
    pub(super) fn feature(&self) -> &FeatureId {
        match self {
            Self::Sketch { feature, .. } | Self::Datum(feature) | Self::Feature(feature) => feature,
        }
    }
}

/// One link of a selection property, to an object of this document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReadLink {
    pub(super) object: String,
    /// `None` where the object is no design object.
    pub(super) target: Option<ReadTarget>,
    pub(super) subelements: Vec<String>,
    pub(super) line: ReadLinePick,
}

/// The line that the only sub-element of an axis link selects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadLinePick {
    /// The link is no axis link, or selects no line.
    None,
    Read {
        /// The sketch line. `None` is an edge that is no single sketch line.
        entity: Option<SketchEntityId>,
        /// The axis points from the stored end of the line to its start.
        opposite: bool,
    },
    /// A circle edge, whose axis is the line.
    Circle {
        /// The axis points against the stored normal of the circle.
        opposite: bool,
    },
    /// The sub-element can name no line that the owner can use.
    Unread,
}

impl ReadLinePick {
    pub(super) fn reverse(&mut self) {
        if let Self::Read { opposite, .. } | Self::Circle { opposite } = self {
            *opposite = !*opposite;
        }
    }
}

/// A selection property: its links in stored order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReadSelection {
    pub(super) property: String,
    /// `None` is a link that names no object, or an object of another document.
    pub(super) links: Vec<Option<ReadLink>>,
}

/// A face-selection property, and the faces of the current model its
/// sub-elements name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReadFaces {
    pub(super) selection: ReadSelection,
    /// Empty where a sub-element names no face of the current model.
    pub(super) resolved: Vec<FaceId>,
}

impl ReadFaces {
    pub(super) fn unresolved(selection: ReadSelection) -> Self {
        Self {
            selection,
            resolved: Vec::new(),
        }
    }
}

/// A path property, and the edges of the current model its sub-elements name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReadPath {
    pub(super) selection: ReadSelection,
    /// Empty where a sub-element names no edge of the current model.
    pub(super) resolved: Vec<EdgeId>,
}

impl ReadPath {
    pub(super) fn unresolved(selection: ReadSelection) -> Self {
        Self {
            selection,
            resolved: Vec::new(),
        }
    }
}

/// The edges a fillet or a chamfer treats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadEdges {
    /// `UseAllEdges`: every edge of the object `Base` links.
    All(Option<ReadSelection>),
    Named {
        /// The `Base` property.
        base: ReadSelection,
        /// The `Edges` property of a Part treatment and the edge numbers it
        /// stores. Other treatments name their edges in `base`.
        numbers: Option<(String, Vec<i32>)>,
        /// Empty where an edge is no edge of the current model.
        resolved: Vec<EdgeId>,
    },
}

impl ReadEdges {
    /// The edges whose place in stored order `keep` holds for. `None` where
    /// the file does not name each edge.
    pub(super) fn filtered(&self, keep: impl Fn(usize) -> bool) -> Option<Self> {
        let Self::Named {
            base,
            numbers,
            resolved,
        } = self
        else {
            return None;
        };
        let (mut base, mut numbers) = (base.clone(), numbers.clone());
        let mut places = 0..;
        if let Some((_, numbers)) = &mut numbers {
            numbers.retain(|_| places.next().is_some_and(&keep));
        } else {
            for link in base.links.iter_mut().flatten() {
                link.subelements
                    .retain(|_| places.next().is_some_and(&keep));
            }
            base.links
                .retain(|link| !matches!(link, Some(link) if link.subelements.is_empty()));
        }
        let resolved = resolved
            .iter()
            .enumerate()
            .filter(|(place, _)| keep(*place))
            .map(|(_, edge)| edge.clone())
            .collect();
        Some(Self::Named {
            base,
            numbers,
            resolved,
        })
    }
}

/// A selection of a record whose members the current model can hold.
pub(super) enum Resolvable<'a> {
    Faces(&'a mut ReadFaces),
    Path(&'a mut ReadPath),
    Edges(&'a mut ReadEdges),
    Mirror(&'a mut ReadMirror),
}

/// Sketch ids, feature ids and dependencies, and, for a solid member of a
/// body, whether it starts the body.
pub(super) struct Links<'a> {
    pub(super) sketch_ids: &'a HashMap<&'a str, SketchId>,
    pub(super) feature_ids: &'a HashMap<&'a str, FeatureId>,
    pub(super) kinds: &'a HashMap<&'a str, &'a str>,
    pub(super) dependencies: &'a HashMap<(&'a str, &'a str), FeatureId>,
    pub(super) starts_body: Option<bool>,
}

impl Links<'_> {
    /// Whether the object is the first solid of its body.
    pub(super) fn starts(&self) -> bool {
        self.starts_body == Some(true)
    }

    /// The profile link, read from the property. A link that names nothing is
    /// `Unresolved`: the property is present, and its target is not.
    pub(super) fn profile(&self, owner: &str, properties: &[&PropertyRecord]) -> ReadProfile {
        let Some((property, target)) = super::profile_target(properties) else {
            return ReadProfile::Unresolved(owner.to_owned());
        };
        let whole = if let Some(sketch) = self.sketch_ids.get(target) {
            ReadProfile::Sketch(sketch.clone())
        } else if let Some(feature) = self.dependencies.get(&(owner, target)) {
            ReadProfile::Feature(feature.clone())
        } else {
            ReadProfile::Native(property.id.clone())
        };
        match super::scalar_link(property) {
            Some(link) => self.linked_profile(whole, property, link),
            None => whole,
        }
    }

    fn linked_profile(
        &self,
        whole: ReadProfile,
        property: &PropertyRecord,
        link: &LinkTarget,
    ) -> ReadProfile {
        let subelements = super::link_selectors(link)
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if subelements.is_empty() || link.document().is_some() {
            return whole;
        }
        let Some(object) = link.object() else {
            return whole;
        };
        let Some(target) = self.target(object) else {
            return whole;
        };
        let whole = match whole {
            ReadProfile::Sketch(_) | ReadProfile::Feature(_) => whole,
            ReadProfile::Native(_) => match &target {
                ReadTarget::Sketch { sketch, .. } => ReadProfile::Sketch(sketch.clone()),
                ReadTarget::Feature(feature) | ReadTarget::Datum(feature) => {
                    ReadProfile::Feature(feature.clone())
                }
            },
            ReadProfile::Unresolved(_) | ReadProfile::Elements { .. } => return whole,
        };
        ReadProfile::Elements {
            whole: Box::new(whole),
            selection: ReadSelection {
                property: property.id.clone(),
                links: vec![Some(ReadLink {
                    object: object.to_owned(),
                    target: Some(target),
                    subelements,
                    line: ReadLinePick::None,
                })],
            },
        }
    }

    /// The links of selection property `property`.
    pub(super) fn selection(&self, property: &PropertyRecord) -> ReadSelection {
        ReadSelection {
            property: property.id.clone(),
            links: property
                .links()
                .iter()
                .map(|link| {
                    let link = link.as_ref()?;
                    let object = link.object().filter(|_| link.document().is_none())?;
                    Some(ReadLink {
                        object: object.to_owned(),
                        target: self.target(object),
                        subelements: link
                            .subelements()
                            .iter()
                            .filter(|name| !name.is_empty())
                            .cloned()
                            .collect(),
                        line: ReadLinePick::None,
                    })
                })
                .collect(),
        }
    }

    fn target(&self, object: &str) -> Option<ReadTarget> {
        let feature = self.feature_ids.get(object)?.clone();
        Some(if let Some(sketch) = self.sketch_ids.get(object) {
            ReadTarget::Sketch {
                feature,
                sketch: sketch.clone(),
            }
        } else if self
            .kinds
            .get(object)
            .is_some_and(|kind| super::is_datum(kind))
        {
            ReadTarget::Datum(feature)
        } else {
            ReadTarget::Feature(feature)
        })
    }

    /// The `Profile` and `Sections` links, in property order then link order.
    pub(super) fn sections(&self, owner: &str, properties: &[&PropertyRecord]) -> Vec<ReadProfile> {
        let mut profiles = Vec::new();
        for property in SECTION_CARRIERS
            .iter()
            .filter_map(|name| super::property(properties, name))
        {
            for link in property.links().iter().flatten() {
                if link.document().is_some() {
                    profiles.push(ReadProfile::Native(property.id.clone()));
                    continue;
                }
                let Some(object) = link.object() else {
                    continue;
                };
                let whole = match (
                    self.sketch_ids.get(object),
                    self.dependencies.get(&(owner, object)),
                ) {
                    (Some(sketch), _) => ReadProfile::Sketch(sketch.clone()),
                    (None, Some(feature)) => ReadProfile::Feature(feature.clone()),
                    (None, None) => ReadProfile::Native(object.to_owned()),
                };
                profiles.push(self.linked_profile(whole, property, link));
            }
        }
        profiles
    }
}

/// `AllowMultiFace`, whether the faces of a profile may overlap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadMultiFace {
    /// A Part object has no such property.
    None,
    /// The file does not store it.
    Absent,
    Stored(bool),
}

impl ReadMultiFace {
    pub(super) fn stored(self) -> Option<bool> {
        match self {
            Self::None | Self::Absent => None,
            Self::Stored(allow) => Some(allow),
        }
    }
}

/// The `AllowMultiFace` of an object of class `kind`. `None` where it holds no
/// value.
pub(super) fn allow_multi(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
) -> Result<Option<ReadMultiFace>, CodecError> {
    let name = "AllowMultiFace";
    Ok(Some(if !kind.starts_with("PartDesign::") {
        ReadMultiFace::None
    } else if super::property(properties, name).is_none() {
        ReadMultiFace::Absent
    } else {
        ReadMultiFace::Stored(required!(super::bool_selector(
            ctx, properties, name, false
        )?))
    }))
}

/// The value `FaceMakerMode` stores for the face-maker class `class`.
pub(super) fn face_maker_mode(class: &str) -> u32 {
    match class {
        "Part::FaceMakerSimple" => 0,
        "Part::FaceMakerCheese" => 1,
        "Part::FaceMakerExtrusion" => 2,
        "Part::FaceMakerBullseye" => 3,
        _ => 4,
    }
}

/// The face-maker class `FaceMakerClass` stores, where it is not blank.
pub(super) fn face_maker_class(class: Option<String>) -> Option<String> {
    class.filter(|class| !class.trim().is_empty())
}
