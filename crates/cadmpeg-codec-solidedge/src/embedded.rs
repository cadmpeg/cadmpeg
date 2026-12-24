// SPDX-License-Identifier: Apache-2.0
//! The bodies of the document that an assembly embeds for its assembly
//! features (`docs/formats/solidedge.md` §9.17).
//!
//! The embedded document holds a copy of the body of each occurrence that an
//! assembly feature can change, in the coordinates of the assembly. A body
//! whose link to its occurrence reads becomes an instance body of that
//! occurrence. A body without such a link belongs to an embedded definition
//! that no occurrence places.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{InstanceBodies, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::assembly::{occurrence_id, placement, REFERENCE_CLASSES, SITE_CLASSES};
use crate::container::DocStreams;
use crate::layout::{external_reference, inter_part_node, reference_engine, weld_part_tail};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::counted_name_end;
use crate::psm::{open_cluster_maps, Cluster, SpaceMap, TypeTable, TYPE_TABLE_STREAM};
use crate::settings::CLUSTER_STREAM;

/// The class of the object that names the site of the embedded document.
const ENGINE_CLASS: &str = "CLSID_JReferenceEngine";
/// The class that links an external reference to an occurrence.
const NODE_CLASS: &str = "CLSID_JInterPartNode";
/// The class of a reference of the embedded document into the assembly.
const EXTERNAL_CLASS: &str = "CLSID_JExtRefObject";
/// The class of the feature that creates the copy of an occurrence body.
const PART_CLASS: &str = "CLSID_JMPart";
/// The function name of that feature.
const PART_FUNCTION: &[u8] = b"JMWeldMPartAssocFunction\0";

/// The occurrence whose body a body of the embedded document copies.
struct Link {
    occurrence: OccurrenceId,
    /// The map from the assembly to the referenced document.
    to_prototype: Transform,
}

/// One embedded document of an assembly.
pub(crate) struct Embedded<'s, 'a> {
    site: u32,
    /// The streams of the embedded document.
    pub(crate) streams: DocStreams<'s, 'a>,
    /// The links by body identifier.
    links: BTreeMap<u32, Link>,
}

/// The parsed streams of an object store, which a [`Cluster`] borrows.
struct Store<'a> {
    cluster: View<'a>,
    maps: Vec<(u32, SpaceMap)>,
    types: TypeTable,
    cluster_table_assumed: Option<String>,
}

impl<'a> Store<'a> {
    /// The object store of `streams`, or `None` where a stream is absent or
    /// does not read.
    fn open(
        ctx: &DecodeContext<'a>,
        streams: &DocStreams<'_, 'a>,
    ) -> Result<Option<Self>, CodecError> {
        let Ok(cluster_maps) = open_cluster_maps(
            |path| streams.stream(path),
            |entry| streams.open(ctx, entry),
        )?
        else {
            return Ok(None);
        };
        let mut views = Vec::new();
        for path in [CLUSTER_STREAM, TYPE_TABLE_STREAM] {
            let Some(entry) = streams.stream(path) else {
                return Ok(None);
            };
            match streams.open(ctx, entry) {
                Ok(view) => views.push(view),
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(_) => return Ok(None),
            }
        }
        let [cluster, types] = views[..] else {
            return Ok(None);
        };
        Ok(TypeTable::parse(types.window()).map(|types| Self {
            cluster,
            maps: cluster_maps.maps,
            types,
            cluster_table_assumed: cluster_maps.cluster_table_assumed,
        }))
    }

    fn objects(&self) -> Option<Objects<'_>> {
        Some(Objects {
            cluster: Cluster::parse_many(self.cluster.window(), &self.maps)?,
            types: &self.types,
        })
    }
}

/// The objects of a store with their classes.
struct Objects<'o> {
    cluster: Cluster<'o>,
    types: &'o TypeTable,
}

impl<'o> Objects<'o> {
    /// The bytes of the object `id`, when its class is one of `classes`.
    fn of_class(&self, id: u32, classes: &[&str]) -> Option<&'o [u8]> {
        let object = self.cluster.object(id)?;
        self.types
            .class_name(object.form, object.flags)
            .is_some_and(|name| classes.contains(&name))
            .then_some(object.bytes)
    }

    /// The identifier and bytes of every object of class `class`.
    fn all<'q>(&'q self, class: &'q str) -> impl Iterator<Item = (u32, &'o [u8])> + 'q {
        self.cluster
            .objects()
            .filter(move |object| self.types.class_name(object.form, object.flags) == Some(class))
            .map(|object| (object.id, object.bytes))
    }
}

/// The embedded documents that the reference engines of the assembly `member`
/// name, each once. Reuses the already parsed root store so the root cluster
/// table is opened and charged at most once.
pub(crate) fn documents<'s, 'a>(
    ctx: &DecodeContext<'a>,
    member: &DocStreams<'s, 'a>,
    root_psm: Option<(&Cluster<'_>, &TypeTable)>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Embedded<'s, 'a>>, CodecError> {
    let Some((cluster, types)) = root_psm else {
        return Ok(Vec::new());
    };
    let assembly = Objects {
        cluster: cluster.clone(),
        types,
    };
    let sites: BTreeSet<u32> = assembly
        .all(ENGINE_CLASS)
        .filter_map(|(_, bytes)| View::u32_le_at(bytes, reference_engine::SITE))
        .filter(|site| assembly.of_class(*site, &SITE_CLASSES).is_some())
        .collect();
    let mut found = Vec::new();
    for site in sites {
        let Some(streams) = member.embedded(site) else {
            continue;
        };
        let embedded = Store::open(ctx, &streams)?;
        let links = embedded
            .as_ref()
            .and_then(|store| {
                let objects = store.objects()?;
                if let Some(reason) = &store.cluster_table_assumed {
                    losses.push(
                        SolidEdgeLossCode::ContainerClusterTableAssumed
                            .note(format!("embedded document JSite{site}: {reason}")),
                    );
                }
                Some(links(&assembly, &objects))
            })
            .unwrap_or_default();
        found.push(Embedded {
            site,
            streams,
            links,
        });
    }
    Ok(found)
}

/// The link of each occurrence body copy of the embedded document `embedded`,
/// by body identifier.
fn links(assembly: &Objects<'_>, embedded: &Objects<'_>) -> BTreeMap<u32, Link> {
    embedded
        .all(PART_CLASS)
        .filter_map(|(id, bytes)| Some((id, link(assembly, embedded, bytes)?)))
        .collect()
}

/// The link of the body that the part feature `part` creates. The external
/// reference and the node of the assembly name each other.
fn link(assembly: &Objects<'_>, embedded: &Objects<'_>, part: &[u8]) -> Option<Link> {
    let tail = counted_name_end(part, PART_FUNCTION)?;
    let external_id = View::u32_le_at(part, tail.checked_add(weld_part_tail::REFERENCE)?)?;
    let external = embedded.of_class(external_id, &[EXTERNAL_CLASS])?;
    let node = assembly.of_class(
        View::u32_le_at(external, external_reference::NODE)?,
        &[NODE_CLASS],
    )?;
    if View::u32_le_at(node, inter_part_node::REFERENCE)? != external_id {
        return None;
    }
    let occurrence = View::u32_le_at(node, inter_part_node::OCCURRENCE)?;
    assembly.of_class(occurrence, &REFERENCE_CLASSES)?;
    let to_prototype = placement(
        external,
        external_reference::ROTATION,
        external_reference::TRANSLATION,
        external_reference::UNIT,
    )
    .ok()?
    .try_inverse_affine()
    .ok()
    .filter(Transform::is_proper_rigid)?;
    Some(Link {
        occurrence: occurrence_id(occurrence),
        to_prototype,
    })
}

impl Embedded<'_, '_> {
    /// State the admitted `bodies` of the embedded document on `ir`. `keys`
    /// maps the body identifiers of its partitions to the bodies.
    pub(crate) fn state(
        &self,
        ctx: &DecodeContext<'_>,
        keys: &BTreeMap<u32, BodyId>,
        bodies: &[BodyId],
        ir: &mut CadIr,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let Some(root) = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|definition| definition.is_root())
        else {
            return Ok(());
        };
        let mut shown: BTreeMap<&OccurrenceId, Vec<BodyId>> = BTreeMap::new();
        let mut transforms = BTreeMap::new();
        for (identifier, body) in keys {
            let Some(link) = self.links.get(identifier) else {
                continue;
            };
            if root.occurrences.contains(&link.occurrence) {
                shown
                    .entry(&link.occurrence)
                    .or_default()
                    .push(body.clone());
                transforms.insert(body.clone(), link.to_prototype);
            }
        }
        for (occurrence, bodies) in shown {
            ctx.charge_entities(1, "project Solid Edge instance bodies")?;
            root.instance_bodies.push(InstanceBodies {
                occurrence: OccurrencePath(vec![PathStep {
                    occurrence: StepRef::Occurrence(occurrence.clone()),
                    configuration: None,
                }]),
                bodies,
            });
        }
        for body in &mut ir.geometry.bodies {
            if let Some(transform) = transforms.get(&body.id) {
                body.transform = Some(*transform);
            }
        }
        if !transforms.is_empty() {
            losses.push(SolidEdgeLossCode::AssemblyInstanceBodyAssumed.note(format!(
                "{} body(ies) of the embedded document JSite{} copy the bodies of occurrences; \
                 the decoder assumes that each occurrence shows its copy in place of the body of \
                 the referenced document",
                transforms.len(),
                self.site
            )));
        }
        let unlinked: Vec<BodyId> = bodies
            .iter()
            .filter(|body| !transforms.contains_key(*body))
            .cloned()
            .collect();
        if unlinked.is_empty() {
            return Ok(());
        }
        losses.push(
            SolidEdgeLossCode::AssemblyEmbeddedBodyUnlinked.note(format!(
            "{} body(ies) of the embedded document JSite{} name no transferred occurrence; they \
             belong to an embedded definition that no occurrence places",
            unlinked.len(),
            self.site
        )),
        );
        ctx.charge_entities(1, "project Solid Edge embedded document")?;
        let mut definition =
            ProductDefinition::new(embedded_definition(self.site), Storage::Embedded);
        definition.bodies = unlinked;
        ir.model.product_definitions.push(definition);
        Ok(())
    }
}

fn embedded_definition(site: u32) -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "embedded-document"),
        site,
    )
}
