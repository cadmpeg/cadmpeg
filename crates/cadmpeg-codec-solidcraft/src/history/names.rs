// SPDX-License-Identifier: Apache-2.0
//! Persistent `SolidCraft` face names as neutral topological names.
//!
//! The role strings are the ones the writer emits for an extrude, so a name
//! parsed here writes back as the same role. A split qualifier wraps the
//! parent. A trailing tie has no field once a side is stored, so it is dropped.
//! A name that is not one of these forms is left unread.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{GenerationRole, Generator, NameKind, SplitSide, TopoName};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::selection::{MemberOrder, Picked, Selection, Witness};
use serde_json::Value;

use super::make;
use super::sketch;

/// The names of the start face and the end face of an extrude that is reversed,
/// is symmetric, has a start offset, and has two sides.
pub(crate) fn extrude_caps(
    (reversed, symmetric, start_offset, two_sided): (bool, bool, bool, bool),
) -> [&'static str; 2] {
    match (start_offset, reversed) {
        (true, true) => ["cap:high", "cap:low"],
        (true, false) => ["cap:low", "cap:high"],
        (false, _) => {
            let start = match (symmetric, two_sided, reversed) {
                (true, _, _) | (_, true, false) => "bottom",
                (false, true, true) => "top",
                (false, false, _) => "start",
            };
            [start, if reversed { "bottom" } else { "top" }]
        }
    }
}

pub(super) struct ExtrudeFace {
    start: &'static str,
    end: &'static str,
    sketch: Option<u64>,
}

impl ExtrudeFace {
    fn new(flags: (bool, bool, bool, bool), sketch: u64) -> Self {
        let [start, end] = extrude_caps(flags);
        Self {
            start,
            end,
            sketch: Some(sketch),
        }
    }

    fn role(&self, name: &str) -> Option<GenerationRole> {
        match (name == self.start, name == self.end) {
            (true, false) => Some(GenerationRole::Start),
            (false, true) => Some(GenerationRole::End),
            _ if self.sketch.is_none() && name == "side" => Some(GenerationRole::Side),
            _ => None,
        }
    }
}

pub(super) fn extrude_face(record: &Value, operation: &FeatureOperation) -> Option<ExtrudeFace> {
    if let FeatureOperation::Primitive(primitive) = operation {
        if matches!(
            primitive.shape,
            cadmpeg_ir::design::ops::swept::PrimitiveShape::Cylinder { .. }
        ) {
            return Some(ExtrudeFace {
                start: "bottom",
                end: "top",
                sketch: None,
            });
        }
        return None;
    }
    let FeatureOperation::Extrude(extrude) = operation else {
        return None;
    };
    let sketch = record.get("sketch")?.as_u64()?;
    let symmetric = matches!(extrude.span, Some(Span::Symmetric { .. }));
    let two_sided = matches!(
        &extrude.span,
        Some(Span::Between { start, end })
            if matches!(start.as_ref(), Limit::Amount(_))
                && matches!(end.as_ref(), Limit::Amount(_))
    );
    let reversed = !symmetric
        && matches!(
            extrude.direction,
            Some(ExtrudeDirection::ProfileNormal {
                reversed: Some(Dimension::Literal(true)),
            })
        );
    let start_offset = matches!(
        extrude.origin,
        Some(cadmpeg_ir::design::ops::swept::ExtrudeOrigin::Offset(_))
    );
    Some(ExtrudeFace::new(
        (reversed, symmetric, start_offset, two_sided),
        sketch,
    ))
}

#[derive(Clone, Copy)]
pub(super) struct FaceCatalog<'a> {
    pub(super) faces: &'a BTreeMap<u64, ExtrudeFace>,
    pub(super) order: &'a BTreeMap<u64, usize>,
    pub(super) bodies: &'a super::bind::BodyNames,
}

/// Owned persistent-name catalog retained from the decoded history so cached
/// body face names can be entered into `design.names` and evaluation deltas
/// using the exact same parser as feature picks.
#[derive(Default)]
pub(crate) struct FaceNameCatalog {
    faces: BTreeMap<u64, ExtrudeFace>,
    order: BTreeMap<u64, usize>,
    bodies: super::bind::BodyNames,
}

impl FaceNameCatalog {
    pub(super) fn new(
        faces: BTreeMap<u64, ExtrudeFace>,
        order: BTreeMap<u64, usize>,
        bodies: super::bind::BodyNames,
    ) -> Self {
        Self {
            faces,
            order,
            bodies,
        }
    }

    pub(crate) fn parse_face(&self, name: &str) -> Option<TopoName> {
        parse_face(
            name,
            FaceCatalog {
                faces: &self.faces,
                order: &self.order,
                bodies: &self.bodies,
            },
        )
    }
}

/// How a stored name of one kind of element reads.
pub(super) type Parse = fn(&str, FaceCatalog<'_>) -> Option<TopoName>;

/// The edge between the two faces that `name` lists.
pub(super) fn parse_edge(name: &str, catalog: FaceCatalog<'_>) -> Option<TopoName> {
    let (first, second) = name.split_once('|')?;
    let faces = BTreeSet::from([parse_face(first, catalog)?, parse_face(second, catalog)?]);
    (faces.len() == 2).then_some(TopoName::Bounded {
        faces,
        ends: BTreeSet::new(),
        index: None,
    })
}

pub(super) fn parse_face(name: &str, catalog: FaceCatalog<'_>) -> Option<TopoName> {
    let body = trailing_tie(name).0;
    if let Some((stem, items)) = peel_qualifiers(body) {
        let mut parsed = parse_face(stem, catalog)?;
        let mut markers = Vec::new();
        for item in items {
            let (feature, side) = split_marker(item)?;
            let index = *catalog.order.get(&feature)?;
            markers.push((index, feature, side));
        }
        markers.sort_by_key(|(index, _, _)| *index);
        for (_, feature, side) in markers {
            parsed = TopoName::Split {
                feature: Some(make::feature_id(&feature.to_string())),
                from: Box::new(parsed),
                piece: None,
                side: Some(side),
            };
        }
        return Some(parsed);
    }
    generated(body, catalog.faces).or_else(|| body_face(body, catalog.bodies))
}

pub(super) fn face_selection(
    plane: &Value,
    catalog: FaceCatalog<'_>,
) -> Option<Selection<cadmpeg_ir::design::selection::Ordered>> {
    let face = face_record(plane)?;
    let name = face
        .pointer("/anchor/target/name")
        .and_then(Value::as_str)
        .or_else(|| face.get("name").and_then(Value::as_str))?;
    let mut pick = Picked::new(cadmpeg_ir::design::selection::PickTarget::Entity(
        parse_face(name, catalog)?,
    ));
    let point = face
        .pointer("/anchor/target/point")
        .filter(|point| !point.is_null())
        .or_else(|| face.get("at").filter(|point| !point.is_null()));
    if let Some(point) = point.and_then(|point| sketch::numbers3(Some(point))) {
        pick.witness = Some(Witness {
            point: make::point3(point),
            ..Witness::default()
        });
    }
    make::selection(vec![pick])
}

/// The picks at `points`, each of the element that its name in `names` states.
/// Each pick keeps its name, whose trailing tie the parsed name does not hold.
pub(super) fn picks<O: MemberOrder>(
    names: &Value,
    points: &Value,
    catalog: FaceCatalog<'_>,
    parse: Parse,
) -> Option<Selection<O>> {
    let names = names.as_array()?;
    let points = points.as_array()?;
    if names.is_empty() || names.len() != points.len() {
        return None;
    }
    let mut picks = Vec::new();
    let mut has_entity = false;
    for (name, point) in names.iter().zip(points) {
        let Some(name_str) = name.as_str() else {
            let mut pick =
                Picked::new(cadmpeg_ir::design::selection::PickTarget::Native { within: None });
            pick.native = make::native_name(&name.to_string());
            picks.push(pick);
            continue;
        };
        let witness = sketch::numbers3(Some(point))
            .and_then(make::point3)
            .map(|point| Witness {
                point: Some(point),
                ..Witness::default()
            });
        let target = match (parse(name_str, catalog), witness.is_some()) {
            (Some(entity), true) => {
                has_entity = true;
                cadmpeg_ir::design::selection::PickTarget::Entity(entity)
            }
            _ => cadmpeg_ir::design::selection::PickTarget::Native { within: None },
        };
        let mut pick = Picked::new(target);
        pick.native = make::native_name(name_str);
        pick.witness = witness;
        picks.push(pick);
    }
    has_entity.then(|| make::selection(picks)).flatten()
}

fn face_record(plane: &Value) -> Option<&Value> {
    match plane.get("type")?.as_str()? {
        "face" => Some(plane),
        "flipped" => {
            let base = plane.get("base")?;
            (base.get("type")?.as_str()? == "face").then_some(base)
        }
        _ => None,
    }
}

fn generated(name: &str, faces: &BTreeMap<u64, ExtrudeFace>) -> Option<TopoName> {
    let rest = name.strip_prefix('F')?;
    let (id, role) = rest.split_once(':')?;
    let id: u64 = id.parse().ok()?;
    let face = faces.get(&id)?;
    let (role, generator) = if let Some(curve) = role.strip_prefix("side:") {
        if curve.is_empty()
            || curve
                .chars()
                .any(|c| matches!(c, '#' | '[' | ']' | ',' | ':'))
        {
            return None;
        }
        let sketch = face.sketch?;
        (
            GenerationRole::Side,
            Some(Generator::SketchEntity(make::entity_id(&format!(
                "{sketch}:{curve}"
            )))),
        )
    } else {
        (face.role(role)?, None)
    };
    Some(TopoName::Generated {
        kind: NameKind::Face,
        feature: make::feature_id(&id.to_string()),
        role: Some(role),
        generator,
        index: None,
    })
}

/// A face name of the form `<body_name>:face:<n>`, resolved through the unique
/// unsplit maker feature of `<body_name>`.
fn body_face(name: &str, bodies: &super::bind::BodyNames) -> Option<TopoName> {
    let (body_name, index) = name.rsplit_once(":face:")?;
    if body_name.is_empty() || index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let index: u32 = index.parse().ok()?;
    let feature = bodies.maker(body_name)?;
    Some(TopoName::Generated {
        kind: NameKind::Face,
        feature: make::feature_id(&feature.to_string()),
        role: None,
        generator: None,
        index: Some(index),
    })
}

fn split_marker(item: &str) -> Option<(u64, SplitSide)> {
    let rest = item.strip_prefix('F')?;
    let (id, role) = rest.split_once(":split:")?;
    if id.contains(':') {
        return None;
    }
    let side = match role {
        "+" => SplitSide::Positive,
        "-" => SplitSide::Negative,
        "in" => SplitSide::Inside,
        "out" => SplitSide::Outside,
        "left" => SplitSide::Left,
        "right" => SplitSide::Right,
        _ => return None,
    };
    Some((id.parse().ok()?, side))
}

pub(crate) fn trailing_tie(name: &str) -> (&str, Option<&str>) {
    let Some(index) = name.rfind('#') else {
        return (name, None);
    };
    let Some(digits) = index.checked_add(1).and_then(|start| name.get(start..)) else {
        return (name, None);
    };
    if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        match name.get(..index) {
            Some(stem) => (stem, Some(digits)),
            None => (name, None),
        }
    } else {
        (name, None)
    }
}

/// The parent of a split piece and its qualifiers. `None` where `name` has no
/// qualifier or its brackets do not match.
pub(crate) fn peel_qualifiers(name: &str) -> Option<(&str, Vec<&str>)> {
    let name = trailing_tie(name).0;
    if !name.ends_with(']') {
        return None;
    }
    let open = name.rfind("#[")?;
    let stem = name.get(..open).filter(|stem| !stem.is_empty())?;
    let inner = name.get(open.checked_add(2)?..name.len().checked_sub(1)?)?;
    let items = split_items(inner)?;
    (!items.is_empty()).then_some((stem, items))
}

fn split_items(inner: &str) -> Option<Vec<&str>> {
    let mut items = Vec::new();
    let (mut depth, mut parens, mut start) = (0_usize, 0_usize, 0_usize);
    for (index, byte) in inner.bytes().enumerate() {
        match byte {
            b'[' => depth = depth.checked_add(1)?,
            b']' => depth = depth.checked_sub(1)?,
            b'(' => parens = parens.checked_add(1)?,
            b')' => parens = parens.checked_sub(1)?,
            b',' if depth == 0 && parens == 0 => {
                let item = inner.get(start..index).filter(|item| !item.is_empty())?;
                items.push(item);
                start = index.checked_add(1)?;
            }
            _ => {}
        }
    }
    if depth != 0 || parens != 0 {
        return None;
    }
    let item = inner.get(start..).filter(|item| !item.is_empty())?;
    items.push(item);
    Some(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(flags: (bool, bool, bool, bool)) -> ExtrudeFace {
        ExtrudeFace::new(flags, 1)
    }

    fn face_catalog<'a>(
        faces: &'a BTreeMap<u64, ExtrudeFace>,
        order: &'a BTreeMap<u64, usize>,
        bodies: &'a crate::history::bind::BodyNames,
    ) -> FaceCatalog<'a> {
        FaceCatalog {
            faces,
            order,
            bodies,
        }
    }

    fn timeline(ids: &[u64]) -> BTreeMap<u64, usize> {
        ids.iter()
            .copied()
            .enumerate()
            .map(|(index, id)| (id, index))
            .collect()
    }

    #[test]
    fn split_pieces_wrap_the_parent_and_drop_a_tie() {
        let mut faces = BTreeMap::new();
        faces.insert(2, face((false, false, false, false)));
        let order = timeline(&[2, 4, 6]);
        let bodies = crate::history::bind::BodyNames::default();
        let catalog = face_catalog(&faces, &order, &bodies);
        let name = parse_face("F2:top#[F4:split:+,F6:split:-]#2", catalog).unwrap();
        let TopoName::Split {
            feature,
            from,
            piece,
            side,
        } = name
        else {
            panic!("outer split");
        };
        assert_eq!(side, Some(SplitSide::Negative));
        assert_eq!(piece, None);
        assert_eq!(feature.unwrap().as_str(), "solidcraft:design:feature#6");
        let TopoName::Split {
            feature,
            side,
            from,
            ..
        } = *from
        else {
            panic!("inner split");
        };
        assert_eq!(side, Some(SplitSide::Positive));
        assert_eq!(feature.unwrap().as_str(), "solidcraft:design:feature#4");
        let TopoName::Generated { role, .. } = *from else {
            panic!("parent");
        };
        assert_eq!(role, Some(GenerationRole::End));
        let nested = parse_face("F2:top#[F4:split:+]#[F6:split:-]", catalog).unwrap();
        let TopoName::Split {
            feature,
            from,
            side,
            ..
        } = nested
        else {
            panic!("nested outer");
        };
        assert_eq!(side, Some(SplitSide::Negative));
        assert_eq!(feature.unwrap().as_str(), "solidcraft:design:feature#6");
        let TopoName::Split { side, .. } = *from else {
            panic!("nested inner");
        };
        assert_eq!(side, Some(SplitSide::Positive));
        let later = timeline(&[4, 10]);
        let lexical = parse_face(
            "F2:top#[F10:split:-,F4:split:+]",
            face_catalog(&faces, &later, &bodies),
        )
        .unwrap();
        let TopoName::Split {
            feature,
            side,
            from,
            ..
        } = lexical
        else {
            panic!("lexical outer");
        };
        assert_eq!(side, Some(SplitSide::Negative));
        assert_eq!(feature.unwrap().as_str(), "solidcraft:design:feature#10");
        let TopoName::Split { feature, side, .. } = *from else {
            panic!("lexical inner");
        };
        assert_eq!(side, Some(SplitSide::Positive));
        assert_eq!(feature.unwrap().as_str(), "solidcraft:design:feature#4");
        assert!(parse_face("F2:top#[F4:split:+,F8:split:-]", catalog).is_none());
        assert!(parse_face("F2:top#[F4:adjacent]", catalog).is_none());
        let side = parse_face("F2:side:c1", catalog).unwrap();
        let TopoName::Generated {
            role,
            generator: Some(Generator::SketchEntity(entity)),
            ..
        } = side
        else {
            panic!("side");
        };
        assert_eq!(role, Some(GenerationRole::Side));
        assert_eq!(entity.as_str(), "solidcraft:design:sketch-entity#1%3Ac1");
        assert_eq!(
            peel_qualifiers("F2:top#[fn(a,b),F4:split:+]"),
            Some(("F2:top", vec!["fn(a,b)", "F4:split:+"]))
        );
    }
}
