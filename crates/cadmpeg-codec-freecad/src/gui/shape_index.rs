// SPDX-License-Identifier: Apache-2.0
//! The bodies and indexed subelements of the displayed shapes.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::index::FastBuildHasher;

use super::GuiSources;
use crate::brep::ShapePayloadMeta;
use crate::native::PropertyRecord;
use crate::topology_transfer::TopologyOccurrence;

/// Retiring a shape removes its bindings but leaves the appearance
/// definitions in the model. Uniform styles only need to know which
/// subshape kinds the text shape table holds. Indexed styles also need
/// the placement-aware source indices, since one shape can occur more
/// than once. Read those locally without retaining geometry or states.
pub(super) fn unbound_topology(
    ctx: &DecodeContext<'_>,
    sources: &GuiSources<'_, '_>,
    property: &PropertyRecord,
    indexed: bool,
) -> Result<HashMap<&'static str, usize>, CodecError> {
    let mut counts = HashMap::new();
    let Some(name) = crate::brep::direct_shape_entry(ctx, property)? else {
        return Ok(counts);
    };
    let Some(&view) = sources.entries.get(&name) else {
        return Ok(counts);
    };
    if !indexed && !name.to_ascii_lowercase().ends_with(".bin") {
        let bytes = view.window();
        if let Some(start) = cadmpeg_core::bytes::find(bytes, b"TShapes") {
            for token in bytes[start..].split(u8::is_ascii_whitespace) {
                let kind = match token {
                    b"Fa" => "Face",
                    b"Ed" => "Edge",
                    b"Ve" => "Vertex",
                    _ => continue,
                };
                counts.insert(kind, 1);
                if counts.len() == 3 {
                    break;
                }
            }
        }
        return Ok(counts);
    }
    let payload = crate::brep::parse_shape_payload(&name, view.window())?;
    let Some(tables) = crate::brep::Tables::from_shape(&payload) else {
        return Ok(counts);
    };
    match placed_counts(ctx, tables) {
        Ok(counts) => Ok(counts),
        Err(crate::brep::location_identity::LocationIdentityError::Decode(error)) => Err(error),
        // The full topology transfer also withholds a shape whose placements
        // exceed the location identity bound.
        Err(crate::brep::location_identity::LocationIdentityError::Bounded) => Ok(counts),
    }
}

/// A color index names a shape at a location. Walk those pairs directly
/// without emitting intermediate bodies, surfaces or appearance bindings.
fn placed_counts(
    ctx: &DecodeContext<'_>,
    tables: crate::brep::Tables<'_>,
) -> Result<HashMap<&'static str, usize>, crate::brep::location_identity::LocationIdentityError> {
    use crate::brep::location_identity::LocationIdentity;
    use crate::brep::TextShapeKind;
    use std::rc::Rc;

    let locations = tables.location_identities(ctx)?;
    let mut counts = HashMap::new();
    let mut visited = HashSet::new();
    let mut stack = vec![(tables.roots.iter(), Rc::new(LocationIdentity::identity()))];
    while let Some((uses, parent)) = stack.last_mut() {
        let Some(child) = uses.next() else {
            stack.pop();
            continue;
        };
        let local = locations
            .get(usize::from(child.location))
            .ok_or_else(|| CodecError::malformed("missing display location"))?;
        let placement = if local.term_count() == 0 {
            Rc::clone(parent)
        } else {
            Rc::new(parent.compose(ctx, local)?)
        };
        if !visited.insert((child.shape, Rc::clone(&placement))) {
            continue;
        }
        ctx.charge_entities(1, "read FreeCAD display occurrence")?;
        let shape = tables.tshapes.resolve(child.shape)?;
        stack.push((shape.children.iter(), placement));
        let kind = match shape.kind() {
            TextShapeKind::Vertex => "Vertex",
            TextShapeKind::Edge => "Edge",
            TextShapeKind::Face => "Face",
            _ => continue,
        };
        *counts.entry(kind).or_default() += 1;
    }
    Ok(counts)
}

impl GuiLookups<'_, '_> {
    pub(super) fn unbound_count(&self, owner: &str, kind: &str) -> usize {
        self.unbound
            .get(owner)
            .and_then(|counts| counts.get(kind))
            .copied()
            .unwrap_or(0)
    }
}

pub(super) struct GuiLookups<'s, 'i> {
    pub(super) unbound: HashMap<&'s str, HashMap<&'static str, usize>>,
    pub(super) shapes: ShapeIndex<'s>,
    pub(super) topology: TopologyIndex<'i>,
}

pub(super) struct ShapeIndex<'s> {
    shape_properties: HashMap<&'s str, Vec<&'s PropertyRecord>>,
    payloads: HashMap<&'s str, Vec<&'s ShapePayloadMeta>>,
    occurrences: HashMap<(&'s str, &'s str), Vec<&'s TopologyOccurrence>, FastBuildHasher>,
}

impl<'s> ShapeIndex<'s> {
    pub(super) fn new(
        properties: &'s [PropertyRecord],
        payloads: &'s [ShapePayloadMeta],
        occurrences: &'s [TopologyOccurrence],
    ) -> Self {
        let mut index = Self {
            shape_properties: HashMap::new(),
            payloads: HashMap::new(),
            occurrences: HashMap::with_capacity_and_hasher(
                occurrences.len(),
                FastBuildHasher::default(),
            ),
        };
        for property in properties
            .iter()
            .filter(|property| property.name == "Shape")
        {
            index
                .shape_properties
                .entry(property.owner.as_str())
                .or_default()
                .push(property);
        }
        for payload in payloads {
            index
                .payloads
                .entry(payload.property.as_str())
                .or_default()
                .push(payload);
        }
        for occurrence in occurrences {
            index
                .occurrences
                .entry((occurrence.property.as_str(), occurrence.indexed_name))
                .or_default()
                .push(occurrence);
        }
        index
    }

    /// Whether the displayed `Shape` of `object_id` has a parsed payload.
    pub(super) fn holds_payload(&self, object_id: &str) -> Result<bool, CodecError> {
        Ok(displayed_shape_payload(object_id, self)?.is_some())
    }
}

pub(super) struct TopologyIndex<'i> {
    pub(super) bodies: IdIndex<'i>,
    pub(super) faces: IdIndex<'i>,
    pub(super) edges: IdIndex<'i>,
    pub(super) vertices: IdIndex<'i>,
}

impl<'i> TopologyIndex<'i> {
    pub(super) fn new(ir: &'i CadIr) -> Self {
        Self {
            bodies: IdIndex::new(ir.geometry.bodies.iter().map(|body| body.id.as_str())),
            faces: IdIndex::new(ir.geometry.faces.iter().map(|face| face.id.as_str())),
            edges: IdIndex::new(ir.geometry.edges.iter().map(|edge| edge.id.as_str())),
            vertices: IdIndex::new(ir.geometry.vertices.iter().map(|vertex| vertex.id.as_str())),
        }
    }
}

/// Arena positions by id, and by native id key for payload-prefix queries.
pub(super) struct IdIndex<'i> {
    first: HashMap<&'i str, usize, FastBuildHasher>,
    keys: Vec<(&'i str, usize)>,
}

impl<'i> IdIndex<'i> {
    fn new(ids: impl Iterator<Item = &'i str>) -> Self {
        let mut first =
            HashMap::with_capacity_and_hasher(ids.size_hint().0, FastBuildHasher::default());
        let mut keys = Vec::with_capacity(ids.size_hint().0);
        for (index, id) in ids.enumerate() {
            first.entry(id).or_insert(index);
            keys.push((crate::native::id_key(id), index));
        }
        keys.sort_unstable();
        Self { first, keys }
    }

    pub(super) fn position(&self, id: &str) -> Option<usize> {
        self.first.get(id).copied()
    }

    /// Positions, in arena order, of the entities whose key extends a payload key with `:`.
    pub(super) fn under(&self, payload_ids: &[&str]) -> Vec<usize> {
        let mut positions = Vec::new();
        for payload_id in payload_ids {
            let payload_key = crate::native::id_key(payload_id);
            let start = self.keys.partition_point(|(key, _)| *key < payload_key);
            positions.extend(
                self.keys[start..]
                    .iter()
                    .take_while(|(key, _)| key.starts_with(payload_key))
                    .filter(|(key, _)| key[payload_key.len()..].starts_with(':'))
                    .map(|(_, index)| *index),
            );
        }
        positions.sort_unstable();
        positions.dedup();
        positions
    }
}

pub(crate) fn select_shape_bodies<'a>(
    ir: &CadIr,
    payload_ids: impl IntoIterator<Item = &'a str>,
) -> Vec<cadmpeg_ir::ids::BodyId> {
    let bodies = IdIndex::new(ir.geometry.bodies.iter().map(|body| body.id.as_str()));
    bodies_under(&bodies, ir, payload_ids)
}

/// The bodies of each payload, from `bodies`, the index of `ir`'s body arena.
pub(super) fn bodies_under<'p>(
    bodies: &IdIndex<'_>,
    ir: &CadIr,
    payload_ids: impl IntoIterator<Item = &'p str>,
) -> Vec<cadmpeg_ir::ids::BodyId> {
    let mut body_ids = Vec::new();
    for payload_id in payload_ids {
        for index in bodies.under(&[payload_id]) {
            body_ids.push(ir.geometry.bodies[index].id.clone());
        }
    }
    body_ids
}

pub(super) fn displayed_shape_payload<'s>(
    object_id: &str,
    shapes: &ShapeIndex<'s>,
) -> Result<Option<&'s ShapePayloadMeta>, CodecError> {
    let Some(shape_properties) = shapes.shape_properties.get(object_id) else {
        return Ok(None);
    };
    let [property] = shape_properties.as_slice() else {
        return Err(CodecError::malformed(format_args!(
            "object {object_id} has multiple Shape properties"
        )));
    };
    match shapes
        .payloads
        .get(property.id.as_str())
        .map_or(&[][..], Vec::as_slice)
    {
        [] => Ok(None),
        [payload] => Ok(Some(payload)),
        _ => Err(CodecError::malformed(format_args!(
            "Shape property {} has multiple payloads",
            property.id
        ))),
    }
}

pub(super) fn displayed_shape_topology<'s>(
    object_id: &str,
    shapes: &ShapeIndex<'s>,
    indexed_name: &str,
) -> Result<Vec<Vec<&'s str>>, CodecError> {
    let Some(payload) = displayed_shape_payload(object_id, shapes)? else {
        return Ok(Vec::new());
    };
    let mut indexed = BTreeMap::<usize, Vec<&str>>::new();
    for occurrence in shapes
        .occurrences
        .get(&(payload.property.as_str(), indexed_name))
        .into_iter()
        .flatten()
    {
        indexed
            .entry(occurrence.source_index)
            .or_default()
            .push(&occurrence.topology_id);
    }
    if indexed.keys().copied().ne(1..=indexed.len()) {
        return Ok(Vec::new());
    }
    Ok(indexed.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::{displayed_shape_topology, select_shape_bodies, IdIndex, ShapeIndex};
    use crate::brep::ShapePayloadMeta;
    use crate::native::{PropertyFamily, PropertyRecord};

    fn shape_property(id: &str) -> PropertyRecord {
        PropertyRecord {
            id: id.into(),
            owner: "object".into(),
            name: "Shape".into(),
            type_name: "Part::PropertyPartShape".into(),
            family: PropertyFamily::Geometry,
            status: None,
            body: crate::native::PropertyBody::Persisted {
                values: Vec::new(),
                links: Vec::new(),
                side_entries: Vec::new(),
                dynamic: None,
            },
            order: 0,
            xml: crate::native::RetainedXml::from_text("<Property/>".into(), 0).unwrap(),
        }
    }

    fn shape_payload(id: &str, property: &str) -> ShapePayloadMeta {
        ShapePayloadMeta {
            id: id.into(),
            property: property.into(),
            entry: "Shape.brp".into(),
            root_count: None,
        }
    }

    fn shape_ir() -> cadmpeg_ir::CadIr {
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.geometry.bodies.push(cadmpeg_ir::topology::Body {
            id: cadmpeg_ir::ids::BodyId::mint("fcstd:model:body#payload:1").expect("body identity"),
            kind: cadmpeg_ir::topology::BodyKind::default(),
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
        ir
    }

    #[test]
    fn id_index_selects_entities_under_a_payload_key_in_arena_order() {
        let index = IdIndex::new(
            [
                "x#a:0", "x#ab:0", "x#a", "x#a:1", "x#b:0", "x#a:0", "a:2", "x#a#b:0",
            ]
            .into_iter(),
        );
        assert_eq!(index.position("x#a:0"), Some(0));
        assert_eq!(index.position("x#c:0"), None);
        assert_eq!(index.under(&["a"]), [0, 3, 5, 6]);
        assert_eq!(index.under(&["p#a"]), [0, 3, 5, 6]);
        assert_eq!(index.under(&["a", "a"]), [0, 3, 5, 6]);
        assert_eq!(index.under(&["b", "a"]), [0, 3, 4, 5, 6]);
        assert_eq!(index.under(&["p#a#b"]), [7]);
        assert_eq!(index.under(&["c"]), Vec::<usize>::new());
        assert_eq!(index.under(&[]), Vec::<usize>::new());
    }

    #[test]
    fn repeated_payload_body_selection_keeps_both_occurrences() {
        let ir = shape_ir();
        let body_ids = select_shape_bodies(&ir, ["payload", "payload"]);
        assert_eq!(
            body_ids,
            [
                ir.geometry.bodies[0].id.clone(),
                ir.geometry.bodies[0].id.clone()
            ]
        );
    }

    #[test]
    fn topology_color_indices_ignore_transfer_order_and_require_complete_prefix() {
        let property = shape_property("property");
        let payload = shape_payload("payload", "property");
        let occurrence = |index, id: &str| crate::topology_transfer::TopologyOccurrence {
            property: "property".into(),
            indexed_name: "Face",
            source_index: index,
            topology_id: id.into(),
        };
        let occurrences = [
            occurrence(2, "second-face"),
            occurrence(1, "first-face"),
            occurrence(1, "first-face-other-body"),
        ];
        assert_eq!(
            displayed_shape_topology(
                "object",
                &ShapeIndex::new(
                    std::slice::from_ref(&property),
                    std::slice::from_ref(&payload),
                    &occurrences
                ),
                "Face"
            )
            .unwrap(),
            vec![
                vec!["first-face", "first-face-other-body"],
                vec!["second-face"]
            ]
        );
        assert!(displayed_shape_topology(
            "object",
            &ShapeIndex::new(&[property], &[payload], &occurrences[..1]),
            "Face"
        )
        .unwrap()
        .is_empty());
    }

    #[test]
    fn rejects_ambiguous_shape_association_candidates() {
        let property = shape_property("property");
        let payload = shape_payload("payload", "property");

        let duplicate_property = shape_property("property-2");
        assert!(matches!(
            displayed_shape_topology(
                "object",
                &ShapeIndex::new(
                    &[property.clone(), duplicate_property],
                    std::slice::from_ref(&payload),
                    &[]
                ),
                "Face"
            ),
            Err(cadmpeg_core::CodecError::Malformed(_))
        ));

        let duplicate_payload = ShapePayloadMeta {
            id: "payload-2".into(),
            ..payload.clone()
        };
        assert!(matches!(
            displayed_shape_topology(
                "object",
                &ShapeIndex::new(
                    std::slice::from_ref(&property),
                    &[payload.clone(), duplicate_payload],
                    &[]
                ),
                "Face"
            ),
            Err(cadmpeg_core::CodecError::Malformed(_))
        ));
    }
}
