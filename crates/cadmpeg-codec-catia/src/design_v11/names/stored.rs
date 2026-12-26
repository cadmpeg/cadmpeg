// SPDX-License-Identifier: Apache-2.0
//! Equality of names as they are stored (`catia.md` §7.7). A stored name
//! identifies a face also where a part of the name has no reading.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::FaceId;

use super::{closing_order, merges, Kind, Names, MAX_NAME_NODES, WIRES};
use crate::design_v11::classes;
use crate::native::named_records::NamedRecord;

#[derive(PartialEq, Eq, Hash)]
enum Name {
    Made {
        maker: u32,
        key: String,
        sources: Vec<usize>,
    },
    Merged(BTreeSet<usize>),
}

struct Source {
    entity: Option<u32>,
    name: usize,
}

enum Stated {
    /// The node changes the face of its source and keeps its name.
    Kept(usize),
    Own(Name),
}

/// The current faces by the names that the naming report stores for them.
#[derive(Default)]
pub(in crate::design_v11) struct CurrentFaces {
    names: HashMap<Name, usize>,
    merged: HashMap<usize, BTreeSet<usize>>,
    faces: HashMap<usize, Vec<FaceId>>,
}

impl CurrentFaces {
    fn admit(&mut self, stated: Stated) -> usize {
        let name = match stated {
            Stated::Kept(name) => return name,
            Stated::Own(name) => name,
        };
        let next = self.names.len();
        if let Name::Merged(sources) = &name {
            if !self.names.contains_key(&name) {
                self.merged.insert(next, sources.clone());
            }
        }
        *self.names.entry(name).or_insert(next)
    }

    fn known(&self, stated: &Stated) -> Option<usize> {
        match stated {
            Stated::Kept(name) => Some(*name),
            Stated::Own(name) => self.names.get(name).copied(),
        }
    }
}

impl<'a> Names<'_, 'a> {
    pub(in crate::design_v11) fn current_faces(&self) -> Result<CurrentFaces, CodecError> {
        let mut current = CurrentFaces::default();
        let mut members = BTreeMap::new();
        for (face, _, member) in &self.current {
            if let Some(name) = self.stored_member(*member, &mut current, &mut members)? {
                current.faces.entry(name).or_default().push(face.clone());
            }
        }
        Ok(current)
    }

    fn stored_member(
        &self,
        id: u32,
        current: &mut CurrentFaces,
        members: &mut BTreeMap<u32, Option<usize>>,
    ) -> Result<Option<usize>, CodecError> {
        let Some(report) = &self.report else {
            return Ok(None);
        };
        let mut open = vec![id];
        let mut entered = BTreeSet::new();
        while let Some(&top) = open.last() {
            if members.contains_key(&top) {
                open.pop();
                continue;
            }
            let member = report.stored.members.get(&top);
            let sources = member.map_or(&[][..], |member| &member.sources);
            if entered.insert(top) {
                for cells in [1, u64_from_index(sources.len())] {
                    self.ctx
                        .charge_entities(cells, "read the stored name of a CATIA report cell")?;
                }
                let pending = sources.iter().filter(|it| !members.contains_key(it));
                let before = open.len();
                open.extend(pending);
                if open.len() > before {
                    continue;
                }
            }
            let entity_of = |member: &crate::naming_report::ReportMember| {
                report.entities.get(&member.result).copied()
            };
            let stated = member.and_then(|member| {
                let sources = sources
                    .iter()
                    .map(|source| {
                        Some(Source {
                            entity: Some(entity_of(report.stored.members.get(source)?)?),
                            name: members.get(source).copied().flatten()?,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                self.stated(
                    current,
                    Some(entity_of(member)?),
                    &member.key.text()?,
                    &sources,
                )
            });
            let name = stated.map(|stated| current.admit(stated));
            members.insert(top, name);
            open.pop();
        }
        Ok(members.get(&id).copied().flatten())
    }

    fn stated(
        &self,
        current: &CurrentFaces,
        entity: Option<u32>,
        key: &str,
        sources: &[Source],
    ) -> Option<Stated> {
        let maker = match entity {
            Some(entity) => Some(self.maker(entity)?),
            None => None,
        };
        if let ("", [source]) = (key, sources) {
            let of = source.entity.and_then(|it| self.maker(it));
            let of = of.map_or("", |record| record.class());
            if !classes::is_sketch(of) && of != WIRES {
                return Some(Stated::Kept(source.name));
            }
        }
        let merging = maker.is_none_or(|maker| merges(maker.class()));
        if key.is_empty() && !sources.is_empty() && merging {
            let mut merged = BTreeSet::new();
            for source in sources {
                match current.merged.get(&source.name) {
                    Some(inner) => merged.extend(inner),
                    None => _ = merged.insert(source.name),
                }
            }
            return (merged.len() <= MAX_NAME_NODES).then_some(Stated::Own(Name::Merged(merged)));
        }
        Some(Stated::Own(Name::Made {
            maker: maker?.entity.entity_id,
            key: key.to_owned(),
            sources: sources.iter().map(|source| source.name).collect(),
        }))
    }

    /// The current faces with the name that `location` stores.
    pub(super) fn faces_at<'c>(
        &self,
        location: &NamedRecord<'a>,
        current: &'c CurrentFaces,
    ) -> Result<Option<&'c [FaceId]>, CodecError> {
        let Some((nodes, entities)) = self.nodes(location) else {
            return Ok(None);
        };
        self.ctx.charge_entities(
            u64_from_index(nodes.len()),
            "read the stored name of a CATIA selection",
        )?;
        let mut keys = nodes.iter().map(|it| it.key.as_ref()).collect::<Vec<_>>();
        for node in nodes.iter().filter(|it| it.kind == Kind::Thickness) {
            match node.children.as_slice() {
                [child] if nodes[*child].kind == Kind::Entity && nodes[*child].key.is_empty() => {
                    keys[*child] = node.key.as_ref();
                }
                _ => return Ok(None),
            }
        }
        let mut names = vec![None; nodes.len()];
        for index in closing_order(&nodes) {
            let node = &nodes[index];
            let sources = node
                .children
                .iter()
                .map(|child| {
                    Some(Source {
                        entity: entities[*child],
                        name: names[*child]?,
                    })
                })
                .collect::<Option<Vec<_>>>();
            let key = match node.kind {
                Kind::Entity | Kind::Merged => keys[index],
                Kind::Thickness => "",
            };
            names[index] = sources
                .and_then(|sources| self.stated(current, entities[index], key, &sources))
                .and_then(|stated| current.known(&stated));
        }
        let faces = names[0].and_then(|name| current.faces.get(&name));
        Ok(faces.map(Vec::as_slice))
    }
}
