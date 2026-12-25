// SPDX-License-Identifier: Apache-2.0
//! Persistent `SolidCraft` face names as neutral topological names.
//!
//! The role strings are the ones the writer emits for an extrude, so a name
//! parsed here writes back as the same role. A split qualifier wraps the
//! parent. A trailing tie has no field once a side is stored, so it is dropped.
//! A name that is not one of these forms is left unread.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{GenerationRole, Generator, NameKind, SplitSide, TopoName};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::selection::{MemberOrder, Picked, Selection, Witness};
use serde_json::Value;

use super::make;
use super::sketch;

/// The cap names and sketch of one decoded extrude, matching the written record.
pub(super) struct ExtrudeFace {
    start: &'static str,
    end: &'static str,
    sketch: u64,
}

impl ExtrudeFace {
    fn new(flags: (bool, bool, bool, bool), sketch: u64) -> Self {
        let (reversed, symmetric, start_offset, two_sided) = flags;
        let start = if start_offset {
            if reversed {
                "cap:high"
            } else {
                "cap:low"
            }
        } else if symmetric {
            "bottom"
        } else if two_sided {
            if reversed {
                "top"
            } else {
                "bottom"
            }
        } else {
            "start"
        };
        let end = if start_offset {
            if reversed {
                "cap:low"
            } else {
                "cap:high"
            }
        } else if reversed {
            "bottom"
        } else {
            "top"
        };
        Self { start, end, sketch }
    }

    fn role(&self, name: &str) -> Option<GenerationRole> {
        match (name == self.start, name == self.end) {
            (true, false) => Some(GenerationRole::Start),
            (false, true) => Some(GenerationRole::End),
            _ => None,
        }
    }
}

/// The face catalog entry of a decoded extrude.
pub(super) fn extrude_face(record: &Value, operation: &FeatureOperation) -> Option<ExtrudeFace> {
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

/// Extrude faces decoded so far, and each feature's place in the timeline.
///
/// A split bracket is a sorted set, so the text order is not the order the
/// splits were applied. `order` is the timeline index of each feature id.
#[derive(Clone, Copy)]
pub(super) struct FaceCatalog<'a> {
    pub(super) faces: &'a BTreeMap<u64, ExtrudeFace>,
    pub(super) order: &'a BTreeMap<u64, usize>,
}

/// The neutral name of a `SolidCraft` face name, when it is one this decoder stores.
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
        // The earliest split wraps the base face. The latest split is outermost.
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
    generated(body, catalog.faces)
}

/// The face a sketch plane names, as one coincident pick.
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

/// Named face picks of a split, when every name parses and every face has a point.
pub(super) fn face_picks<O: MemberOrder>(
    names: &Value,
    points: &Value,
    catalog: FaceCatalog<'_>,
) -> Option<Selection<O>> {
    let names = names.as_array()?;
    let points = points.as_array()?;
    if names.is_empty() || names.len() != points.len() {
        return None;
    }
    let mut picks = Vec::new();
    for (name, point) in names.iter().zip(points) {
        let mut pick = Picked::new(cadmpeg_ir::design::selection::PickTarget::Entity(
            parse_face(name.as_str()?, catalog)?,
        ));
        let at = sketch::numbers3(Some(point))?;
        pick.witness = Some(Witness {
            point: Some(make::point3(at)?),
            ..Witness::default()
        });
        picks.push(pick);
    }
    make::selection(picks)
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
        (
            GenerationRole::Side,
            Some(Generator::SketchEntity(make::entity_id(&format!(
                "{}:{curve}",
                face.sketch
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

/// Splits the `#<digits>` tie suffix from a topology name.
pub(crate) fn trailing_tie(name: &str) -> (&str, Option<&str>) {
    let Some(index) = name.rfind('#') else {
        return (name, None);
    };
    let digits = &name[index + 1..];
    if !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()) {
        (&name[..index], Some(digits))
    } else {
        (name, None)
    }
}

fn peel_qualifiers(name: &str) -> Option<(&str, Vec<&str>)> {
    let name = trailing_tie(name).0;
    if !name.ends_with(']') {
        return None;
    }
    let open = name.rfind("#[")?;
    let stem = name.get(..open).filter(|stem| !stem.is_empty())?;
    let inner = name.get(open + 2..name.len() - 1)?;
    let items = split_items(inner)?;
    (!items.is_empty()).then_some((stem, items))
}

fn split_items(inner: &str) -> Option<Vec<&str>> {
    let mut items = Vec::new();
    let (mut depth, mut start) = (0_usize, 0_usize);
    for (index, byte) in inner.bytes().enumerate() {
        match byte {
            b'[' => depth = depth.checked_add(1)?,
            b']' => depth = depth.checked_sub(1)?,
            b',' if depth == 0 => {
                let item = inner.get(start..index).filter(|item| !item.is_empty())?;
                items.push(item);
                start = index.checked_add(1)?;
            }
            _ => {}
        }
    }
    if depth != 0 {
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

    #[test]
    fn cap_roles_are_unambiguous_and_round_trip() {
        let flags = [false, true];
        for reversed in flags {
            for symmetric in flags {
                for start_offset in flags {
                    for two_sided in flags {
                        // A symmetric extrude is written with direction
                        // `symmetric`, so its reversed flag is clear.
                        if symmetric && reversed && !start_offset {
                            continue;
                        }
                        let face = face((reversed, symmetric, start_offset, two_sided));
                        assert_ne!(face.start, face.end);
                        assert_eq!(face.role(face.start), Some(GenerationRole::Start));
                        assert_eq!(face.role(face.end), Some(GenerationRole::End));
                    }
                }
            }
        }
    }

    fn face_catalog<'a>(
        faces: &'a BTreeMap<u64, ExtrudeFace>,
        order: &'a BTreeMap<u64, usize>,
    ) -> FaceCatalog<'a> {
        FaceCatalog { faces, order }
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
        let catalog = face_catalog(&faces, &order);
        // One bracket is lexical. F4 was applied before F6, so F6 is outermost.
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
        // F10 sorts before F4 in the bracket, and F4 is still the earlier split.
        let later = timeline(&[4, 10]);
        let lexical = parse_face(
            "F2:top#[F10:split:-,F4:split:+]",
            face_catalog(&faces, &later),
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
    }
}
