// SPDX-License-Identifier: Apache-2.0
//! The lists of a view provider that hold one entry for each face, edge, or
//! vertex of the displayed shape.

use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId};

use super::plan::AppearancePlan;
use super::shape_index::{displayed_shape_groups, GuiLookups, IdIndex, TopologyIndex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Subelement {
    Face,
    Edge,
    Vertex,
}

impl Subelement {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Face => "Face",
            Self::Edge => "Edge",
            Self::Vertex => "Vertex",
        }
    }

    pub(super) fn index<'t, 'i>(self, topology: &'t TopologyIndex<'i>) -> &'t IdIndex<'i> {
        match self {
            Self::Face => &topology.faces,
            Self::Edge => &topology.edges,
            Self::Vertex => &topology.vertices,
        }
    }

    pub(super) fn target(self, ir: &CadIr, position: usize) -> AppearanceTarget {
        let geometry = &ir.geometry;
        match self {
            Self::Face => AppearanceTarget::Face(geometry.faces[position].id.clone()),
            Self::Edge => AppearanceTarget::Edge(geometry.edges[position].id.clone()),
            Self::Vertex => AppearanceTarget::Vertex(geometry.vertices[position].id.clone()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spread {
    Whole,
    Each,
    NoShape,
    Mismatch { mapped: usize, slots: usize },
}

pub(super) fn mismatch_detail(mapped: usize, slots: usize, noun: &str) -> String {
    if mapped == slots {
        format!("{mapped} mapped {noun}")
    } else {
        format!("{noun} indices up to {slots}, {mapped} present")
    }
}

pub(super) struct Subelements<'l, 's, 'i> {
    kind: Subelement,
    index: &'l IdIndex<'i>,
    groups: BTreeMap<usize, Vec<&'s str>>,
    pub(super) unbound: usize,
    holds_payload: bool,
}

impl<'l, 's, 'i> Subelements<'l, 's, 'i> {
    pub(super) fn of(
        object_id: &str,
        kind: Subelement,
        lookups: &'l GuiLookups<'s, 'i>,
    ) -> Result<Self, CodecError> {
        Ok(Self {
            kind,
            index: kind.index(&lookups.topology),
            groups: displayed_shape_groups(object_id, &lookups.shapes, kind.name())?,
            unbound: lookups.unbound_count(object_id, kind.name()),
            holds_payload: lookups.shapes.holds_payload(object_id)?,
        })
    }

    pub(super) fn spread(&self, count: usize) -> Spread {
        let slots = self.len().max(self.unbound);
        let present = self.groups.len().max(self.unbound);
        if count == 1 {
            Spread::Whole
        } else if slots == 0 && (count == 0 || !self.holds_payload) {
            Spread::NoShape
        } else if slots == count {
            Spread::Each
        } else {
            Spread::Mismatch {
                mapped: present,
                slots,
            }
        }
    }

    pub(super) fn at(&self, spread: Spread, index: usize) -> impl Iterator<Item = &'s str> + '_ {
        let whole = matches!(spread, Spread::Whole).then_some(self.groups.values());
        let each = matches!(spread, Spread::Each)
            .then(|| index.checked_add(1).and_then(|key| self.groups.get(&key)))
            .flatten();
        whole.into_iter().flatten().chain(each).flatten().copied()
    }

    pub(super) fn len(&self) -> usize {
        self.groups.keys().next_back().copied().unwrap_or(0)
    }

    pub(super) fn bind(
        &self,
        ir: &CadIr,
        plan: &mut AppearancePlan,
        topology_ids: impl Iterator<Item = &'s str>,
        appearance: &AppearanceId,
        object_id: &str,
        mut id: impl FnMut(&AppearancePlan, &str) -> Result<AppearanceBindingId, CodecError>,
    ) -> Result<usize, CodecError> {
        let mut seen = HashSet::<_, FastBuildHasher>::default();
        let start = plan.bindings.len();
        for topology_id in topology_ids {
            if !seen.insert(topology_id) {
                continue;
            }
            let Some(position) = self.index.position(topology_id) else {
                continue;
            };
            let id = id(plan, topology_id)?;
            plan.bind(id, self.kind.target(ir, position), appearance, object_id);
        }
        Ok(plan.bindings.len() - start)
    }
}

#[cfg(test)]
mod tests {
    use super::{Spread, Subelement, Subelements};
    use crate::brep::ShapePayloadMeta;
    use crate::gui::shape_index::{GuiLookups, ShapeIndex, TopologyIndex};
    use crate::native::{PropertyBody, PropertyRecord, RetainedXml};
    use crate::property_type::PropertyFamily;
    use cadmpeg_brep::topology_transfer::TopologyOccurrence;
    use cadmpeg_ir::document::CadIr;
    use std::collections::HashMap;

    #[test]
    fn sparse_source_index_retains_transferred_face_for_uniform_and_indexed_colors() {
        let property = PropertyRecord {
            id: "property".into(),
            owner: "object".into(),
            name: "Shape".into(),
            type_name: "Part::PropertyPartShape".into(),
            family: PropertyFamily::Geometry,
            status: None,
            body: PropertyBody::Persisted {
                values: Vec::new(),
                links: Vec::new(),
                side_entries: Vec::new(),
                dynamic: None,
            },
            order: 0,
            xml: RetainedXml::from_text("<Property/>".into(), 0).unwrap(),
        };
        let payload = ShapePayloadMeta {
            id: "payload".into(),
            property: "property".into(),
            entry: "Shape.brp".into(),
            root_count: None,
        };
        let occurrences = [TopologyOccurrence {
            property: "property".into(),
            indexed_name: "Face",
            source_index: 2,
            topology_id: "second-face".into(),
        }];
        let ir = CadIr::empty();
        let lookups = GuiLookups {
            unbound: HashMap::new(),
            shapes: ShapeIndex::new(
                std::slice::from_ref(&property),
                std::slice::from_ref(&payload),
                &occurrences,
            ),
            topology: TopologyIndex::new(&ir),
        };
        let faces = Subelements::of("object", Subelement::Face, &lookups).unwrap();
        assert_eq!(faces.spread(1), Spread::Whole);
        assert_eq!(
            faces.at(Spread::Whole, 0).collect::<Vec<_>>(),
            vec!["second-face"]
        );
        assert!(faces.at(Spread::Each, 0).next().is_none());
        assert_eq!(
            faces.at(Spread::Each, 1).collect::<Vec<_>>(),
            vec!["second-face"]
        );
        let gapped = [
            TopologyOccurrence {
                property: "property".into(),
                indexed_name: "Face",
                source_index: 1,
                topology_id: "first-face".into(),
            },
            TopologyOccurrence {
                property: "property".into(),
                indexed_name: "Face",
                source_index: 3,
                topology_id: "third-face".into(),
            },
        ];
        let gapped_lookups = GuiLookups {
            unbound: HashMap::new(),
            shapes: ShapeIndex::new(
                std::slice::from_ref(&property),
                std::slice::from_ref(&payload),
                &gapped,
            ),
            topology: TopologyIndex::new(&ir),
        };
        let gapped_faces = Subelements::of("object", Subelement::Face, &gapped_lookups).unwrap();
        assert_eq!(
            gapped_faces.spread(2),
            Spread::Mismatch {
                mapped: 2,
                slots: 3
            }
        );
        assert_eq!(gapped_faces.spread(3), Spread::Each);
    }
}
