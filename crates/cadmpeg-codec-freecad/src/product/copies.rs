// SPDX-License-Identifier: Apache-2.0
//! `Draft` arrays and mirrored products, read as products that place copies
//! of one object.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector, UnitVector3};
use cadmpeg_ir::transform::Transform;

use super::{
    bool_list, bool_value, object_placement, parse_placement_list, parse_vector_list,
    product_cycle_nodes, product_kind, scale_property, single_link, single_value, stored,
    ParentMap, Placed, ProductKind, ProductNodes, Stored, MAX_LINK_ARRAY_ELEMENTS,
};
use crate::loss::FreecadLossCode;
use crate::native::frame::FiniteFrame;
use crate::native::{
    malformed, parse_finite, EntryRecord, LinkArray, LinkOccurrence, LinkTarget, ObjectRecord,
    ProductNode, ProductNodeRecord, PropertyRecord,
};

pub(crate) struct ComponentMirror {
    pub(crate) object: String,
    pub(crate) source: String,
    pub(crate) origin: FinitePoint3,
    pub(crate) normal: UnitVector3,
}

pub(crate) enum Refusal {
    Reason(String),
    Stop(CodecError),
}

impl From<CodecError> for Refusal {
    fn from(error: CodecError) -> Self {
        match error {
            CodecError::Malformed(reason) => Self::Reason(reason),
            error if crate::brep::pipeline::costs_one_shape(&error) => {
                Self::Reason(error.to_string())
            }
            error => Self::Stop(error),
        }
    }
}

impl From<&str> for Refusal {
    fn from(reason: &str) -> Self {
        Self::Reason(reason.to_owned())
    }
}

struct Document<'a> {
    objects: HashMap<&'a str, &'a ObjectRecord>,
    properties: HashMap<&'a str, Vec<&'a PropertyRecord>>,
    entries: &'a BTreeMap<String, View<'a>>,
    shapes: &'a [EntryRecord<'a>],
    takers: HashMap<&'a str, &'a str>,
}

impl<'a> Document<'a> {
    fn owned(&self, object: &str) -> &[&'a PropertyRecord] {
        self.properties.get(object).map_or(&[][..], Vec::as_slice)
    }

    fn shape(&self, object: &str) -> Option<&'a PropertyRecord> {
        self.owned(object).iter().copied().find(|property| {
            property.name == "Shape"
                && property.type_name == "Part::PropertyPartShape"
                && !property.side_entries().is_empty()
        })
    }

    fn placement(&self, ctx: &DecodeContext<'_>, object: &str) -> Result<Transform, Refusal> {
        let Some(property) = self
            .owned(object)
            .iter()
            .find(|property| property.name == "Placement")
        else {
            return Ok(Transform::identity());
        };
        if let Some(frame) = crate::placement::own_placement_matrix(property)? {
            return Ok(frame.transform());
        }
        let Some(shape) = self
            .owned(object)
            .iter()
            .find(|property| property.name == "Shape")
        else {
            return Ok(Transform::identity());
        };
        let payload = crate::brep::stored_payload(ctx, shape, self.shapes)?
            .ok_or("its Base Shape has no readable payload for the transient placement")?;
        let tables = cadmpeg_brep::Tables::from_shape(&payload)
            .ok_or("its Base Shape is null and states no transient placement")?;
        let [root] = tables.roots else {
            return Err("its Base Shape has no single root for the transient placement".into());
        };
        let location = root.location.resolve(tables.locations)?;
        if !location.is_proper_rigid() {
            return Err("its Base Shape root location is not rigid".into());
        }
        Ok(location)
    }
}

pub(crate) fn repeats_copies(property: &PropertyRecord, records: &[ProductNodeRecord]) -> bool {
    property.name == "Shape"
        && records.iter().any(|record| {
            matches!(record.node, ProductNode::Array(_)) && record.object == property.owner
        })
}

#[derive(Clone, Copy)]
pub(crate) struct CopySources<'a> {
    pub(crate) objects: &'a [ObjectRecord],
    pub(crate) properties: &'a [PropertyRecord],
    pub(crate) entries: &'a BTreeMap<String, View<'a>>,
    pub(crate) shapes: &'a [EntryRecord<'a>],
}

pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    nodes: &mut ProductNodes,
    sources: CopySources<'_>,
    is_design_object: impl Fn(&str) -> bool,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let CopySources {
        objects,
        properties,
        entries,
        shapes,
    } = sources;
    let by_owner = crate::native::properties_by_owner(properties);
    let arrays = objects
        .iter()
        .filter(|object| {
            let owned = by_owner.get(object.id().as_str());
            is_draft_array(object, owned.map_or(&[][..], Vec::as_slice))
        })
        .collect::<Vec<_>>();
    let mirrored = objects
        .iter()
        .any(|object| object.type_name == "Part::Mirroring");
    if arrays.is_empty() && !mirrored {
        return Ok(());
    }
    let array_ids = arrays
        .iter()
        .map(|object| object.id().as_str())
        .collect::<HashSet<_>>();
    let section_plane_ids = objects
        .iter()
        .filter(|object| {
            let owned = by_owner.get(object.id().as_str());
            is_arch_section_plane(object, owned.map_or(&[][..], Vec::as_slice))
        })
        .map(|object| object.id().as_str())
        .collect::<HashSet<_>>();
    let takers = properties
        .iter()
        .filter(|property| match property.name.as_str() {
            "Group" | "ElementList" | "LinkedObject" => false,
            "Objects" => {
                !(property.type_name == "App::PropertyLinkList"
                    && section_plane_ids.contains(property.owner.as_str()))
            }
            "Base" => !array_ids.contains(property.owner.as_str()),
            _ => true,
        })
        .flat_map(|property| {
            let owner = property.owner.as_str();
            let targets = property.links().iter().flatten();
            targets.filter_map(move |link| Some((link.object()?, owner)))
        })
        .filter(|(target, owner)| target != owner)
        .collect();
    let document = Document {
        objects: objects
            .iter()
            .map(|object| (object.id().as_str(), object))
            .collect(),
        properties: by_owner,
        entries,
        shapes,
        takers,
    };

    let mut records = Vec::new();
    let mut refused = BTreeMap::<&str, String>::new();
    {
        let parents = ParentMap::new(&nodes.records, objects, &document.properties);
        for object in arrays {
            let id = object.id().as_str();
            match array(ctx, &document, &parents, id) {
                Ok(link) => records.push(record(object, link)),
                Err(Refusal::Reason(reason)) => {
                    if consumed_path_array(ctx, &document, id, &is_design_object) {
                        nodes.consumed_path_arrays.insert(id.to_owned());
                    } else {
                        refused.insert(id, reason);
                    }
                }
                Err(Refusal::Stop(error)) => return Err(error),
            }
        }
    }
    refuse_unstated_bases(&document, &mut records, &mut refused);
    for (object, reason) in refused {
        let kept = if document.shape(object).is_some() {
            "its stored shape stands for them"
        } else {
            "the file stores no shape for them"
        };
        losses.push(FreecadLossCode::FeatureArrayCopiesUnstated.note(format!(
            "array {object} does not state its copies as occurrences: {reason}; {kept}"
        )));
    }
    for record in &mut records {
        let ProductNode::Array(link) = &mut record.node else {
            continue;
        };
        let owned = document.owned(&record.object);
        match object_placement(owned, losses, &mut nodes.deferred)? {
            Placed::Unstated => {}
            Placed::At(property, frame) => {
                link.placement_property = Some(property.id.clone());
                if link.local_transform.is_none() {
                    link.local_transform = Some(frame);
                }
            }
            Placed::Unknown if link.local_transform.is_none() => {
                nodes.unplaced.insert(record.object.clone());
            }
            Placed::Unknown => {}
        }
    }
    for record in &records {
        if record.element_transforms().len() < 2 {
            continue;
        }
        let owned = document.owned(&record.object);
        let path_array = document
            .objects
            .get(record.object.as_str())
            .is_some_and(|object| is_draft_path_array(object, owned));
        let lookup = |target: &str| Some((*document.objects.get(target)?, document.owned(target)));
        match super::array_layout::read(ctx, record, owned, path_array, lookup) {
            Ok(pattern) => {
                nodes.patterns.push(pattern);
            }
            Err(Refusal::Reason(reason)) => {
                losses.push(FreecadLossCode::FeatureArrayLayoutUnstated.note(format!(
                    "array {} is stated as placed copies and not as a pattern: {reason}",
                    record.object
                )));
            }
            Err(Refusal::Stop(error)) => return Err(error),
        }
    }
    nodes.records.extend(records);
    if mirrored {
        let (records, mirrors) = mirrors(&document, nodes, objects);
        nodes.records.extend(records);
        nodes.mirrors = mirrors;
    }
    let order = objects
        .iter()
        .enumerate()
        .map(|(index, object)| (object.id().as_str(), index))
        .collect::<HashMap<_, _>>();
    nodes
        .records
        .sort_by_key(|record| order.get(record.object.as_str()).copied());
    Ok(())
}

fn record(object: &ObjectRecord, link: LinkOccurrence) -> ProductNodeRecord {
    ProductNodeRecord {
        id: crate::native::native_id("product", object.name()),
        object: object.id().to_owned(),
        node: ProductNode::Array(Box::new(link)),
    }
}

pub(crate) fn is_draft_path_array(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    object.type_name == "Part::FeaturePython"
        && properties
            .iter()
            .filter(|property| property.name == "Proxy")
            .any(|proxy| proxy.is_python_class("draftobjects.patharray", "PathArray"))
}

fn is_arch_section_plane(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    object.type_name == "App::FeaturePython"
        && properties
            .iter()
            .filter(|property| property.name == "Proxy")
            .any(|proxy| proxy.is_python_class("ArchSectionPlane", "_SectionPlane"))
}

pub(crate) fn is_draft_array(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    (object.type_name == "Part::FeaturePython"
        && properties
            .iter()
            .filter(|property| property.name == "Proxy")
            .any(|proxy| {
                proxy.is_python_class("draftobjects.array", "Array")
                    || proxy.is_python_class("draftobjects.pointarray", "PointArray")
            }))
        || is_draft_path_array(object, properties)
}

fn array(
    ctx: &DecodeContext<'_>,
    document: &Document<'_>,
    parents: &ParentMap<'_>,
    object: &str,
) -> Result<LinkOccurrence, Refusal> {
    let owned = document.owned(object);
    if flag(owned, "Fuse")? {
        return Err("Fuse joins them into one solid".into());
    }
    if flag(owned, "ExpandArray")? {
        return Err("ExpandArray keeps their placements in other objects".into());
    }
    let path_array = document
        .objects
        .get(object)
        .is_some_and(|record| is_draft_path_array(record, owned));
    let target = array_base(owned, path_array)?;
    let base = target
        .as_ref()
        .filter(|target| target.document().is_none())
        .and_then(LinkTarget::object)
        .ok_or("Base names no object of the document")?;
    let source = document
        .objects
        .get(base)
        .ok_or("Base names an object the document does not hold")?;
    if product_kind(&source.type_name) == Some(ProductKind::Occurrence) {
        return Err("Base is a link".into());
    }
    if crate::type_names::is_datum_object(&source.type_name) || !parents.has_product_placement(base)
    {
        return Err("Base is no part of its own".into());
    }
    let count = value(stored(owned, "Count", count))?.ok_or("it stores no Count")?;
    let list = value(stored(owned, "PlacementList", |property| {
        parse_placement_list(property, document.entries)
    }))?
    .unwrap_or_default();
    let (copies, root) = match document.shape(object) {
        None if list.is_empty() => {
            return Err("it stores no PlacementList and no shape".into());
        }
        None => (list, None),
        Some(shape) => {
            if let Some(taker) = document.takers.get(object) {
                return Err(Refusal::Reason(format!("{taker} takes its shape")));
            }
            let (copies, root) = read_shape_copies(ctx, document, base, shape)?;
            if !list.is_empty() && !same_copies(&list, &copies) {
                return Err("its PlacementList and its shape place different copies".into());
            }
            (copies, Some(root))
        }
    };
    if u64_from_index(copies.len()) != count {
        return Err(Refusal::Reason(format!(
            "Count is {count} and the file places {}",
            copies.len()
        )));
    }
    let lists = root.is_none();
    let scale = value(scale_property(owned, true))?
        .flatten()
        .filter(|_| lists);
    let scales = value(stored(owned, "ScaleList", |property| {
        parse_vector_list(property, document.entries)
    }))?
    .filter(|_| lists)
    .unwrap_or_default();
    let visibility = value(stored(owned, "VisibilityList", |property| {
        bool_list(property, "VisibilityList")
    }))?
    .unwrap_or_default();
    Ok(LinkOccurrence {
        members: Vec::new(),
        prototype: Some(base.to_owned()),
        external_document: None,
        local_transform: root,
        placement_property: None,
        array: LinkArray::new(Some(count), copies, scales, visibility, Vec::new()),
        link_transform: Some(flag(owned, "LinkTransform")? && lists),
        linked_subelements: Vec::new(),
        claim_child: None,
        copy_on_change: None,
        scale,
    })
}

fn array_base(owned: &[&PropertyRecord], path_array: bool) -> Result<Option<LinkTarget>, Refusal> {
    value(stored(owned, "Base", |property| {
        let expected = if path_array && property.type_name == "App::PropertyLinkGlobal" {
            "App::PropertyLinkGlobal"
        } else {
            "App::PropertyLink"
        };
        Ok(single_link(property, expected, "Link", "Base")?.cloned())
    }))
    .map(Option::flatten)
}

fn read_shape_copies(
    ctx: &DecodeContext<'_>,
    document: &Document<'_>,
    base: &str,
    shape: &PropertyRecord,
) -> Result<(Vec<FiniteFrame>, FiniteFrame), Refusal> {
    let placement = document.placement(ctx, base)?;
    let base_orientation = document
        .shape(base)
        .map(|base_shape| crate::brep::copies::root_orientation(ctx, base_shape, document.shapes))
        .transpose()?
        .unwrap_or(cadmpeg_brep::TextOrientation::Forward);
    let stored =
        crate::brep::copies::read(ctx, shape, document.shapes, placement, base_orientation)?;
    let frame = |transform: Transform| {
        FiniteFrame::try_from(transform.rows())
            .map_err(|_| Refusal::from("a stored copy is not placed by a rigid motion"))
    };
    let copies = stored
        .copies
        .into_iter()
        .map(frame)
        .collect::<Result<Vec<_>, _>>()?;
    Ok((copies, frame(stored.root)?))
}

fn consumed_path_array(
    ctx: &DecodeContext<'_>,
    document: &Document<'_>,
    object: &str,
    is_design_object: &impl Fn(&str) -> bool,
) -> bool {
    if !document.takers.contains_key(object) {
        return false;
    }
    let Some(record) = document.objects.get(object) else {
        return false;
    };
    let owned = document.owned(object);
    if !is_draft_path_array(record, owned) {
        return false;
    }
    let Some(shape) = document.shape(object) else {
        return false;
    };
    if !matches!(flag(owned, "ExpandArray"), Ok(false)) || flag(owned, "Fuse").is_err() {
        return false;
    }
    let Ok(Some(target)) = array_base(owned, true) else {
        return false;
    };
    let Some(base) = target
        .document()
        .is_none()
        .then(|| target.object())
        .flatten()
        .filter(|_| target.subelements().is_empty())
    else {
        return false;
    };
    let Some(source) = document.objects.get(base) else {
        return false;
    };
    if !is_design_object(&source.type_name) {
        return false;
    }
    let lookup = |target: &str| Some((*document.objects.get(target)?, document.owned(target)));
    let Ok(layout) = super::array_layout::read_path(ctx, owned, 1, lookup) else {
        return false;
    };
    let Ok((copies, _)) = read_shape_copies(ctx, document, base, shape) else {
        return false;
    };
    super::array_layout::agree(&layout, &copies).is_ok()
}

fn same_copies(list: &[FiniteFrame], shape: &[FiniteFrame]) -> bool {
    list.len() == shape.len()
        && list
            .iter()
            .zip(shape)
            .all(|(left, right)| crate::brep::copies::agrees(left.transform(), right.transform()))
}

fn value<T>(value: Stored<'_, T>) -> Result<Option<T>, Refusal> {
    match value {
        Stored::Absent => Ok(None),
        Stored::Read(value) => Ok(Some(value)),
        Stored::Unreadable(_, error) => Err(error.into()),
    }
}

fn flag(owned: &[&PropertyRecord], name: &str) -> Result<bool, Refusal> {
    Ok(value(stored(owned, name, |property| bool_value(property, name)))?.unwrap_or(false))
}

fn count(property: &PropertyRecord) -> Result<u64, CodecError> {
    let stored = single_value(property, "App::PropertyInteger", "Count", "Integer")?;
    stored
        .attributes
        .get("value")
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|count| (1..=MAX_LINK_ARRAY_ELEMENTS).contains(count))
        .map(u64_from_index)
        .ok_or_else(|| malformed("Count is no admitted number of copies"))
}

fn refuse_unstated_bases<'a>(
    document: &Document<'a>,
    records: &mut Vec<ProductNodeRecord>,
    refused: &mut BTreeMap<&'a str, String>,
) {
    let mut dropped = HashSet::<&'a str>::new();
    {
        let index = records
            .iter()
            .map(|record| (record.object.as_str(), record))
            .collect::<HashMap<_, _>>();
        for object in product_cycle_nodes(&index) {
            if let Some((&id, _)) = document.objects.get_key_value(object) {
                refused.insert(id, "its Base leads back to it".to_owned());
                dropped.insert(id);
            }
        }
        let mut users = HashMap::<&str, Vec<&str>>::new();
        for record in records.iter() {
            if let Some(base) = record.prototype() {
                users.entry(base).or_default().push(&record.object);
            }
        }
        let mut pending = refused.keys().copied().collect::<Vec<_>>();
        while let Some(base) = pending.pop() {
            if document.shape(base).is_some() {
                continue;
            }
            for user in users.get(base).into_iter().flatten() {
                let Some((&id, _)) = document.objects.get_key_value(*user) else {
                    continue;
                };
                if dropped.insert(id) {
                    refused.insert(id, format!("its Base {base} states no copies and no shape"));
                    pending.push(id);
                }
            }
        }
    }
    records.retain(|record| !dropped.contains(record.object.as_str()));
}

fn mirrors(
    document: &Document<'_>,
    nodes: &ProductNodes,
    objects: &[ObjectRecord],
) -> (Vec<ProductNodeRecord>, Vec<ComponentMirror>) {
    let products = nodes
        .records
        .iter()
        .filter(|record| matches!(record.node, ProductNode::Part(_) | ProductNode::Array(_)))
        .map(|record| record.object.as_str())
        .collect::<HashSet<_>>();
    let parents = ParentMap::new(&nodes.records, objects, &document.properties);
    let mut records = Vec::new();
    let mut mirrors = Vec::new();
    for object in objects
        .iter()
        .filter(|object| object.type_name == "Part::Mirroring")
    {
        let id = object.id().as_str();
        let Some((mirror, link)) = mirror(id, document.owned(id)) else {
            continue;
        };
        let source = mirror.source.as_str();
        if document.takers.contains_key(id)
            || !products.contains(source)
            || !parents.has_product_placement(id)
            || parents.coordinate(id) != parents.coordinate(source)
        {
            continue;
        }
        records.push(record(object, link));
        mirrors.push(mirror);
    }
    (records, mirrors)
}

fn mirror(object: &str, owned: &[&PropertyRecord]) -> Option<(ComponentMirror, LinkOccurrence)> {
    let property = |name: &str| owned.iter().copied().find(|property| property.name == name);
    let [Some(source)] = property("Source")?.links() else {
        return None;
    };
    let source = source
        .object()
        .filter(|_| source.document().is_none() && source.subelements().is_empty())?;
    let selects_plane = property("MirrorPlane").is_some_and(|plane| {
        plane
            .links()
            .iter()
            .flatten()
            .any(|link| link.object().is_some())
    });
    let placement = match property("Placement") {
        Some(placement) => match crate::placement::own_placement_matrix(placement).ok()? {
            Some(frame) => frame,
            None if property("Shape").is_none() => FiniteFrame::default(),
            None => return None,
        },
        None => FiniteFrame::default(),
    };
    if selects_plane || placement.transform() != Transform::identity() {
        return None;
    }
    let origin = vector(property("Base")?)?;
    let normal = UnitVector3::normalized(vector(property("Normal")?)?)?;
    let n = normal.as_raw();
    let distance = 2.0 * (origin.x * n.x + origin.y * n.y + origin.z * n.z);
    let half_turn = FiniteFrame::try_from([
        [
            2.0 * n.x * n.x - 1.0,
            2.0 * n.x * n.y,
            2.0 * n.x * n.z,
            distance * n.x,
        ],
        [
            2.0 * n.y * n.x,
            2.0 * n.y * n.y - 1.0,
            2.0 * n.y * n.z,
            distance * n.y,
        ],
        [
            2.0 * n.z * n.x,
            2.0 * n.z * n.y,
            2.0 * n.z * n.z - 1.0,
            distance * n.z,
        ],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .ok()?;
    let link = LinkOccurrence {
        members: Vec::new(),
        prototype: Some(source.to_owned()),
        external_document: None,
        local_transform: Some(placement),
        placement_property: property("Placement").map(|placement| placement.id.clone()),
        array: LinkArray::new(
            Some(1),
            vec![half_turn],
            vec![FiniteVector::new([-1.0; 3])?],
            Vec::new(),
            Vec::new(),
        ),
        link_transform: Some(true),
        linked_subelements: Vec::new(),
        claim_child: None,
        copy_on_change: None,
        scale: None,
    };
    Some((
        ComponentMirror {
            object: object.to_owned(),
            source: source.to_owned(),
            origin: FiniteVector::new([origin.x, origin.y, origin.z])?.into(),
            normal,
        },
        link,
    ))
}

pub(super) fn vector(property: &PropertyRecord) -> Option<Vector3> {
    let [value] = property.values() else {
        return None;
    };
    let component = |name: &str| parse_finite(value.attributes.get(name)?);
    (value.tag == "PropertyVector").then_some(Vector3::new(
        component("valueX")?,
        component("valueY")?,
        component("valueZ")?,
    ))
}
