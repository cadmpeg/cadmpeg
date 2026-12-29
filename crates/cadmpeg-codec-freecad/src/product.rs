// SPDX-License-Identifier: Apache-2.0
//! Product containers and link occurrences recovered from the application graph.

use crate::enumeration::Enumeration;
use crate::loss::FreecadLossCode;
use crate::native::document_definition_id;
use crate::native::frame::FiniteFrame;
use crate::native::joint::JointRecord;
use crate::placement::{own_placement_matrix, placement_components, placement_matrix};
use crate::real_list;
use cadmpeg_core::error::readable;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::Tessellation;
use cadmpeg_ir::unknown::part::{Cause, GivenUpRecord};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::{NonZeroU64, NonZeroUsize};

use crate::brep::ShapePayloadMeta;
use crate::native::{
    malformed, parse_bool, properties_by_owner, ContainerNode,
    CopyOnChangePolicy as NativeCopyOnChangePolicy, LinkArrayCardinality, LinkOccurrence,
    ObjectRecord, ProductNode, ProductNodeRecord, PropertyRecord,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::graph::keyed_cycles;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

pub(crate) mod array_layout;
pub(crate) mod copies;
pub(crate) mod selections;

// resource-cap: MAX_LINK_ARRAY_ELEMENTS = 2
const MAX_LINK_ARRAY_ELEMENTS: usize = 1_000_000;

pub(crate) struct ProductNodes {
    pub(crate) records: Vec<ProductNodeRecord>,
    pub(crate) unplaced: HashSet<String>,
    pub(crate) unresolved: Vec<UnresolvedLink>,
    unknown_prototypes: HashSet<String>,
    dropped_elements: HashMap<String, String>,
    pub(crate) deferred: Vec<Deferred>,
    pub(crate) mirrors: Vec<copies::ComponentMirror>,
    pub(crate) patterns: Vec<array_layout::CopyPattern>,
    pub(crate) consumed_path_arrays: HashSet<String>,
}

pub(crate) struct UnresolvedLink {
    pub(crate) object: String,
    pub(crate) placement: Option<FiniteFrame>,
}

pub(crate) struct Deferred {
    object: String,
    record: GivenUpRecord,
}

struct DroppedLink<'a> {
    object: &'a ObjectRecord,
    listed: Vec<String>,
    given_up: Vec<(&'a PropertyRecord, CodecError)>,
}

enum Stored<'a, T> {
    Absent,
    Read(T),
    Unreadable(&'a PropertyRecord, CodecError),
}

impl<T> Stored<'_, T> {
    fn read(self) -> Option<T> {
        match self {
            Self::Read(value) => Some(value),
            Self::Absent | Self::Unreadable(..) => None,
        }
    }

    fn reported(self, losses: &mut Vec<LossNote>) -> Result<Option<T>, CodecError> {
        match self {
            Self::Absent => Ok(None),
            Self::Read(value) => Ok(Some(value)),
            Self::Unreadable(property, error) => {
                give_up(losses, property, error, None)?;
                Ok(None)
            }
        }
    }

    fn deferred(self, deferred: &mut Vec<Deferred>) -> Result<Option<T>, CodecError> {
        match self {
            Self::Absent => Ok(None),
            Self::Read(value) => Ok(Some(value)),
            Self::Unreadable(property, error) => {
                deferred.push(Deferred {
                    object: property.owner.clone(),
                    record: given_up(property, error, None)?,
                });
                Ok(None)
            }
        }
    }
}

fn stored<'a, T>(
    owned: &[&'a PropertyRecord],
    name: &str,
    read: impl FnOnce(&'a PropertyRecord) -> Result<T, CodecError>,
) -> Stored<'a, T> {
    let Some(property) = owned.iter().copied().find(|property| property.name == name) else {
        return Stored::Absent;
    };
    match read(property) {
        Ok(value) => Stored::Read(value),
        Err(error) => Stored::Unreadable(property, error),
    }
}

/// The value that `read` gives for `property`; a property with none is given up.
pub(crate) fn readable_property<'a, T>(
    losses: &mut Vec<LossNote>,
    property: Option<&'a PropertyRecord>,
    read: impl FnOnce(&'a PropertyRecord) -> Result<T, CodecError>,
) -> Result<Option<T>, CodecError> {
    let Some(property) = property else {
        return Ok(None);
    };
    match read(property) {
        Ok(value) => Ok(Some(value)),
        Err(error) => give_up(losses, property, error, None).map(|()| None),
    }
}

/// The frame of the placement property `name`. One that the file does not save is
/// given up, because nothing restores its value.
pub(crate) fn stored_frame(
    losses: &mut Vec<LossNote>,
    owned: &[&PropertyRecord],
    name: &str,
) -> Result<Option<FiniteFrame>, CodecError> {
    let property = owned
        .iter()
        .copied()
        .find(|property| property.name == name && property.unreadable().is_none());
    Ok(readable_property(losses, property, placement_matrix)?.flatten())
}

/// Reports property `property`, given up for `error`, and the record
/// `dropped` that the decoder builds only from it (§3.3).
pub(crate) fn give_up(
    losses: &mut Vec<LossNote>,
    property: &PropertyRecord,
    error: CodecError,
    dropped: Option<&str>,
) -> Result<(), CodecError> {
    losses.push(given_up(property, error, dropped)?.loss());
    Ok(())
}

fn given_up(
    property: &PropertyRecord,
    error: CodecError,
    dropped: Option<&str>,
) -> Result<GivenUpRecord, CodecError> {
    if matches!(error, CodecError::ResourceLimit(_)) {
        return Err(error);
    }
    let record = Identity::try_from(property.id.as_str()).map_err(CodecError::malformed)?;
    let given_up = GivenUpRecord::new(
        record,
        Cause::Unreadable.of(&error),
        format_args!("object {}: {error}", property.owner),
    );
    Ok(match dropped {
        Some(dropped) => {
            given_up.dropping([Identity::try_from(dropped).map_err(CodecError::malformed)?])
        }
        None => given_up,
    })
}

pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    entries: &BTreeMap<String, View<'_>>,
    losses: &mut Vec<LossNote>,
) -> Result<ProductNodes, CodecError> {
    let by_owner = properties_by_owner(properties);
    let mut output = Vec::new();
    let mut unplaced = HashSet::new();
    let mut unresolved = Vec::new();
    let mut unknown_prototypes = HashSet::new();
    let mut dropped_links = Vec::new();
    let mut deferred = Vec::new();
    for object in objects {
        let Some(kind) = product_kind(&object.type_name) else {
            continue;
        };
        let source = by_owner
            .get(object.id().as_str())
            .map_or(&[][..], Vec::as_slice);
        let mut owned = Vec::new();
        owned.extend_from_slice(source);
        let id = crate::native::native_id("product", object.name());
        let occurrence = kind == ProductKind::Occurrence;
        let mut membership = Vec::new();
        let members = sole(
            stored(&owned, "Group", |property| {
                link_list(property, "App::PropertyLinkList", "Group").map(linked_object_names)
            }),
            &mut membership,
        )
        .unwrap_or_default();
        let element_objects = sole(
            stored(&owned, "ElementList", |property| {
                let names = linked_object_names(link_list(
                    property,
                    "App::PropertyLinkList",
                    "ElementList",
                )?);
                if names.len() > MAX_LINK_ARRAY_ELEMENTS {
                    return Err(malformed(format!(
                        "ElementList lists {} objects, more than {MAX_LINK_ARRAY_ELEMENTS}",
                        names.len()
                    )));
                }
                Ok(names)
            }),
            &mut membership,
        )
        .unwrap_or_default();
        let mut prototype_unreadable = Vec::new();
        let mut copy_unreadable = Vec::new();
        let (prototype_link, copy_on_change_source, copy_on_change_group) = if occurrence {
            (
                linked_target(
                    &owned,
                    ("LinkedObject", "App::PropertyXLink", "XLink"),
                    &mut prototype_unreadable,
                ),
                linked_target(
                    &owned,
                    ("LinkCopyOnChangeSource", "App::PropertyXLink", "XLink"),
                    &mut copy_unreadable,
                ),
                linked_target(
                    &owned,
                    ("LinkCopyOnChangeGroup", "App::PropertyLink", "Link"),
                    &mut copy_unreadable,
                ),
            )
        } else {
            (None, None, None)
        };
        let placed = object_placement(&owned, losses, &mut deferred)?;
        if occurrence && !membership.is_empty() {
            unresolved.push(UnresolvedLink {
                object: object.id().to_owned(),
                placement: match placed {
                    Placed::At(_, frame) => Some(frame),
                    Placed::Unstated | Placed::Unknown => None,
                },
            });
            unplaced.insert(object.id().to_owned());
            membership.extend(prototype_unreadable);
            membership.extend(copy_unreadable);
            dropped_links.push(DroppedLink {
                object,
                listed: match owned.iter().find(|property| property.name == "ElementList") {
                    Some(property) => dropped_element_names(ctx, property)?,
                    None => Vec::new(),
                },
                given_up: membership,
            });
            continue;
        }
        for (property, error) in prototype_unreadable {
            unknown_prototypes.insert(object.id().to_owned());
            deferred.push(Deferred {
                object: object.id().to_owned(),
                record: given_up(property, error, None)?.costing(format_args!(
                    "the occurrences of {} place an unresolved definition",
                    object.id()
                )),
            });
        }
        let copy_on_change_stated = copy_unreadable.is_empty();
        for (property, error) in copy_unreadable {
            losses.push(
                given_up(property, error, None)?
                    .costing(format_args!(
                        "the copy-on-change state of {} is not stated",
                        object.id()
                    ))
                    .loss(),
            );
        }
        for (property, error) in membership {
            let listed = linked_object_names(property.links());
            let listed = if listed.is_empty() {
                String::new()
            } else {
                format!(" ({})", NamedCount::of(&listed))
            };
            let consequence = if kind == ProductKind::Group {
                format!(
                    "the objects it lists{listed} are not members of {}",
                    object.id()
                )
            } else {
                format!(
                    "the objects it lists{listed} are placed without the placement of {}",
                    object.id()
                )
            };
            losses.push(given_up(property, error, None)?.costing(consequence).loss());
        }
        let (local_transform, placement_property) = match placed {
            Placed::Unstated => (None, None),
            Placed::At(property, frame) => (Some(frame), Some(property.id.clone())),
            Placed::Unknown => {
                unplaced.insert(object.id().to_owned());
                (None, None)
            }
        };
        let node = match kind {
            ProductKind::Occurrence => {
                let mut placeable = true;
                let scale =
                    placement_value(scale_property(&owned, true), &mut placeable, &mut deferred)?
                        .flatten();
                let element_transforms = placement_value(
                    stored(&owned, "PlacementList", |property| {
                        parse_placement_list(property, entries)
                    }),
                    &mut placeable,
                    &mut deferred,
                )?
                .unwrap_or_default();
                let element_scales = placement_value(
                    stored(&owned, "ScaleList", |property| {
                        parse_vector_list(property, entries)
                    }),
                    &mut placeable,
                    &mut deferred,
                )?
                .unwrap_or_default();
                if !placeable {
                    unplaced.insert(object.id().to_owned());
                }
                let element_count =
                    stored(&owned, "ElementCount", element_count).reported(losses)?;
                let element_visibility = stored(&owned, "VisibilityList", |property| {
                    bool_list(property, "VisibilityList")
                })
                .reported(losses)?
                .unwrap_or_default();
                stored(&owned, "ShowElement", |property| {
                    bool_value(property, "ShowElement")
                })
                .reported(losses)?;
                let claim_child = stored(&owned, "LinkClaimChild", |property| {
                    bool_value(property, "LinkClaimChild")
                })
                .reported(losses)?;
                let copy_on_change_policy =
                    stored(&owned, "LinkCopyOnChange", copy_on_change_value).reported(losses)?;
                let copy_on_change_touched =
                    stored(&owned, "LinkCopyOnChangeTouched", |property| {
                        bool_value(property, "LinkCopyOnChangeTouched")
                    })
                    .reported(losses)?;
                let admitted = if copy_on_change_stated {
                    crate::native::CopyOnChange::from_admitted(
                        copy_on_change_policy,
                        copy_on_change_source,
                        copy_on_change_group,
                        copy_on_change_touched,
                    )
                } else {
                    Ok(None)
                };
                let copy_on_change = match admitted {
                    Ok(copy_on_change) => copy_on_change,
                    Err(error) => {
                        let payload = [
                            "LinkCopyOnChangeSource",
                            "LinkCopyOnChangeGroup",
                            "LinkCopyOnChangeTouched",
                        ]
                        .into_iter()
                        .find_map(|name| {
                            owned.iter().copied().find(|property| property.name == name)
                        });
                        if let Some(property) = payload {
                            give_up(losses, property, malformed(error), None)?;
                        }
                        None
                    }
                };
                ProductNode::Occurrence(Box::new(LinkOccurrence {
                    members,
                    prototype: prototype_link
                        .as_ref()
                        .and_then(|link| link.object())
                        .map(ToOwned::to_owned),
                    external_document: prototype_link
                        .as_ref()
                        .and_then(|link| link.document())
                        .cloned(),
                    local_transform,
                    placement_property,
                    array: crate::native::LinkArray::new(
                        element_count,
                        element_transforms,
                        element_scales,
                        element_visibility,
                        element_objects,
                    ),
                    link_transform: stored(&owned, "LinkTransform", |property| {
                        bool_value(property, "LinkTransform")
                    })
                    .read(),
                    linked_subelements: prototype_link
                        .as_ref()
                        .map(|link| nonempty_subelements(link.subelements()))
                        .unwrap_or_default(),
                    claim_child,
                    copy_on_change,
                    scale,
                }))
            }
            ProductKind::Group => ProductNode::Group(ContainerNode {
                members,
                local_transform,
                placement_property,
            }),
            ProductKind::Part => ProductNode::Part(ContainerNode {
                members,
                local_transform,
                placement_property,
            }),
            ProductKind::LinkGroup => ProductNode::LinkGroup {
                container: ContainerNode {
                    members,
                    local_transform,
                    placement_property,
                },
                element_objects,
            },
        };
        output.push(ProductNodeRecord {
            id,
            object: object.id().to_owned(),
            node,
        });
    }
    let dropped_elements = drop_link_elements(
        objects,
        &by_owner,
        dropped_links,
        &mut output,
        &mut deferred,
    )?;
    Ok(ProductNodes {
        records: output,
        unplaced,
        unresolved,
        unknown_prototypes,
        dropped_elements,
        deferred,
        mirrors: Vec::new(),
        patterns: Vec::new(),
        consumed_path_arrays: HashSet::new(),
    })
}

fn dropped_element_names(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
) -> Result<Vec<String>, CodecError> {
    if !property.links().is_empty() {
        return Ok(linked_object_names(property.links()));
    }
    let Some(xml) =
        readable(ctx.parse_xml(property.xml.text(), "FreeCAD dropped link's element list"))?
    else {
        return Ok(Vec::new());
    };
    Ok(xml
        .root_element()
        .children()
        .filter(|root| root.has_tag_name("LinkList"))
        .flat_map(|root| root.children())
        .filter(|child| child.has_tag_name("Link"))
        .filter_map(|child| child.attribute("value"))
        .filter(|name| !name.is_empty())
        .map(|name| crate::native::native_id("object", name))
        .collect())
}

fn drop_link_elements(
    objects: &[ObjectRecord],
    by_owner: &HashMap<&str, Vec<&PropertyRecord>>,
    dropped: Vec<DroppedLink<'_>>,
    output: &mut Vec<ProductNodeRecord>,
    deferred: &mut Vec<Deferred>,
) -> Result<HashMap<String, String>, CodecError> {
    if dropped.is_empty() {
        return Ok(HashMap::new());
    }
    let dropped_objects = dropped
        .iter()
        .map(|link| link.object.id().as_str())
        .collect::<HashSet<_>>();
    let kept = listed_link_element_objects(output, objects);
    let mut elements = HashMap::new();
    let mut elements_by_owner = HashMap::<i64, Vec<&ObjectRecord>>::new();
    for object in objects
        .iter()
        .filter(|object| object.type_name == "App::LinkElement")
    {
        if kept.contains(object.id().as_str()) || dropped_objects.contains(object.id().as_str()) {
            continue;
        }
        elements.insert(object.id().as_str(), object);
        if let Some(owner) = by_owner
            .get(object.id().as_str())
            .and_then(|owned| owned.iter().find(|property| property.name == "_LinkOwner"))
            .and_then(|property| link_owner(property).ok())
            .filter(|&owner| owner != 0)
        {
            elements_by_owner.entry(owner).or_default().push(object);
        }
    }
    let mut removed = HashMap::new();
    for link in dropped {
        let mut ids = vec![crate::native::native_id("product", link.object.name())];
        let owned = link
            .object
            .persistent_id
            .and_then(|id| elements_by_owner.get(&id));
        for element in link
            .listed
            .iter()
            .filter_map(|id| elements.get(id.as_str()).copied())
            .chain(owned.into_iter().flatten().copied())
        {
            if let std::collections::hash_map::Entry::Vacant(slot) =
                removed.entry(element.id().clone())
            {
                ids.push(crate::native::native_id("product", element.name()));
                slot.insert(link.object.id().clone());
            }
        }
        let mut ids = Some(ids);
        for (property, error) in link.given_up {
            let record = given_up(property, error, None)?;
            deferred.push(Deferred {
                object: link.object.id().clone(),
                record: match ids.take() {
                    Some(ids) => record.dropping(
                        ids.iter()
                            .map(|id| Identity::try_from(id.as_str()))
                            .collect::<Result<Vec<_>, _>>()
                            .map_err(CodecError::malformed)?,
                    ),
                    None => record,
                },
            });
        }
    }
    output.retain(|record| !removed.contains_key(&record.object));
    Ok(removed)
}

fn linked_target<'a>(
    owned: &[&'a PropertyRecord],
    (name, expected_type, root): (&str, &str, &str),
    unreadable: &mut Vec<(&'a PropertyRecord, CodecError)>,
) -> Option<crate::native::LinkTarget> {
    sole(
        stored(owned, name, |property| {
            let (expected_type, root) =
                if name == "LinkedObject" && property.type_name == "App::PropertyLink" {
                    ("App::PropertyLink", "Link")
                } else {
                    (expected_type, root)
                };
            Ok(single_link(property, expected_type, root, name)?.cloned())
        }),
        unreadable,
    )
    .flatten()
}

fn link_owner(property: &PropertyRecord) -> Result<i64, CodecError> {
    let value = single_value(property, "App::PropertyInteger", "_LinkOwner", "Integer")?;
    value
        .attributes
        .get("value")
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "product property {} has no integer value",
                property.id
            ))
        })
}

fn placement_value<T>(
    value: Stored<'_, T>,
    placeable: &mut bool,
    deferred: &mut Vec<Deferred>,
) -> Result<Option<T>, CodecError> {
    if matches!(value, Stored::Unreadable(..)) {
        *placeable = false;
    }
    value.deferred(deferred)
}

fn sole<'a, T>(
    value: Stored<'a, T>,
    unreadable: &mut Vec<(&'a PropertyRecord, CodecError)>,
) -> Option<T> {
    match value {
        Stored::Absent => None,
        Stored::Read(value) => Some(value),
        Stored::Unreadable(property, error) => {
            unreadable.push((property, error));
            None
        }
    }
}

enum Placed<'a> {
    Unstated,
    At(&'a PropertyRecord, FiniteFrame),
    Unknown,
}

fn object_placement<'a>(
    owned: &[&'a PropertyRecord],
    losses: &mut Vec<LossNote>,
    deferred: &mut Vec<Deferred>,
) -> Result<Placed<'a>, CodecError> {
    let frame = |property: &'a PropertyRecord| {
        own_placement_matrix(property).map(|frame| frame.map(|frame| (property, frame)))
    };
    stored(owned, "LinkTransform", |property| {
        bool_value(property, "LinkTransform")
    })
    .reported(losses)?;
    let mut unknown = false;
    let mut read = |name: &str| {
        let value = stored(owned, name, frame);
        unknown |= matches!(value, Stored::Unreadable(..));
        value.deferred(deferred).map(Option::flatten)
    };
    let link_placement = read("LinkPlacement")?;
    let placement = read("Placement")?;
    Ok(match (link_placement, placement) {
        (Some((property, link_placement)), placement) => {
            if let Some((stale, _)) =
                placement.filter(|(_, placement)| *placement != link_placement)
            {
                losses.push(
                    FreecadLossCode::AssemblyPlacementAliasNoncanonical.note(format!(
                        "object {} stores Placement with a value other than its LinkPlacement; \
                     the decoder applies LinkPlacement, which FreeCAD places it at, and \
                     the Placement value stays in property {}",
                        stale.owner, stale.id
                    )),
                );
            }
            Placed::At(property, link_placement)
        }
        (None, Some((property, placement))) => Placed::At(property, placement),
        (None, None) if unknown => Placed::Unknown,
        (None, None) => owned
            .iter()
            .copied()
            .find(|property| {
                matches!(property.name.as_str(), "Placement" | "LinkPlacement")
                    && matches!(own_placement_matrix(property), Ok(None))
            })
            .filter(|_| !owned.iter().any(|property| property.name == "Shape"))
            .map_or(Placed::Unstated, |property| {
                Placed::At(property, FiniteFrame::default())
            }),
    })
}

fn linked_object_names(links: &[Option<crate::native::LinkTarget>]) -> Vec<String> {
    links
        .iter()
        .flatten()
        .filter_map(|link| link.object().map(ToOwned::to_owned))
        .collect()
}

fn nonempty_subelements(values: &[String]) -> Vec<String> {
    values
        .iter()
        .filter(|value| !value.is_empty())
        .cloned()
        .collect()
}

fn product_record_index(
    records: &[ProductNodeRecord],
) -> Result<HashMap<&str, &ProductNodeRecord>, CodecError> {
    let mut index = HashMap::new();
    for record in records {
        if index.insert(record.object.as_str(), record).is_some() {
            return Err(CodecError::malformed(format_args!(
                "product object {} has duplicate product records",
                record.object
            )));
        }
    }
    Ok(index)
}

#[derive(Default)]
pub(crate) struct Products {
    pub(crate) definitions: Vec<ProductDefinition>,
    pub(crate) occurrences: Vec<Occurrence>,
    pub(crate) parents: HashMap<OccurrenceId, OccurrenceId>,
    /// The part of the root location of a body that the placement of its
    /// object does not hold.
    residuals: HashMap<BodyId, Transform>,
}

pub(crate) struct Sources<'a> {
    pub(crate) nodes: &'a ProductNodes,
    pub(crate) joints: &'a [JointRecord],
    pub(crate) objects: &'a [ObjectRecord],
    pub(crate) properties: &'a [PropertyRecord],
    pub(crate) payloads: &'a [ShapePayloadMeta],
    pub(crate) bodies: &'a [Body],
    pub(crate) tessellations: &'a [Tessellation],
    pub(crate) selections: &'a HashMap<String, Option<selections::Content>>,
}

pub(crate) fn transfer_neutral(
    ctx: &DecodeContext<'_>,
    sources: &Sources<'_>,
    deferred: Vec<Deferred>,
    losses: &mut Vec<LossNote>,
) -> Result<Products, CodecError> {
    let mut deferred = deferred;
    let mut unplaced_by = HashMap::new();
    let products = project(ctx, sources, &mut deferred, &mut unplaced_by, losses);
    for Deferred { object, record } in deferred {
        let record = match unplaced_by.get(&object) {
            Some(occurrences) if products.is_ok() => record.costing(no_transform(occurrences)),
            _ => record,
        };
        losses.push(record.loss());
    }
    products
}

fn no_transform(occurrences: &[OccurrenceId]) -> String {
    let named = NamedCount::of(occurrences);
    if occurrences.len() == 1 {
        format!("occurrence {named} states no transform")
    } else {
        format!("occurrences {named} state no transform")
    }
}

struct Components<'a> {
    record_by_object: HashMap<&'a str, &'a ProductNodeRecord>,
    object_by_id: HashMap<&'a str, &'a ObjectRecord>,
    datum_objects: HashSet<&'a str>,
    link_objects: HashSet<&'a str>,
    objects: Vec<&'a str>,
    placed: HashSet<&'a str>,
    link_prototypes: HashSet<&'a str>,
}

impl<'a> Components<'a> {
    fn new(
        records: &'a [ProductNodeRecord],
        joints: &'a [JointRecord],
        objects: &'a [ObjectRecord],
        parent_map: &ParentMap<'_>,
    ) -> Result<Self, CodecError> {
        let record_by_object = product_record_index(records)?;
        let object_by_id = objects
            .iter()
            .map(|object| (object.id().as_str(), object))
            .collect::<HashMap<_, _>>();
        let constraint_objects = joints
            .iter()
            .map(JointRecord::object)
            .chain(
                objects
                    .iter()
                    .filter(|object| object.type_name == "Assembly::JointGroup")
                    .map(|object| object.id().as_str()),
            )
            .collect::<HashSet<_>>();
        let datum_objects = objects
            .iter()
            .filter(|object| crate::type_names::is_datum_object(&object.type_name))
            .map(|object| object.id().as_str())
            .collect::<HashSet<_>>();
        let link_objects = objects
            .iter()
            .filter(|object| product_kind(&object.type_name) == Some(ProductKind::Occurrence))
            .map(|object| object.id().as_str())
            .collect::<HashSet<_>>();
        let dropped_link =
            |object: &str| link_objects.contains(object) && !record_by_object.contains_key(object);
        let mut component_objects = Vec::new();
        let mut placed_objects = HashSet::new();
        let mut link_prototypes = HashSet::new();
        for record in records {
            if !matches!(record.node, ProductNode::Occurrence(_)) {
                component_objects.push(record.object.as_str());
                if parent_map.has_product_placement(&record.object) {
                    placed_objects.insert(record.object.as_str());
                }
            }
        }
        for record in records {
            for member in record.members().iter().filter(|member| {
                !link_objects.contains(member.as_str())
                    && !constraint_objects.contains(member.as_str())
                    && !datum_objects.contains(member.as_str())
                    && parent_map.has_product_placement(member)
            }) {
                component_objects.push(member.as_str());
                placed_objects.insert(member.as_str());
            }
            if record.external_document().is_none() {
                if let Some(prototype) = record.prototype() {
                    component_objects.push(prototype);
                    link_prototypes.insert(prototype);
                }
            }
            for target in [
                record.copy_on_change_source(),
                record.copy_on_change_group(),
            ]
            .into_iter()
            .flatten()
            {
                if target.document().is_none() {
                    if let Some(name) = target.object() {
                        component_objects.push(name);
                    }
                }
            }
            for name in record.element_objects() {
                component_objects.push(name);
                if matches!(record.node, ProductNode::LinkGroup { .. })
                    && object_by_id.contains_key(name.as_str())
                    && !link_objects.contains(name.as_str())
                    && !constraint_objects.contains(name.as_str())
                {
                    placed_objects.insert(name.as_str());
                }
            }
        }
        for object in objects
            .iter()
            .filter(|object| object.type_name == "PartDesign::Body")
        {
            component_objects.push(object.id().as_str());
            if parent_map.has_product_placement(object.id().as_str()) {
                placed_objects.insert(object.id().as_str());
            }
        }
        for joint in joints {
            for reference in joint.references() {
                if reference.document().is_none() {
                    if let Some(name) = reference.object().filter(|name| {
                        !link_objects.contains(*name) && parent_map.has_product_placement(name)
                    }) {
                        component_objects.push(name);
                        placed_objects.insert(name);
                    }
                }
            }
        }
        component_objects.retain(|object| !dropped_link(object));
        component_objects.sort_unstable_by(Ord::cmp);
        component_objects.dedup();
        Ok(Self {
            record_by_object,
            object_by_id,
            datum_objects,
            link_objects,
            objects: component_objects,
            placed: placed_objects,
            link_prototypes,
        })
    }
}

/// The objects whose `Shape` a product definition can own: the components
/// that are not datums (§6.2). A decode that keeps no design reads this to
/// find the shapes it would transfer only to discard.
pub(crate) fn definition_shape_owners<'a>(
    records: &'a [ProductNodeRecord],
    joints: &'a [JointRecord],
    objects: &'a [ObjectRecord],
    properties: &'a [PropertyRecord],
) -> Result<HashSet<&'a str>, CodecError> {
    let properties_by_owner = properties_by_owner(properties);
    let parent_map = ParentMap::new(records, objects, &properties_by_owner);
    let components = Components::new(records, joints, objects, &parent_map)?;
    Ok(components
        .objects
        .into_iter()
        .filter(|object| !components.datum_objects.contains(object))
        .collect())
}

/// Position residual (mm) and axis-matrix residual for matching object and body transforms.
const EPS_RESIDUAL: f64 = 1.0e-9;
const EPS_RESIDUAL_AXES: f64 = 1.0e-12;

fn project(
    ctx: &DecodeContext<'_>,
    sources: &Sources<'_>,
    deferred: &mut Vec<Deferred>,
    unplaced_by: &mut HashMap<String, Vec<OccurrenceId>>,
    losses: &mut Vec<LossNote>,
) -> Result<Products, CodecError> {
    let Sources {
        nodes,
        joints,
        objects,
        properties,
        payloads,
        bodies,
        tessellations,
        selections,
    } = *sources;
    let records = nodes.records.as_slice();
    let properties_by_owner = properties_by_owner(properties);
    let parent_map = ParentMap::new(records, objects, &properties_by_owner);
    let Components {
        record_by_object,
        object_by_id,
        datum_objects,
        link_objects,
        objects: mut component_objects,
        placed: mut placed_objects,
        link_prototypes,
    } = Components::new(records, joints, objects, &parent_map)?;
    component_objects.extend(
        records
            .iter()
            .filter(|record| selections.get(&record.object).is_some_and(Option::is_some))
            .map(|record| record.object.as_str()),
    );
    component_objects.sort_unstable();
    component_objects.dedup();
    let dropped_link =
        |object: &str| link_objects.contains(object) && !record_by_object.contains_key(object);

    let mut placements_by_object = HashMap::new();
    let mut unplaced = nodes
        .unplaced
        .iter()
        .map(String::as_str)
        .collect::<HashSet<_>>();
    let mut read = HashSet::new();
    for owner in properties.iter().map(|property| property.owner.as_str()) {
        if !read.insert(owner) {
            continue;
        }
        if let Some(record) = record_by_object.get(owner) {
            if let Some(frame) = record.local_transform() {
                placements_by_object.insert(owner, frame.transform());
            }
            continue;
        }
        if object_by_id
            .get(owner)
            .is_some_and(|object| product_kind(&object.type_name).is_some())
        {
            continue;
        }
        let owned = properties_by_owner
            .get(owner)
            .map_or(&[][..], Vec::as_slice);
        match object_placement(owned, losses, deferred)? {
            Placed::Unstated => {}
            Placed::At(_, frame) => {
                placements_by_object.insert(owner, frame.transform());
            }
            Placed::Unknown => {
                unplaced.insert(owner);
            }
        }
    }
    let property_by_id = properties
        .iter()
        .map(|property| (property.id.as_str(), property))
        .collect::<HashMap<_, _>>();
    let mut body_owners = HashMap::new();
    for payload in payloads {
        if let Some(property) = property_by_id
            .get(payload.property.as_str())
            .filter(|property| property.name == "Shape")
        {
            if !datum_objects.contains(property.owner.as_str()) {
                body_owners
                    .entry(crate::native::id_key(&payload.id))
                    .or_insert(property.owner.as_str());
            }
        }
    }
    let mut bodies_by_owner = HashMap::<&str, Vec<&Body>>::new();
    for body in bodies {
        if let Some(owner) =
            crate::native::payload_of(body.id.as_str(), |key| body_owners.contains_key(key))
                .and_then(|key| body_owners.get(key))
        {
            bodies_by_owner.entry(owner).or_default().push(body);
        }
    }
    let mut residuals = HashMap::new();
    for (&owner, owned) in &bodies_by_owner {
        let location = owned[0].transform.unwrap_or_default();
        if location.is_proper_rigid()
            && owned
                .iter()
                .all(|body| body.transform.unwrap_or_default() == location)
        {
            placements_by_object.insert(owner, location);
            if !dropped_link(owner) {
                unplaced.remove(owner);
            }
            continue;
        }
        let from_object = placements_by_object
            .get(owner)
            .copied()
            .unwrap_or_default()
            .try_inverse_affine()
            .map_err(CodecError::malformed)?;
        for body in owned {
            let residual = from_object
                .compose(body.transform.unwrap_or_default())
                .map_err(CodecError::malformed)?;
            if !residual.agrees_with(Transform::default(), EPS_RESIDUAL, EPS_RESIDUAL_AXES) {
                residuals.insert(body.id.clone(), residual);
            }
        }
    }
    for shape in properties
        .iter()
        .filter(|property| property.name == "Shape")
    {
        let owner = shape.owner.as_str();
        if placements_by_object.contains_key(owner) || dropped_link(owner) {
            continue;
        }
        let owned = properties_by_owner
            .get(owner)
            .map_or(&[][..], Vec::as_slice);
        let transient_placement = owned.iter().any(|property| {
            matches!(property.name.as_str(), "Placement" | "LinkPlacement")
                && matches!(own_placement_matrix(property), Ok(None))
        });
        if transient_placement {
            unplaced.insert(owner);
            deferred.push(Deferred {
                object: owner.to_owned(),
                record: given_up(
                    shape,
                    malformed(
                        "cannot restore transient placement: Shape has no readable rigid root location",
                    ),
                    None,
                )?,
            });
        }
    }
    let copy_on_change_groups = records
        .iter()
        .filter_map(ProductNodeRecord::copy_on_change_group)
        .filter(|target| target.document().is_none())
        .filter_map(|target| target.object())
        .collect::<HashSet<_>>();
    let copied_objects = records
        .iter()
        .filter(|record| copy_on_change_groups.contains(record.object.as_str()))
        .flat_map(ProductNodeRecord::element_objects)
        .map(String::as_str)
        .collect::<HashSet<_>>();

    let definition_id = |object: &str| -> Result<ProductDefinitionId, CodecError> {
        ProductDefinitionId::mint(crate::native::model_id(
            "product_definition",
            object,
            "definition",
        ))
        .map_err(CodecError::malformed)
    };
    let container_occurrence_id = |object: &str| -> Result<OccurrenceId, CodecError> {
        OccurrenceId::mint(crate::native::model_id("occurrence", object, "container"))
            .map_err(CodecError::malformed)
    };
    for (carrier, listed) in &parent_map.conflicts {
        let listed = listed
            .iter()
            .map(|(member, holder)| format!("{member}, which {holder} holds"))
            .collect::<Vec<_>>()
            .join("; ");
        give_up(
            losses,
            carrier,
            malformed(format!(
                "it lists {listed}; FreeCAD keeps each in the group that holds it, \
                 and this list places none of them"
            )),
            None,
        )?;
    }

    let element_objects = listed_link_element_objects(records, objects);
    let followed_cycles = followed_link_cycle_nodes(&record_by_object);
    for record in records
        .iter()
        .filter(|record| followed_cycles.contains(record.object.as_str()))
    {
        deferred.push(Deferred {
            object: record.object.clone(),
            record: GivenUpRecord::new(
                Identity::try_from(record.object.as_str()).map_err(CodecError::malformed)?,
                Cause::Unreadable,
                "its chain of links that follow their linked objects returns to it",
            ),
        });
    }
    let tessellation_ids = tessellations
        .iter()
        .map(|tessellation| tessellation.id.as_str())
        .collect::<HashSet<_>>();
    let mesh_owners = properties
        .iter()
        .filter(|property| {
            property.type_name == "Mesh::PropertyMeshKernel"
                && tessellation_ids.contains(format!("{}:mesh", property.id).as_str())
        })
        .map(|property| property.owner.as_str())
        .collect::<HashSet<_>>();
    let shape_owners = bodies_by_owner
        .keys()
        .chain(&mesh_owners)
        .copied()
        .collect::<HashSet<_>>();
    let content_cycles = content_cycle_nodes(&record_by_object, &shape_owners);
    let array_objects = records
        .iter()
        .filter(|record| {
            matches!(record.node, ProductNode::Occurrence(_))
                && link_prototypes.contains(record.object.as_str())
                && !shape_owners.contains(record.object.as_str())
                && matches!(
                    restored_cardinality(
                        record,
                        properties_by_owner
                            .get(record.object.as_str())
                            .map_or(&[][..], Vec::as_slice)
                    ),
                    LinkArrayCardinality::Elements(_)
                )
        })
        .map(|record| record.object.as_str())
        .collect::<HashSet<_>>();
    placed_objects.extend(array_objects.iter().copied());
    let mut charged_links = HashSet::new();
    let mut transforms = HashMap::new();
    let mut occurrences = Vec::new();
    let mut containers: Vec<Option<&str>> = Vec::new();
    let mut externals = BTreeMap::<String, ProductDefinition>::new();
    for record in records
        .iter()
        .filter(|record| places_occurrences(record, &element_objects))
    {
        let owned = properties_by_owner
            .get(record.object.as_str())
            .map_or(&[][..], Vec::as_slice);
        let cardinality = restored_cardinality(record, owned);
        let count = occurrence_count(record, cardinality)?.get();
        let is_array = matches!(cardinality, LinkArrayCardinality::Elements(_));
        let expanded = show_element(record, owned);
        let grouped_array = array_objects.contains(record.object.as_str());
        let listing = if grouped_array {
            vec![Some(record.object.as_str())]
        } else {
            listing(record, &parent_map)
        };
        if listing.is_empty() {
            continue;
        }
        let is_product = matches!(record.node, ProductNode::Array(_));
        let own_placement = record
            .local_transform()
            .map(FiniteFrame::transform)
            .or_else(|| placements_by_object.get(record.object.as_str()).copied())
            .filter(|_| !is_product && !grouped_array)
            .unwrap_or_default();
        let record_unplaced =
            !is_product && !grouped_array && unplaced.contains(record.object.as_str());
        let resolved = linked_prototype(
            ctx,
            record,
            &record_by_object,
            &Placements {
                placed: &placements_by_object,
                unplaced: &unplaced,
                unknown_prototypes: &nodes.unknown_prototypes,
                followed_cycles: &followed_cycles,
                dropped_elements: &nodes.dropped_elements,
                content_cycles: &content_cycles,
                shape_owners: &shape_owners,
                objects: &object_by_id,
                properties: &properties_by_owner,
                selections,
            },
            &mut Links {
                transforms: &mut transforms,
                losses,
                depth: 0,
                charged: &mut charged_links,
                deferred,
            },
        )?;
        for index in 0..count {
            let element = count > 1;
            let element_object = (is_array && expanded)
                .then(|| record.element_objects().get(index))
                .flatten();
            let element_transform = match element_object {
                Some(object) if unplaced.contains(object.as_str()) => None,
                Some(object) => Some(
                    placements_by_object
                        .get(object.as_str())
                        .copied()
                        .unwrap_or_default(),
                ),
                None if !expanded && is_array => Some(
                    record
                        .element_transforms()
                        .get(index)
                        .map(|frame| frame.transform())
                        .unwrap_or_default(),
                ),
                None => Some(Transform::identity()),
            };
            let element_scale = match element_object {
                Some(object) => {
                    let element_properties = properties_by_owner
                        .get(object.as_str())
                        .map_or(&[][..], Vec::as_slice);
                    let restore_uniform = record_by_object
                        .get(object.as_str())
                        .is_some_and(|record| matches!(record.node, ProductNode::Occurrence(_)));
                    match scale_property(element_properties, restore_uniform) {
                        Stored::Absent => Some([1.0; 3]),
                        Stored::Read(scale) => Some(scale.map_or([1.0; 3], FiniteVector::get)),
                        Stored::Unreadable(property, error) => {
                            if !restore_uniform {
                                deferred.push(Deferred {
                                    object: property.owner.clone(),
                                    record: given_up(property, error, None)?,
                                });
                            }
                            None
                        }
                    }
                }
                None if !expanded && is_array => Some(
                    record
                        .element_scales()
                        .get(index)
                        .copied()
                        .map_or([1.0; 3], FiniteVector::get),
                ),
                None => Some([1.0; 3]),
            };
            let child = if element {
                index.to_string()
            } else {
                "instance".to_owned()
            };
            let primary = OccurrenceId::mint(crate::native::model_id(
                "occurrence",
                &record.object,
                &child,
            ))
            .map_err(CodecError::malformed)?;
            let (transform, cause) = match (
                record_unplaced,
                element_transform,
                element_scale,
                &resolved.transform,
            ) {
                (true, ..) => (None, Some(record.object.as_str())),
                (false, None, ..) | (false, _, None, _) => {
                    (None, element_object.map(String::as_str))
                }
                (false, _, _, Prototype::Unknown(cause)) => (None, Some(cause.as_str())),
                (
                    false,
                    Some(element_transform),
                    Some(element_scale),
                    Prototype::At(prototype_transform),
                ) => {
                    let scale = link_scale_transform(if grouped_array {
                        [1.0; 3]
                    } else {
                        record.scale().unwrap_or([1.0; 3])
                    })?;
                    let element_scale = link_scale_transform(element_scale)?;
                    let composed = own_placement
                        .compose(scale)
                        .and_then(|transform| transform.compose(element_transform))
                        .and_then(|transform| transform.compose(element_scale))
                        .and_then(|transform| transform.compose(*prototype_transform));
                    match composed {
                        Ok(transform) => (Some(transform), None),
                        Err(error) => {
                            let record = Identity::try_from(primary.as_str())
                                .map_err(CodecError::malformed)?;
                            losses.push(
                                GivenUpRecord::new(
                                    record,
                                    Cause::Undecoded,
                                    format_args!("its placement does not compose: {error}"),
                                )
                                .loss(),
                            );
                            (None, None)
                        }
                    }
                }
            };
            let prototype = if let Some(document) = record.external_document() {
                let document = external_document_reference(document.as_str(), document.attribute());
                let document = match record.prototype() {
                    Some(object) => document.with_object(object),
                    None => document,
                };
                external_definition(&mut externals, document)?
            } else if let Some(prototype) = resolved
                .object
                .as_deref()
                .filter(|object| !dropped_link(object))
            {
                definition_id(prototype)?
            } else {
                let unresolved = ProductDefinitionId::mint(crate::native::model_id(
                    "product_definition",
                    primary.as_str(),
                    "unresolved",
                ))
                .map_err(CodecError::malformed)?;
                let mut definition = ProductDefinition::new(
                    unresolved.clone(),
                    if record.prototype().is_some() {
                        Storage::Embedded
                    } else {
                        Storage::External(ExternalDocument::default())
                    },
                );
                if let Some(prototype) = record.prototype() {
                    definition.source_name = object_by_id
                        .get(prototype)
                        .map(|object| object.name().to_owned());
                    definition.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                } else if nodes.unknown_prototypes.contains(&record.object) {
                    definition.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                }
                externals.insert(unresolved.as_str().to_owned(), definition);
                unresolved
            };
            for (position, &container) in listing.iter().enumerate() {
                let id = if position == 0 {
                    primary.clone()
                } else {
                    listed_occurrence_id(&record.object, &child, container)?
                };
                if let Some(cause) = cause.filter(|_| transform.is_none()) {
                    unplaced_by
                        .entry(cause.to_owned())
                        .or_default()
                        .push(id.clone());
                }
                let mut occurrence = Occurrence::new(id, prototype.clone(), transform);
                occurrence.name = Some(record.object.clone());
                occurrence.native_ref = native_record_id(record.object.clone());
                if is_array && record.element_visibility().get(index) == Some(&false) {
                    occurrence.visible = Some(false);
                }
                occurrences.push(occurrence);
                containers.push(container);
            }
        }
    }

    let mut definitions = Vec::new();
    for &object in &component_objects {
        let record = record_by_object.get(object).copied();
        let kind = match record.map(|record| &record.node) {
            Some(ProductNode::Part(_)) => ProductDefinitionKind::Part,
            Some(ProductNode::Group(_)) => ProductDefinitionKind::Group,
            Some(ProductNode::LinkGroup { .. } | ProductNode::Array(_)) => {
                ProductDefinitionKind::LinkGroup
            }
            _ => ProductDefinitionKind::Object,
        };
        let source_object = object_by_id.get(object).copied();
        let owned = properties_by_owner
            .get(object)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut bom_properties = BTreeMap::new();
        for name in [
            cadmpeg_core::nonblank_literal!("Label2"),
            cadmpeg_core::nonblank_literal!("StockCode"),
            cadmpeg_core::nonblank_literal!("Vendor"),
            cadmpeg_core::nonblank_literal!("Manufacturer"),
        ] {
            if let Some(value) = metadata_string(owned, name.as_str()) {
                bom_properties.insert(name, value);
            }
        }
        let part_runtime = source_object
            .is_some_and(|object| product_kind(&object.type_name) == Some(ProductKind::Part));
        if part_runtime {
            if let Some(value) = metadata_string(owned, "PartNumber") {
                bom_properties.insert(cadmpeg_core::nonblank_literal!("PartNumber"), value);
            }
        }
        let part_number_carrier = if part_runtime { "Id" } else { "PartNumber" };
        let definition_bodies = bodies_by_owner
            .get(object)
            .map(|owned| owned.iter().map(|body| body.id.clone()).collect())
            .unwrap_or_default();
        definitions.push(ProductDefinition {
            id: definition_id(object)?,
            kind: Some(kind),
            source_name: source_object.map(|object| object.name().to_owned()),
            label: metadata_string(owned, "Label"),
            description: metadata_string(owned, "Description"),
            part_number: metadata_string(owned, part_number_carrier)
                .filter(|value| !value.is_empty()),
            title: None,
            bom_properties,
            bodies: selections
                .get(object)
                .and_then(Option::as_ref)
                .map_or(definition_bodies, |content| content.bodies.clone()),
            native_ref: native_record_id((*object).to_owned()),
            storage: cadmpeg_ir::products::Storage::Embedded,
            occurrences: Vec::new(),
            instance_bodies: Vec::new(),
            representations: None,
            default_representation: None,
            units: None,
            general_tolerance: None,
            unstated: None,
            active: None,
            generated_from: None,
        });
    }

    let with_geometry = definitions
        .iter()
        .filter(|d| !d.bodies.is_empty() || !d.instance_bodies.is_empty())
        .filter_map(|d| d.native_ref.as_ref().map(Identity::as_str))
        .collect::<HashSet<_>>();
    for prototype in link_prototypes {
        let has_geometry = mesh_owners.contains(prototype) || with_geometry.contains(prototype);
        if has_geometry
            && !link_objects.contains(prototype)
            && !copied_objects.contains(prototype)
            && parent_map.has_product_placement(prototype)
            && (placements_by_object.contains_key(prototype) || unplaced.contains(prototype))
        {
            placed_objects.insert(prototype);
        }
    }

    for object in component_objects
        .iter()
        .filter(|object| placed_objects.contains(**object))
    {
        let unknown = unplaced.contains(*object);
        let mut local_transform = (!unknown).then(|| {
            record_by_object
                .get(*object)
                .and_then(|record| record.local_transform())
                .map(FiniteFrame::transform)
                .or_else(|| placements_by_object.get(*object).copied())
                .unwrap_or_default()
        });
        if array_objects.contains(*object) {
            let scale = record_by_object
                .get(*object)
                .and_then(|record| record.scale())
                .unwrap_or([1.0; 3]);
            if let Some(placement) = local_transform {
                local_transform = match placement.compose(link_scale_transform(scale)?) {
                    Ok(transform) => Some(transform),
                    Err(error) => {
                        deferred.push(Deferred {
                            object: (*object).to_owned(),
                            record: GivenUpRecord::new(
                                Identity::try_from(*object).map_err(CodecError::malformed)?,
                                Cause::Undecoded,
                                format_args!("array placement and scale do not compose: {error}"),
                            ),
                        });
                        None
                    }
                };
            }
        }
        for (position, container) in parent_map.containers(object).into_iter().enumerate() {
            let id = if position == 0 {
                container_occurrence_id(object)?
            } else {
                listed_occurrence_id(object, "container", container)?
            };
            if unknown {
                unplaced_by
                    .entry((*object).to_owned())
                    .or_default()
                    .push(id.clone());
            }
            let mut occurrence = Occurrence::new(id, definition_id(object)?, local_transform);
            occurrence.name = Some((*object).to_owned());
            occurrence.native_ref = native_record_id((*object).to_owned());
            occurrences.push(occurrence);
            containers.push(container);
        }
    }
    let ordinals = {
        let mut by_source = HashMap::<&str, Vec<usize>>::new();
        for (index, occurrence) in occurrences.iter().enumerate() {
            if let Some(source) = occurrence.native_ref.as_ref().map(Identity::as_str) {
                by_source.entry(source).or_default().push(index);
            }
        }
        let mut assigned =
            ctx.alloc_filled(occurrences.len(), false, "freecad occurrence order")?;
        let mut ordinals =
            ctx.alloc_filled(occurrences.len(), 0_u32, "freecad occurrence ordinals")?;
        let mut next_ordinal = HashMap::<Option<String>, u32>::new();
        for &(container, ref members) in &parent_map.member_order {
            let mut ordinal = 0_u32;
            for member in members {
                for &index in by_source.get(member).into_iter().flatten() {
                    if assigned[index] || containers[index] != Some(container) {
                        continue;
                    }
                    assigned[index] = true;
                    ordinals[index] = ordinal;
                    ordinal = ordinal.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("product occurrence ordinal exceeds u32")
                    })?;
                }
            }
            next_ordinal.insert(Some(container.to_owned()), ordinal);
        }
        for index in 0..occurrences.len() {
            if assigned[index] {
                continue;
            }
            let ordinal = next_ordinal
                .entry(containers[index].map(str::to_owned))
                .or_default();
            ordinals[index] = *ordinal;
            *ordinal = ordinal
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("product occurrence ordinal exceeds u32"))?;
        }
        ordinals
    };
    let mut order = (0..occurrences.len()).collect::<Vec<_>>();
    order.sort_by_key(|&index| (ordinals[index], index));
    let mut root = None::<ProductDefinition>;
    let mut parents = HashMap::new();
    let mut by_owner = definitions
        .iter_mut()
        .rev()
        .map(|row| (row.id.clone(), row))
        .collect::<HashMap<_, _>>();
    for index in order {
        let id = occurrences[index].id.clone();
        match containers[index] {
            Some(container) => {
                let owner = definition_id(container)?;
                parents.insert(id.clone(), container_occurrence_id(container)?);
                if let Some(definition) = by_owner.get_mut(&owner) {
                    definition.occurrences.push(id);
                }
            }
            None => root
                .get_or_insert(ProductDefinition::root(
                    document_definition_id()?,
                    ExternalDocument::default(),
                ))
                .occurrences
                .push(id),
        }
    }
    definitions.extend(root);
    definitions.extend(externals.into_values());
    Ok(Products {
        definitions,
        occurrences,
        parents,
        residuals,
    })
}

fn external_definition(
    externals: &mut BTreeMap<String, ProductDefinition>,
    document: ExternalDocument,
) -> Result<ProductDefinitionId, CodecError> {
    let key = json::to_string(&document).map_err(CodecError::malformed)?;
    if let Some(definition) = externals.get(&key) {
        return Ok(definition.id.clone());
    }
    let id = ProductDefinitionId::mint(crate::native::model_id(
        "product_definition",
        "external",
        &key,
    ))
    .map_err(CodecError::malformed)?;
    let mut definition = ProductDefinition::new(id.clone(), Storage::External(document));
    definition.source_name = definition_source_name(&definition);
    externals.insert(key, definition);
    Ok(id)
}

fn definition_source_name(definition: &ProductDefinition) -> Option<String> {
    match &definition.storage {
        Storage::External(document) => document
            .object
            .as_ref()
            .map(|object| object.as_str().to_owned()),
        Storage::Embedded | Storage::File { .. } => None,
    }
}

pub(crate) fn localize_definition_bodies(products: &Products, bodies: &mut [Body]) {
    let localized = localized_bodies(&products.definitions, &products.occurrences);
    for body in bodies
        .iter_mut()
        .filter(|body| localized.contains(&body.id))
    {
        body.transform = products.residuals.get(&body.id).copied();
    }
}

pub(crate) fn localized_bodies<'a>(
    definitions: &'a [ProductDefinition],
    occurrences: &[Occurrence],
) -> HashSet<&'a BodyId> {
    let used = occurrences
        .iter()
        .map(|occurrence| &occurrence.prototype)
        .collect::<HashSet<_>>();
    definitions
        .iter()
        .filter(|definition| used.contains(&definition.id))
        .flat_map(|definition| definition.bodies.iter())
        .collect()
}

struct Placements<'a> {
    placed: &'a HashMap<&'a str, Transform>,
    unplaced: &'a HashSet<&'a str>,
    unknown_prototypes: &'a HashSet<String>,
    followed_cycles: &'a HashSet<&'a str>,
    dropped_elements: &'a HashMap<String, String>,
    content_cycles: &'a HashSet<&'a str>,
    shape_owners: &'a HashSet<&'a str>,
    objects: &'a HashMap<&'a str, &'a ObjectRecord>,
    properties: &'a HashMap<&'a str, Vec<&'a PropertyRecord>>,
    selections: &'a HashMap<String, Option<selections::Content>>,
}

struct Links<'a> {
    transforms: &'a mut HashMap<String, (ResolvedPrototype, u64)>,
    losses: &'a mut Vec<LossNote>,
    depth: u64,
    charged: &'a mut HashSet<String>,
    deferred: &'a mut Vec<Deferred>,
}

#[derive(Clone)]
enum Prototype {
    At(Transform),
    Unknown(String),
}

#[derive(Clone)]
struct ResolvedPrototype {
    object: Option<String>,
    transform: Prototype,
}

fn linked_prototype(
    ctx: &DecodeContext<'_>,
    record: &ProductNodeRecord,
    records: &HashMap<&str, &ProductNodeRecord>,
    placements: &Placements<'_>,
    links: &mut Links<'_>,
) -> Result<ResolvedPrototype, CodecError> {
    let _depth = ctx.enter_nested("resolve FCStd nested link transform")?;
    if let Some((value, depth)) = links.transforms.get(&record.object) {
        if *depth <= ctx.nesting_headroom() {
            links.depth = *depth;
            return Ok(value.clone());
        }
    }
    links.depth = 0;
    let result = compose_prototype(ctx, record, records, placements, links)?;
    links
        .transforms
        .insert(record.object.clone(), (result.clone(), links.depth));
    Ok(result)
}

fn compose_prototype(
    ctx: &DecodeContext<'_>,
    record: &ProductNodeRecord,
    records: &HashMap<&str, &ProductNodeRecord>,
    placements: &Placements<'_>,
    links: &mut Links<'_>,
) -> Result<ResolvedPrototype, CodecError> {
    let follows = record.link_transform() == Some(true);
    let mut resolved = ResolvedPrototype {
        object: record.prototype().map(str::to_owned),
        transform: Prototype::At(Transform::identity()),
    };
    if record.external_document().is_some() {
        resolved.object = None;
        return Ok(resolved);
    }
    let Some(prototype) = record.prototype() else {
        if follows && placements.unknown_prototypes.contains(&record.object) {
            resolved.transform = Prototype::Unknown(record.object.clone());
        }
        return Ok(resolved);
    };
    if placements.followed_cycles.contains(record.object.as_str()) {
        resolved.object = None;
        resolved.transform = Prototype::Unknown(record.object.clone());
        return Ok(resolved);
    }

    let target = records.get(prototype).copied();
    let own_shape = placements.shape_owners.contains(prototype);
    let cyclic = placements.content_cycles.contains(record.object.as_str());
    if cyclic {
        resolved.object = None;
        links
            .losses
            .push(FreecadLossCode::FeatureLinkContentUnresolved.note(format!(
                "link {} has a cyclic content chain; no content is selected",
                record.object
            )));
    }
    if !cyclic && !record.linked_subelements().is_empty() {
        resolved.object = placements
            .selections
            .get(&record.object)
            .and_then(Option::as_ref)
            .map(|_| record.object.clone());
        if let Some(content) = placements
            .selections
            .get(&record.object)
            .and_then(Option::as_ref)
            .filter(|_| follows)
        {
            resolved.transform = Prototype::At(content.root);
        }
        return Ok(resolved);
    }
    let mut nested = Prototype::At(Transform::identity());
    let mut scale = [1.0; 3];
    if let Some(target) = target {
        let owned = placements
            .properties
            .get(prototype)
            .map_or(&[][..], Vec::as_slice);
        let array = matches!(target.node, ProductNode::Occurrence(_))
            && matches!(
                restored_cardinality(target, owned),
                LinkArrayCardinality::Elements(_)
            );
        let boundary = array
            && !own_shape
            && !cyclic
            && !placements.content_cycles.contains(prototype)
            && !placements.followed_cycles.contains(prototype);
        if boundary {
            scale = target.scale().unwrap_or([1.0; 3]);
        }
        // A cyclic chain is followed for its placement only, which ends at a link that does not
        // follow its linked object.
        if matches!(target.node, ProductNode::Occurrence(_))
            && !own_shape
            && !boundary
            && (follows || !cyclic)
        {
            let content = linked_prototype(ctx, target, records, placements, links)?;
            links.depth += 1;
            nested = content.transform;
            if !cyclic {
                resolved.object = content.object;
                scale = target.scale().unwrap_or([1.0; 3]);
            }
            if target.external_document().is_some() {
                links
                    .losses
                    .push(FreecadLossCode::FeatureLinkContentUnresolved.note(format!(
                        "link {} targets external link {prototype}; no local content is selected",
                        record.object
                    )));
            }
        }
    } else if !placements.objects.contains_key(prototype) {
        links
            .losses
            .push(FreecadLossCode::FeatureLinkContentUnresolved.note(format!(
                "link {} targets missing object {prototype}; no content is selected",
                record.object
            )));
    }
    if !follows && cyclic {
        return Ok(resolved);
    }
    let nested = match nested {
        Prototype::At(nested) => nested,
        unknown @ Prototype::Unknown(_) => {
            resolved.transform = unknown;
            return Ok(resolved);
        }
    };
    // A link that does not follow its linked object leaves out that object's own placement
    // only. The scale and the content placement of a linked link still apply.
    let placement = if follows {
        if let Some(owner) = placements.dropped_elements.get(prototype) {
            resolved.transform = Prototype::Unknown(owner.clone());
            return Ok(resolved);
        }
        if placements.unplaced.contains(prototype) {
            resolved.transform = Prototype::Unknown(prototype.to_owned());
            return Ok(resolved);
        }
        // The bodies of an own shape are in the frame of its root location, which `placed` holds.
        target
            .filter(|_| !own_shape)
            .and_then(ProductNodeRecord::local_transform)
            .map(FiniteFrame::transform)
            .or_else(|| placements.placed.get(prototype).copied())
            .unwrap_or_default()
    } else {
        let unread_scale = !own_shape
            && placements.unplaced.contains(prototype)
            && target.is_some_and(|target| target.scale().is_none())
            && placements.properties.get(prototype).is_some_and(|owned| {
                owned
                    .iter()
                    .any(|property| matches!(property.name.as_str(), "Scale" | "ScaleVector"))
            });
        if unread_scale {
            resolved.transform = Prototype::Unknown(prototype.to_owned());
            return Ok(resolved);
        }
        Transform::identity()
    };
    resolved.transform = match placement
        .compose(link_scale_transform(scale)?)
        .and_then(|transform| transform.compose(nested))
    {
        Ok(transform) => Prototype::At(transform),
        Err(error) => {
            if links.charged.insert(record.object.clone()) {
                links.deferred.push(Deferred {
                    object: record.object.clone(),
                    record: GivenUpRecord::new(
                        Identity::try_from(record.object.as_str())
                            .map_err(CodecError::malformed)?,
                        Cause::Undecoded,
                        format_args!(
                            "the placement of its linked object {prototype} does not compose: \
                             {error}"
                        ),
                    ),
                });
            }
            Prototype::Unknown(record.object.clone())
        }
    };
    Ok(resolved)
}

fn listed_occurrence_id(
    object: &str,
    child: &str,
    container: Option<&str>,
) -> Result<OccurrenceId, CodecError> {
    let container = container.map_or("", crate::native::id_key);
    OccurrenceId::mint(crate::native::model_id(
        "occurrence",
        object,
        format!("{child}/{container}"),
    ))
    .map_err(CodecError::malformed)
}

pub(crate) fn is_listing_copy(id: &str) -> bool {
    id.rsplit_once(':')
        .is_some_and(|(_, child)| child.contains('/'))
}

pub(crate) fn is_array_copy(
    occurrence: &Occurrence,
    parents: &HashMap<OccurrenceId, OccurrenceId>,
) -> bool {
    occurrence
        .native_ref
        .as_ref()
        .zip(parents.get(&occurrence.id))
        .is_some_and(|(object, parent)| {
            parent.as_str() == crate::native::model_id("occurrence", object.as_str(), "container")
        })
}

fn places_occurrences(record: &ProductNodeRecord, element_objects: &HashSet<&str>) -> bool {
    match record.node {
        ProductNode::Occurrence(_) => !element_objects.contains(record.object.as_str()),
        ProductNode::Array(_) => true,
        ProductNode::Group(_) | ProductNode::Part(_) | ProductNode::LinkGroup { .. } => false,
    }
}

fn listing<'a>(record: &'a ProductNodeRecord, parents: &ParentMap<'a>) -> Vec<Option<&'a str>> {
    let containers = parents.containers(&record.object);
    if matches!(record.node, ProductNode::Array(_)) && !containers.is_empty() {
        return vec![Some(record.object.as_str())];
    }
    containers
}

pub(crate) struct ParentMap<'a> {
    coordinate: HashMap<&'a str, &'a str>,
    parts: HashSet<&'a str>,
    link_groups: HashMap<&'a str, Vec<&'a str>>,
    copy_on_change_groups: HashSet<&'a str>,
    member_order: Vec<(&'a str, Vec<&'a str>)>,
    conflicts: Vec<(&'a PropertyRecord, Vec<(&'a str, &'a str)>)>,
}

impl<'a> ParentMap<'a> {
    pub(crate) fn new(
        records: &'a [ProductNodeRecord],
        objects: &'a [ObjectRecord],
        properties: &'a HashMap<&'a str, Vec<&'a PropertyRecord>>,
    ) -> Self {
        let mut by_object = HashMap::new();
        for record in records {
            by_object.entry(record.object.as_str()).or_insert(record);
        }
        let mut map = Self {
            coordinate: HashMap::new(),
            parts: HashSet::new(),
            link_groups: HashMap::new(),
            copy_on_change_groups: records
                .iter()
                .filter_map(ProductNodeRecord::copy_on_change_group)
                .filter(|target| target.document().is_none())
                .filter_map(|target| target.object())
                .collect(),
            member_order: Vec::new(),
            conflicts: Vec::new(),
        };
        let mut in_document_order = objects.iter().collect::<Vec<_>>();
        in_document_order.sort_by_key(|object| object.order);
        for object in in_document_order {
            let id = object.id().as_str();
            let owned = properties.get(id).map_or(&[][..], Vec::as_slice);
            let record = by_object.get(id).copied();
            let (carrier, listed): (Option<&'a PropertyRecord>, Vec<&'a str>) =
                match record.map(|record| &record.node) {
                    Some(ProductNode::Part(container)) => {
                        map.parts.insert(id);
                        (
                            owned
                                .iter()
                                .copied()
                                .find(|property| property.name == "Group"),
                            container.members.iter().map(String::as_str).collect(),
                        )
                    }
                    Some(ProductNode::LinkGroup {
                        container,
                        element_objects,
                    }) => {
                        let members = container
                            .members
                            .iter()
                            .chain(element_objects)
                            .map(String::as_str)
                            .collect::<Vec<_>>();
                        for &member in &members {
                            let groups = map.link_groups.entry(member).or_default();
                            if !groups.contains(&id) {
                                groups.push(id);
                            }
                        }
                        map.member_order.push((id, members));
                        continue;
                    }
                    _ if object.type_name == "PartDesign::Body" => {
                        match crate::native::body_membership_property(owned) {
                            Some(group) => (
                                Some(group),
                                group
                                    .links()
                                    .iter()
                                    .flatten()
                                    .filter_map(|link| link.object())
                                    .collect(),
                            ),
                            None => continue,
                        }
                    }
                    _ => continue,
                };
            let mut conflicting = Vec::new();
            for &member in &listed {
                match map.coordinate.get(member).copied() {
                    None => {
                        map.coordinate.insert(member, id);
                    }
                    Some(holder) if holder != id && !conflicting.contains(&(member, holder)) => {
                        conflicting.push((member, holder));
                    }
                    Some(_) => {}
                }
            }
            if map.parts.contains(id) {
                map.member_order.push((id, listed));
            }
            if let Some(carrier) = carrier.filter(|_| !conflicting.is_empty()) {
                map.conflicts.push((carrier, conflicting));
            }
        }
        map
    }

    pub(crate) fn coordinate(&self, object: &str) -> Option<&'a str> {
        self.coordinate.get(object).copied()
    }

    fn has_product_placement(&self, object: &str) -> bool {
        self.coordinate(object)
            .is_none_or(|holder| self.parts.contains(holder))
            || self.link_groups.contains_key(object)
    }

    pub(crate) fn containers(&self, object: &str) -> Vec<Option<&'a str>> {
        let mut found = self
            .coordinate(object)
            .filter(|holder| self.parts.contains(holder))
            .into_iter()
            .collect::<Vec<_>>();
        let groups = self.link_groups.get(object).map_or(&[][..], Vec::as_slice);
        found.extend(
            groups
                .iter()
                .copied()
                .filter(|group| !self.copy_on_change_groups.contains(group)),
        );
        if found.is_empty() {
            found.extend(groups.first().copied());
        }
        if found.is_empty() && self.has_product_placement(object) {
            return vec![None];
        }
        found.into_iter().map(Some).collect()
    }
}

fn link_scale_transform([x, y, z]: [f64; 3]) -> Result<Transform, CodecError> {
    Transform::affine([[x, 0.0, 0.0, 0.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0]])
        .ok_or_else(|| malformed("link scale must be finite"))
}

fn listed_link_element_objects<'a>(
    records: &'a [ProductNodeRecord],
    objects: &[ObjectRecord],
) -> HashSet<&'a str> {
    let objects_by_id = objects
        .iter()
        .map(|object| (object.id().as_str(), object))
        .collect::<HashMap<_, _>>();
    let mut listed_elements = HashSet::new();
    for record in records.iter().filter(|record| {
        matches!(record.node, ProductNode::Occurrence(_))
            && objects_by_id
                .get(record.object.as_str())
                .is_some_and(|object| object.type_name == "App::Link")
    }) {
        for name in record.element_objects() {
            let Some(object) = objects_by_id.get(name.as_str()) else {
                continue;
            };
            if object.type_name != "App::LinkElement" {
                continue;
            }
            listed_elements.insert(name.as_str());
        }
    }
    listed_elements
}

fn show_element(record: &ProductNodeRecord, properties: &[&PropertyRecord]) -> bool {
    if matches!(record.node, ProductNode::Array(_)) {
        return false;
    }
    match stored(properties, "ShowElement", |property| {
        bool_value(property, "ShowElement")
    }) {
        Stored::Absent => true,
        Stored::Read(value) => value,
        Stored::Unreadable(..) => !record.element_objects().is_empty(),
    }
}

fn restored_cardinality(
    record: &ProductNodeRecord,
    properties: &[&PropertyRecord],
) -> LinkArrayCardinality {
    if !show_element(record, properties) {
        return record
            .element_cardinality()
            .unwrap_or(LinkArrayCardinality::Scalar);
    }
    NonZeroU64::new(cadmpeg_core::decode::u64_from_index(
        record.element_objects().len(),
    ))
    .map_or(LinkArrayCardinality::Scalar, LinkArrayCardinality::Elements)
}

fn occurrence_count(
    record: &ProductNodeRecord,
    cardinality: LinkArrayCardinality,
) -> Result<NonZeroUsize, CodecError> {
    let elements = match cardinality {
        LinkArrayCardinality::Scalar => return Ok(NonZeroUsize::MIN),
        LinkArrayCardinality::Elements(elements) => elements,
    };
    let count = NonZeroUsize::try_from(elements).map_err(|_| {
        CodecError::malformed(format_args!(
            "{} element count exceeds addressable size",
            record.id
        ))
    })?;
    if count.get() > MAX_LINK_ARRAY_ELEMENTS || u32::try_from(count.get()).is_err() {
        return Err(CodecError::malformed(format_args!(
            "{} link-array element count {count} exceeds {MAX_LINK_ARRAY_ELEMENTS}",
            record.id
        )));
    }
    Ok(count)
}

pub(crate) fn link_occurrence_count(
    records: &[ProductNodeRecord],
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
) -> Result<u64, CodecError> {
    let properties_by_owner = properties_by_owner(properties);
    let element_objects = listed_link_element_objects(records, objects);
    let parent_map = ParentMap::new(records, objects, &properties_by_owner);
    let targeted = records
        .iter()
        .filter(|record| record.external_document().is_none())
        .filter_map(ProductNodeRecord::prototype)
        .collect::<HashSet<_>>();
    let mut total = 0_u64;
    for record in records
        .iter()
        .filter(|record| places_occurrences(record, &element_objects))
    {
        let owned = properties_by_owner
            .get(record.object.as_str())
            .map_or(&[][..], Vec::as_slice);
        let cardinality = restored_cardinality(record, owned);
        let count =
            cadmpeg_core::decode::u64_from_index(occurrence_count(record, cardinality)?.get())
                .checked_mul(cadmpeg_core::decode::u64_from_index(
                    listing(record, &parent_map).len(),
                ))
                .ok_or_else(|| {
                    CodecError::malformed("FCStd link occurrence count overflows u64")
                })?;
        let count = count
            .checked_add(
                if matches!(record.node, ProductNode::Occurrence(_))
                    && targeted.contains(record.object.as_str())
                    && matches!(cardinality, LinkArrayCardinality::Elements(_))
                {
                    cadmpeg_core::decode::u64_from_index(
                        parent_map.containers(&record.object).len(),
                    )
                } else {
                    0
                },
            )
            .ok_or_else(|| CodecError::malformed("FCStd array container count overflows u64"))?;
        total = total
            .checked_add(count)
            .ok_or_else(|| CodecError::malformed("FCStd link occurrence count overflows u64"))?;
    }
    Ok(total)
}

pub(crate) fn external_document_reference(
    value: &str,
    attribute: Option<&str>,
) -> ExternalDocument {
    let value = value.to_owned();
    if attribute.is_some_and(|name| name.eq_ignore_ascii_case("file")) {
        ExternalDocument::path(value)
    } else {
        ExternalDocument::document_id(value)
    }
}

fn parse_placement_list(
    property: &PropertyRecord,
    entries: &BTreeMap<String, View<'_>>,
) -> Result<Vec<FiniteFrame>, CodecError> {
    let Some(view) = side_bytes(
        property,
        "App::PropertyPlacementList",
        "PlacementList",
        entries,
    )?
    else {
        return Ok(Vec::new());
    };
    real_list::read::<7>(view)
        .map_err(|fault| CodecError::malformed(format_args!("PlacementList {fault}")))?
        .iter()
        .map(|values| {
            placement_components(values.as_raw()).ok_or_else(|| {
                CodecError::Malformed("PlacementList contains an invalid placement value".into())
            })
        })
        .collect()
}

pub(crate) fn parse_vector_list(
    property: &PropertyRecord,
    entries: &BTreeMap<String, View<'_>>,
) -> Result<Vec<cadmpeg_ir::scalar::FiniteVector<3>>, CodecError> {
    let Some(view) = side_bytes(property, "App::PropertyVectorList", "VectorList", entries)? else {
        return Ok(Vec::new());
    };
    real_list::read(view)
        .map_err(|fault| CodecError::malformed(format_args!("{} {fault}", property.name)))
}

fn side_bytes<'a>(
    property: &PropertyRecord,
    expected_type: &str,
    name: &str,
    entries: &BTreeMap<String, View<'a>>,
) -> Result<Option<View<'a>>, CodecError> {
    require_root(property, expected_type, name, name)?;
    if property.side_entries().len() > 1 {
        return Err(CodecError::malformed(format_args!(
            "product property {} has multiple {name} side entries",
            property.id
        )));
    }
    let Some(entry) = property.side_entries().first() else {
        return Ok(None);
    };
    let Some(view) = entries.get(entry).copied() else {
        return Err(CodecError::malformed(format_args!(
            "{property_id} references missing {entry}",
            property_id = property.id
        )));
    };
    Ok(Some(view))
}

fn single_link<'a>(
    property: &'a PropertyRecord,
    expected_type: &str,
    root: &str,
    name: &str,
) -> Result<Option<&'a crate::native::LinkTarget>, CodecError> {
    require_root(property, expected_type, name, root)?;
    if property.links().len() != 1 {
        return Err(CodecError::malformed(format_args!(
            "product property {} requires one {name} target, found {}",
            property.id,
            property.links().len()
        )));
    }
    Ok(property.links()[0].as_ref())
}

fn link_list<'a>(
    property: &'a PropertyRecord,
    expected_type: &str,
    name: &str,
) -> Result<&'a [Option<crate::native::LinkTarget>], CodecError> {
    require_root(property, expected_type, name, "LinkList")?;
    if property
        .values()
        .iter()
        .skip(1)
        .any(|value| value.tag != "Link")
    {
        return Err(CodecError::malformed(format_args!(
            "product property {} has a non-Link child in {name}",
            property.id
        )));
    }
    Ok(property.links())
}

fn require_root(
    property: &PropertyRecord,
    expected_type: &str,
    name: &str,
    root: &str,
) -> Result<(), CodecError> {
    if property.type_name != expected_type {
        return Err(CodecError::malformed(format_args!(
            "product property {} has runtime type {}, expected {expected_type} for {name}",
            property.id, property.type_name
        )));
    }
    if property.values().first().map(|value| value.tag.as_str()) != Some(root)
        || property
            .values()
            .iter()
            .filter(|value| value.tag == root)
            .count()
            != 1
    {
        return Err(CodecError::malformed(format_args!(
            "product property {} requires one {root} value for {name}",
            property.id
        )));
    }
    Ok(())
}

fn single_value<'a>(
    property: &'a PropertyRecord,
    expected_type: &str,
    name: &str,
    root: &str,
) -> Result<&'a crate::native::ValueRecord, CodecError> {
    require_root(property, expected_type, name, root)?;
    property.sole_value(root).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "product property {} has multiple values for {name}",
            property.id
        ))
    })
}

#[derive(Debug, PartialEq, Eq)]
enum ProductKind {
    Group,
    Part,
    LinkGroup,
    Occurrence,
}

fn product_kind(kind: &str) -> Option<ProductKind> {
    match kind {
        "Assembly::AssemblyObject" | "Assembly::AssemblyLink" | "App::Part" => {
            Some(ProductKind::Part)
        }
        "App::DocumentObjectGroup" => Some(ProductKind::Group),
        "App::LinkGroup" => Some(ProductKind::LinkGroup),
        "App::Link" | "App::LinkElement" => Some(ProductKind::Occurrence),
        _ => None,
    }
}

fn metadata_string(properties: &[&PropertyRecord], name: &str) -> Option<String> {
    let property = properties.iter().find(|property| property.name == name)?;
    if property.type_name != "App::PropertyString" {
        return None;
    }
    let value = property.sole_value("String")?;
    value.attributes.get("value").cloned()
}

fn bool_value(property: &PropertyRecord, name: &str) -> Result<bool, CodecError> {
    let value = single_value(property, "App::PropertyBool", name, "Bool")?;
    let Some(value) = value.attributes.get("value") else {
        return Err(CodecError::malformed(format_args!(
            "product property {} has no Bool value",
            property.id
        )));
    };
    parse_bool(value).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "product property {} has an invalid Bool value",
            property.id
        ))
    })
}

fn element_count(property: &PropertyRecord) -> Result<u64, CodecError> {
    let value = single_value(
        property,
        "App::PropertyIntegerConstraint",
        "ElementCount",
        "Integer",
    )?;
    let Some(value) = value.attributes.get("value") else {
        return Err(CodecError::malformed(format_args!(
            "product property {} has no Integer value",
            property.id
        )));
    };
    let Ok(value) = value.parse::<i64>() else {
        return Err(CodecError::malformed(format_args!(
            "product property {} has an invalid Integer value",
            property.id
        )));
    };
    let count = u64::try_from(value).map_err(|_| malformed("negative ElementCount"))?;
    if usize::try_from(count).map_or(true, |count| count > MAX_LINK_ARRAY_ELEMENTS) {
        return Err(CodecError::malformed(format_args!(
            "{} link-array element count {count} exceeds {MAX_LINK_ARRAY_ELEMENTS}",
            property.id
        )));
    }
    Ok(count)
}

fn copy_on_change_value(property: &PropertyRecord) -> Result<NativeCopyOnChangePolicy, CodecError> {
    let raw = Enumeration::of(property)
        .and_then(|_| property.values()[0].attributes.get("value"))
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "product property {} has no enumeration value",
                property.id
            ))
        })?;
    NativeCopyOnChangePolicy::from_raw(raw.clone()).map_err(CodecError::malformed)
}

fn scale_property<'a>(
    owned: &[&'a PropertyRecord],
    restore_uniform: bool,
) -> Stored<'a, Option<FiniteVector<3>>> {
    let vector = match stored(owned, "ScaleVector", vector_property) {
        Stored::Absent => None,
        Stored::Read(vector) => Some(vector),
        Stored::Unreadable(property, error) => return Stored::Unreadable(property, error),
    };
    let restore_uniform = restore_uniform
        && vector.is_some_and(|vector| {
            let [x, y, z] = vector.get();
            x == y && y == z
        });
    if vector.is_some() && !restore_uniform {
        return Stored::Read(vector);
    }
    match stored(owned, "Scale", |property| {
        let value = single_value(property, "App::PropertyFloat", "Scale", "Float")?;
        let Some(value) = value.attributes.get("value") else {
            return Err(CodecError::malformed(format_args!(
                "product property {} has no Float value",
                property.id
            )));
        };
        parse_finite(value, property, "Scale")
    }) {
        Stored::Absent => Stored::Read(restore_uniform.then_some([FiniteReal::ONE; 3].into())),
        Stored::Read(value) => Stored::Read(Some([value; 3].into())),
        Stored::Unreadable(property, error) => Stored::Unreadable(property, error),
    }
}

fn vector_property(property: &PropertyRecord) -> Result<FiniteVector<3>, CodecError> {
    let value = single_value(
        property,
        "App::PropertyVector",
        "ScaleVector",
        "PropertyVector",
    )?;
    let component = |name: &str| {
        let Some(value) = value.attributes.get(name) else {
            return Err(CodecError::malformed(format_args!(
                "product property {} has no {name} vector component",
                property.id
            )));
        };
        parse_finite(value, property, "ScaleVector")
    };
    Ok([
        component("valueX")?,
        component("valueY")?,
        component("valueZ")?,
    ]
    .into())
}

fn parse_finite(
    value: &str,
    property: &PropertyRecord,
    name: &str,
) -> Result<FiniteReal, CodecError> {
    let Some(value) = value.parse::<f64>().ok().and_then(FiniteReal::new) else {
        return Err(CodecError::malformed(format_args!(
            "product property {} has an invalid finite value for {name}",
            property.id
        )));
    };
    Ok(value)
}

fn bool_list(property: &PropertyRecord, name: &str) -> Result<Vec<bool>, CodecError> {
    let value = single_value(property, "App::PropertyBoolList", name, "BoolList")?;
    let Some(encoded) = value.attributes.get("value") else {
        return Err(CodecError::malformed(format_args!(
            "product property {} has no BoolList value",
            property.id
        )));
    };
    if encoded.bytes().any(|byte| !matches!(byte, b'0' | b'1')) {
        return Err(CodecError::malformed(format_args!(
            "product property {} has an invalid BoolList bit string",
            property.id
        )));
    }
    // FreeCAD writes the most-significant bit first: the rightmost source bit
    // belongs to element zero. The raw XML remains on the property record;
    // this projection follows the element order used by the other carriers.
    let mut values = Vec::new();
    values.extend(encoded.bytes().rev().map(|byte| byte == b'1'));
    Ok(values)
}

pub(crate) fn product_cycle_nodes<'a>(
    nodes: &HashMap<&'a str, &'a ProductNodeRecord>,
) -> HashSet<&'a str> {
    let given_up = followed_link_cycle_nodes(nodes);
    let given_up = &given_up;
    let placed = nodes.iter().map(|(&object, &node)| {
        let prototype = node
            .prototype()
            .filter(|_| node.external_document().is_none() && !given_up.contains(object));
        let named = node.members().iter().chain(node.element_objects());
        (object, named.map(String::as_str).chain(prototype))
    });
    keyed_cycles(placed).members().collect()
}

/// The links whose content chain returns to them. A chain ends at a shape of its own.
fn content_cycle_nodes<'a>(
    nodes: &HashMap<&'a str, &'a ProductNodeRecord>,
    shape_owners: &HashSet<&str>,
) -> HashSet<&'a str> {
    let linked = nodes.iter().map(|(&object, &node)| {
        let prototype = node.prototype().filter(|prototype| {
            matches!(node.node, ProductNode::Occurrence(_))
                && node.external_document().is_none()
                && !shape_owners.contains(prototype)
        });
        (object, prototype)
    });
    keyed_cycles(linked).members().collect()
}

fn followed_link_cycle_nodes<'a>(
    nodes: &HashMap<&'a str, &'a ProductNodeRecord>,
) -> HashSet<&'a str> {
    let followed = nodes.iter().map(|(&object, &node)| {
        let prototype = node
            .prototype()
            .filter(|_| node.link_transform() == Some(true) && node.external_document().is_none());
        (object, prototype)
    });
    keyed_cycles(followed).members().collect()
}

#[cfg(test)]
pub(crate) mod tests;
