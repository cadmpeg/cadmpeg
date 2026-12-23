// SPDX-License-Identifier: Apache-2.0
//! The constraints between the components of a product
//! (`docs/formats/catia.md` §3.7.6 to §3.7.8).

use std::collections::{HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;

use cadmpeg_ir::units::FinitePoint3;

use super::connectors::{self, Linked, Proxies};
use super::graph::Graph;
use super::paths::{Instances, Owners, Step, Way};
use super::structure::{stated, Component, DocumentLink, Instance, Structure};
use crate::families::named_carrier::NamedCarrier;
use crate::layout::constraint_type_name as type_name;
use crate::native::named_records::NamedRecord;
use crate::object_graph::persistent_identity;
use crate::wire::stored_identity::StoredIdentity;

/// The class of a constraint that relates two elements or fixes one.
const CONSTRAINT: &str = "ConstraintASM";
/// The class of a constraint that keeps its components together.
const TOGETHER: &str = "AsmBloc";
/// The class of the record that joins a constraint to its connectors.
const CONNECTION: &str = "CONNECTION";
/// The families of a relation between components. The connection of an
/// assembly feature has families of other names.
const FAMILIES: [&str; 3] = [REFERENCE, RELATED, "_Children"];
const REFERENCE: &str = "_Reference";
const RELATED: &str = "_Related";
/// The family list of a connection.
pub(super) const FAMILY_LIST: &str = "_ToConnectorsFamily";
/// The connector list of a family.
const CONNECTOR_LIST: &str = "_ToConnectors";
/// The document that defines the constraint types.
const TYPE_DOCUMENT: [u8; 16] = [
    0x09, 0xdc, 0x64, 0x11, 0x00, 0x00, 0x01, 0x0b, 0x35, 0xdc, 0x49, 0xea, 0x00, 0x00, 0x00, 0x01,
];

/// The constraints of the definitions of one structure.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Constraints {
    pub(super) stated: Vec<Constraint>,
    /// Stored constraints that `stated` leaves out.
    pub(super) unread: u64,
    /// Connections that hold the inputs of an assembly feature.
    pub(super) feature_inputs: u64,
}

impl Constraints {
    /// The ways of more than one instance to a flexible component.
    pub(super) fn nested_flexible(&self) -> HashSet<Vec<Step>> {
        self.stated
            .iter()
            .filter(|constraint| constraint.within.len() > 1)
            .map(|constraint| constraint.within.clone())
            .collect()
    }

    pub(super) fn pairs(&self) -> impl Iterator<Item = &Pair> {
        self.stated.iter().filter_map(|constraint| {
            let Relation::Pair(pair) = &constraint.relation else {
                return None;
            };
            Some(pair.as_ref())
        })
    }

    /// The elements whose stored geometry is `geometry`.
    pub(super) fn elements(&self, of: impl Fn(&Geometry) -> bool) -> usize {
        self.pairs()
            .flat_map(|pair| &pair.elements)
            .filter(|element| of(&element.geometry))
            .count()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Constraint {
    pub(super) entity_id: u32,
    /// The definition whose components the constraint relates.
    pub(super) definition: u32,
    /// The instance whose flexible component repeats the constraint for this
    /// place. Empty for a constraint of the definition itself.
    pub(super) within: Vec<Step>,
    pub(super) name: Option<String>,
    activity: Attribute,
    pub(super) relation: Relation,
}

impl Constraint {
    /// Only the stored number zero makes a constraint inactive.
    pub(super) fn is_active(&self) -> bool {
        self.activity.is_active()
    }

    pub(super) fn has_unread_attribute(&self) -> bool {
        self.activity == Attribute::Unread
            || matches!(
                &self.relation,
                Relation::Pair(pair) if [pair.orientation, pair.mode].contains(&Attribute::Unread)
            )
    }
}

/// An integer that a field of a constraint record names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Attribute {
    /// The record has no such field.
    Absent,
    Integer(i32),
    /// The field names no integer that this decode reads.
    Unread,
}

impl Attribute {
    pub(super) fn integer(self) -> Option<i32> {
        match self {
            Self::Integer(value) => Some(value),
            Self::Absent | Self::Unread => None,
        }
    }

    fn is_active(self) -> bool {
        self != Self::Integer(0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Relation {
    Pair(Box<Pair>),
    /// The instance is fixed in space.
    Fix(u32),
    /// A fix that grounds no component of the definition: it is not active, or
    /// its component is inside another component or lost.
    Held {
        path: Vec<Step>,
        /// The stored reference number.
        reference: Attribute,
    },
    /// The instances move as one.
    Together(Vec<Vec<Step>>),
}

/// A relation between a reference element and a related element.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Pair {
    pub(super) kind: PairKind,
    pub(super) elements: [Element; 2],
    /// The stored orientation number.
    pub(super) orientation: Attribute,
    /// The stored mode number.
    pub(super) mode: Attribute,
    /// The stored type number, where the relation of the type is assumed.
    pub(super) assumed_type: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum PairKind {
    Coincidence,
    Contact,
    /// The surfaces touch along a line or at a point.
    Tangency,
    /// In millimetres.
    Offset(f64),
    /// In degrees.
    Angle(f64),
    Parallelism,
    Perpendicularity,
}

/// One element of a [`Pair`].
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Element {
    /// The component that has the element. Empty where the constraint has lost
    /// its element.
    pub(super) path: Vec<Step>,
    pub(super) name: Option<ElementName>,
    /// A point on the element in the coordinates of the component.
    pub(super) point: Option<FinitePoint3>,
    pub(super) geometry: Geometry,
}

/// What names an element in the document of its component.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ElementName {
    /// The stored identity of the element.
    Identity(Vec<u8>),
    /// The entity identity of the connector on the element.
    Connector(u32),
    /// The entity identity of the connector in the document of the product.
    OwnConnector(u32),
    /// The name of a publication.
    Publication(NonBlankString),
}

/// The geometry that the product stores for an element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Geometry {
    Read {
        carrier: NamedCarrier,
        /// The outward normal is opposite to the normal of `carrier`.
        reversed: bool,
    },
    /// A plane without its side.
    Unsided(NamedCarrier),
    /// Geometry that this decode does not read.
    Unread,
    /// The product stores none.
    Unstated,
}

impl Element {
    pub(super) fn carrier(&self) -> Option<&NamedCarrier> {
        match &self.geometry {
            Geometry::Read { carrier, .. } | Geometry::Unsided(carrier) => Some(carrier),
            Geometry::Unread | Geometry::Unstated => None,
        }
    }

    pub(super) fn is_plane(&self) -> bool {
        matches!(self.carrier(), Some(NamedCarrier::Plane(_)))
    }

    pub(super) fn is_line(&self) -> bool {
        matches!(self.carrier(), Some(NamedCarrier::Line { .. }))
    }

    /// Whether the element can be a plane.
    pub(super) fn may_be_plane(&self) -> bool {
        self.is_plane() || self.geometry == Geometry::Unstated
    }
}

/// The constraint type that a constraint record names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConstraintType {
    Offset,
    Coincidence,
    /// Between curved faces.
    SurfaceContact,
    Contact,
    PointContact,
    LineContact,
    Angle,
    Parallelism,
    Perpendicularity,
    Fix,
    AnnularContact,
}

impl ConstraintType {
    fn of(identity: &[u8]) -> Option<Self> {
        let identity = StoredIdentity::read(identity)?;
        (identity.document == TYPE_DOCUMENT).then_some(())?;
        if let Some(number) = identity.entity() {
            return match number {
                2 => Some(Self::Offset),
                4 => Some(Self::Coincidence),
                6 => Some(Self::SurfaceContact),
                7 => Some(Self::Contact),
                9 => Some(Self::PointContact),
                10 => Some(Self::LineContact),
                11 => Some(Self::Angle),
                13 => Some(Self::Parallelism),
                15 => Some(Self::Perpendicularity),
                16 => Some(Self::Fix),
                17 => Some(Self::AnnularContact),
                _ => None,
            };
        }
        let name: &[u8; type_name::LEN] = identity.name()?.try_into().ok()?;
        match name.strip_prefix(&type_name::PREFIX_VALUE)? {
            [0xce, 0x21] => Some(Self::Offset),
            [0xd3, 0xd6] => Some(Self::Coincidence),
            [0xd7, 0xcf] => Some(Self::SurfaceContact),
            [0xda, 0x02] => Some(Self::Contact),
            [0xfc, 0x88] => Some(Self::Fix),
            _ => None,
        }
    }

    /// The number of a type whose relation is assumed.
    fn assumed(self) -> Option<u16> {
        match self {
            Self::SurfaceContact => Some(6),
            Self::PointContact => Some(9),
            Self::Perpendicularity => Some(15),
            Self::AnnularContact => Some(17),
            _ => None,
        }
    }
}

/// The constraints that the connections of the product graph name in the other
/// graphs.
pub(super) fn read(
    data: &[u8],
    instances: &Instances<'_, '_, '_>,
    structure: &Structure,
) -> Result<Constraints, CodecError> {
    let (ctx, product) = (instances.ctx, instances.product);
    let connections = if product.graph.legacy {
        let listed = product
            .records()
            .iter()
            .flat_map(|record| record.fields().entities("_hasConnections"))
            .copied()
            .collect::<HashSet<_>>();
        product
            .records()
            .iter()
            .filter(|record| {
                record.class() == CONNECTION || listed.contains(&record.entity.entity_id)
            })
            .collect::<Vec<_>>()
    } else {
        product
            .records()
            .iter()
            .filter(|record| record.class() == CONNECTION)
            .collect::<Vec<_>>()
    };
    if connections.is_empty() {
        return Ok(Constraints::default());
    }
    let named = product.named;
    let mut relations: Vec<Graph<'_, '_>> = named
        .graphs()
        .iter()
        .filter(|graph| graph.id != product.graph.id)
        .filter(|graph| graph.names(CONSTRAINT) || graph.names(TOGETHER))
        .map(|graph| Graph { named, graph })
        .collect();
    if product.graph.legacy && (product.graph.names(CONSTRAINT) || product.graph.names(TOGETHER)) {
        relations.push(product);
    }
    let reader = Reader {
        product,
        instances,
        relations,
        links: Links::new(instances, structure)?,
        named_instances: named_instances(structure),
        proxies: connectors::read(ctx, data, named)?,
    };
    let mut constraints = Constraints::default();
    for connection in connections {
        match reader.constraint(connection)? {
            Some(constraint) => constraints.stated.push(constraint),
            None if reader.is_feature_input(connection) => constraints.feature_inputs += 1,
            None => constraints.unread += 1,
        }
    }
    Ok(constraints)
}

/// A constraint record and the graph that stores it.
#[derive(Clone, Copy)]
struct Stored<'r, 'a> {
    product: Graph<'r, 'a>,
    graph: Graph<'r, 'a>,
    record: &'r NamedRecord<'a>,
}

impl Stored<'_, '_> {
    /// The integer of the value record that field `name` selects.
    fn integer(self, name: &str) -> Attribute {
        let fields = self.record.fields();
        if !fields.contains(name) && fields.is_complete() {
            return Attribute::Absent;
        }
        let target = self.graph.named.target(self.record, name).or_else(|| {
            if !(self.graph.graph.legacy && self.product.graph.legacy) {
                return None;
            }
            let identity = StoredIdentity::read(fields.identity(name)?)?;
            let entity_id = identity.in_document.then_some(identity.entity()?)?;
            let record = self.product.record(entity_id)?;
            (record.class() == name).then_some(record)
        });
        target
            .and_then(|record| record.value()?.integer())
            .map_or(Attribute::Unread, Attribute::Integer)
    }

    /// The real that the only item of the `values` list stores.
    fn value(self) -> Option<f64> {
        let [entity_id] = self.record.fields().list("values")? else {
            return None;
        };
        self.graph.record(*entity_id)?.value()?.real()
    }
}

/// `None` in the result of a reading marks a connection that this decode does
/// not read.
struct Reader<'i, 'c, 'r, 'a> {
    product: Graph<'r, 'a>,
    instances: &'i Instances<'c, 'r, 'a>,
    /// The graphs that store constraint records.
    relations: Vec<Graph<'r, 'a>>,
    links: Links,
    /// The instances of each definition by name.
    named_instances: HashMap<(u32, &'i str), Option<&'i Instance>>,
    proxies: Proxies,
}

/// The place that owns a connection.
#[derive(Debug, Clone)]
struct Scope {
    definition: u32,
    /// The represented instance. Empty for the definition itself.
    within: Vec<Step>,
}

impl<'r, 'a> Reader<'_, '_, 'r, 'a> {
    fn constraint(
        &self,
        connection: &'r NamedRecord<'a>,
    ) -> Result<Option<Constraint>, CodecError> {
        let Some((scope, stored)) = self.stated(connection)? else {
            return Ok(None);
        };
        let activity = stored.integer("Activity");
        let relation = if stored.record.class() == TOGETHER {
            self.together(&scope, connection)?.map(Relation::Together)
        } else {
            match stored
                .record
                .fields()
                .identity("ftype")
                .and_then(ConstraintType::of)
            {
                None => None,
                Some(ConstraintType::Fix) => {
                    let reference = stored.integer("CstAttr_Reference");
                    self.fixed(&scope, connection, reference, activity)?
                }
                Some(kind) => self
                    .pair(&scope, connection, stored, kind)?
                    .map(|pair| Relation::Pair(Box::new(pair))),
            }
        };
        Ok(relation.map(|relation| Constraint {
            entity_id: connection.entity.entity_id,
            definition: scope.definition,
            within: scope.within,
            name: connection.second_name().as_deref().and_then(stated),
            activity,
            relation,
        }))
    }

    /// The place that owns `connection`, and its constraint record.
    fn stated(
        &self,
        connection: &'r NamedRecord<'a>,
    ) -> Result<Option<(Scope, Stored<'r, 'a>)>, CodecError> {
        let Some(stored) = self.record(connection) else {
            return Ok(None);
        };
        let owner = self.links.owner(connection.entity.entity_id);
        let scope = match owner {
            None => None,
            Some(Represented::Definition(definition)) => Some(Scope {
                definition,
                within: Vec::new(),
            }),
            Some(Represented::Instance(instance)) => match self.instances.path(instance)? {
                Way::From(definition, within) => Some(Scope { definition, within }),
                Way::Outside | Way::Unread => None,
            },
        };
        Ok(scope.map(|scope| (scope, stored)))
    }

    fn record(&self, connection: &'r NamedRecord<'a>) -> Option<Stored<'r, 'a>> {
        let identity = connection.fields().identity("_ShapeConnector")?;
        let entity_id = StoredIdentity::read(identity)?.entity()?;
        self.relations.iter().find_map(|graph| {
            let record = graph.record(entity_id)?;
            matches!(record.class(), CONSTRAINT | TOGETHER).then_some(Stored {
                product: self.product,
                graph: *graph,
                record,
            })
        })
    }

    /// Whether `connection` names no constraint and one of its families is not
    /// a family of a constraint.
    fn is_feature_input(&self, connection: &'r NamedRecord<'a>) -> bool {
        let fields = connection.fields();
        fields.is_complete()
            && !fields.contains("_ShapeConnector")
            && self.families(connection).is_some_and(|families| {
                families
                    .iter()
                    .any(|(name, _)| !FAMILIES.contains(&name.as_str()))
            })
    }

    /// The records that the connector families of `connection` list, by the
    /// name of the family.
    fn families(
        &self,
        connection: &'r NamedRecord<'a>,
    ) -> Option<Vec<(String, &'r NamedRecord<'a>)>> {
        connection
            .fields()
            .list(FAMILY_LIST)?
            .iter()
            .map(|family| {
                let family = self.product.record(*family)?;
                Some((family.second_name()?, family))
            })
            .collect()
    }

    fn pair(
        &self,
        scope: &Scope,
        connection: &'r NamedRecord<'a>,
        stored: Stored<'r, 'a>,
        kind: ConstraintType,
    ) -> Result<Option<Pair>, CodecError> {
        let families = self.families(connection).unwrap_or_default();
        let family = |name: &str| {
            (families.len() == 2)
                .then(|| families.iter().find(|(family, _)| family == name))
                .flatten()
        };
        let (Some((_, reference)), Some((_, related))) = (family(REFERENCE), family(RELATED))
        else {
            return Ok(None);
        };
        let (Some(first), Some(second)) = (
            self.element(scope, reference)?,
            self.element(scope, related)?,
        ) else {
            return Ok(None);
        };
        Ok(related_elements(stored, kind, [first, second]))
    }

    /// The element of `family`: the one on its only connector, the publication
    /// that it names in place of a connector, or no element.
    ///
    /// A connector of a flexible component can stand for a connector of the
    /// document, whose family links the proxy.
    fn element(
        &self,
        scope: &Scope,
        family: &'r NamedRecord<'a>,
    ) -> Result<Option<Element>, CodecError> {
        let mut link = proxy_link(family);
        let (path, name) = match connectors(family) {
            Some([connector]) => {
                let Some(path) = self.path(scope, *connector)? else {
                    return Ok(None);
                };
                let original = self
                    .product
                    .record(*connector)
                    .and_then(|record| persistent_identity(&record.object.head));
                let name = match original {
                    Some((Some(identity), _)) => DocumentLink::from_identity(identity)
                        .map(|link| ElementName::Connector(link.entity_id)),
                    Some((None, original)) => {
                        if let (ProxyLink::Unstated, Some(family)) =
                            (&link, self.links.family(self.product, original))
                        {
                            link = proxy_link(family);
                        }
                        None
                    }
                    None => None,
                };
                (path, name.or(Some(ElementName::OwnConnector(*connector))))
            }
            Some([]) => {
                let names = family.properties().texts(PUBLICATIONS).unwrap_or_default();
                match names.as_slice() {
                    [] => (Vec::new(), None),
                    [name] if name.trim().is_empty() => (Vec::new(), None),
                    [name] => {
                        let Some((path, name)) = self.publication(scope, name)? else {
                            return Ok(None);
                        };
                        (path, Some(ElementName::Publication(name)))
                    }
                    _ => return Ok(None),
                }
            }
            Some(_) | None => return Ok(None),
        };
        let mut element = Element {
            path,
            name,
            point: None,
            geometry: Geometry::Unstated,
        };
        let linked = match link {
            ProxyLink::Unstated => return Ok(Some(element)),
            ProxyLink::Unread => None,
            ProxyLink::Entity(entity_id) => self.proxies.get(entity_id),
        };
        element.geometry = match linked {
            Some(Linked::Proxy(proxy)) => {
                element.point = Some(proxy.point);
                if let Some(identity) = &proxy.element {
                    element.name = Some(ElementName::Identity(identity.clone()));
                }
                proxy
                    .carrier
                    .map_or(Geometry::Unread, |carrier| Geometry::Read {
                        carrier,
                        reversed: proxy.side < 0,
                    })
            }
            Some(Linked::Row(carrier @ NamedCarrier::Plane(_))) => Geometry::Unsided(carrier),
            Some(Linked::Row(carrier)) => Geometry::Read {
                carrier,
                reversed: false,
            },
            None => Geometry::Unread,
        };
        Ok(Some(element))
    }

    /// The component and the publication that `name` states: the names of the
    /// instances from the definition and the name of the publication, with `!`
    /// between them.
    fn publication(
        &self,
        scope: &Scope,
        name: &str,
    ) -> Result<Option<(Vec<Step>, NonBlankString)>, CodecError> {
        let mut names = name.split('!').collect::<Vec<_>>();
        let Some(publication) = names.pop().and_then(NonBlankString::new) else {
            return Ok(None);
        };
        if names.is_empty() || !scope.within.is_empty() {
            return Ok(None);
        }
        let mut definition = Some(scope.definition);
        let mut path = Vec::new();
        for name in names {
            self.instances
                .ctx
                .charge_entities(1, "walk CATIA publication path")?;
            let Some(owner) = definition else {
                let Some(name) = NonBlankString::new(name) else {
                    return Ok(None);
                };
                path.push(Step::Named(name));
                continue;
            };
            let Some(instance) = self.named_instances.get(&(owner, name)).copied().flatten() else {
                return Ok(None);
            };
            path.push(Step::Stored(instance.entity_id));
            definition = match instance.component {
                Component::Embedded(component) => Some(component),
                Component::Document(_) | Component::Unlinked { .. } | Component::Unread(_) => None,
            };
        }
        Ok(Some((path, publication)))
    }

    fn fixed(
        &self,
        scope: &Scope,
        connection: &'r NamedRecord<'a>,
        reference: Attribute,
        activity: Attribute,
    ) -> Result<Option<Relation>, CodecError> {
        let in_space = matches!(reference, Attribute::Absent | Attribute::Integer(0));
        if reference == Attribute::Unread || (!in_space && activity.is_active()) {
            return Ok(None);
        }
        let families = self.families(connection).unwrap_or_default();
        let [(name, family)] = families.as_slice() else {
            return Ok(None);
        };
        if name != REFERENCE {
            return Ok(None);
        }
        let path = match connectors(family) {
            Some([]) => Some(Vec::new()),
            Some([connector]) => self.path(scope, *connector)?,
            Some(_) | None => None,
        };
        Ok(path.map(|path| match path.as_slice() {
            [Step::Stored(instance)] if activity.is_active() => Relation::Fix(*instance),
            _ => Relation::Held { path, reference },
        }))
    }

    fn together(
        &self,
        scope: &Scope,
        connection: &'r NamedRecord<'a>,
    ) -> Result<Option<Vec<Vec<Step>>>, CodecError> {
        let families = self.families(connection).unwrap_or_default();
        let [(_, family)] = families.as_slice() else {
            return Ok(None);
        };
        let mut members = Vec::new();
        let mut known = HashSet::new();
        for connector in connectors(family).unwrap_or_default() {
            let Some(path) = self.path(scope, *connector)? else {
                return Ok(None);
            };
            let stored = path.iter().all(|step| matches!(step, Step::Stored(_)));
            if !stored || !known.insert(path.clone()) {
                return Ok(None);
            }
            members.push(path);
        }
        Ok((members.len() > 1).then_some(members))
    }

    /// The instances from the definition of `scope` to the component that
    /// lists `connector`.
    fn path(&self, scope: &Scope, connector: u32) -> Result<Option<Vec<Step>>, CodecError> {
        let Some(instance) = self.links.connectors.of_member(connector) else {
            return Ok(None);
        };
        Ok(match self.instances.path(instance)? {
            Way::From(owner, path)
                if owner == scope.definition && path.starts_with(&scope.within) =>
            {
                Some(path)
            }
            Way::From(..) | Way::Outside | Way::Unread => None,
        })
    }
}

/// The connectors that `family` lists. A family without the list has none.
fn connectors<'f>(family: &'f NamedRecord<'_>) -> Option<&'f [u32]> {
    let fields = family.fields();
    fields.list(CONNECTOR_LIST).or_else(|| {
        let absent = !fields.contains(CONNECTOR_LIST) || fields.selects_none(CONNECTOR_LIST);
        (fields.is_complete() && absent).then(Default::default)
    })
}

/// The instances of each definition by name. A name of two instances has
/// `None`.
fn named_instances(structure: &Structure) -> HashMap<(u32, &str), Option<&Instance>> {
    let mut named = HashMap::new();
    for definition in &structure.definitions {
        for instance in &definition.instances {
            let Some(name) = instance.name.as_deref() else {
                continue;
            };
            named
                .entry((definition.entity_id, name))
                .and_modify(|stored| *stored = None)
                .or_insert(Some(instance));
        }
    }
    named
}

/// The relation of type `kind` between two elements.
fn related_elements(
    stored: Stored<'_, '_>,
    kind: ConstraintType,
    elements: [Element; 2],
) -> Option<Pair> {
    let [first, second] = &elements;
    let planes = first.is_plane() && second.is_plane();
    let lines = first.is_line() && second.is_line();
    let read = first.carrier().is_some() && second.carrier().is_some();
    let assumed_type = kind.assumed();
    let kind = match kind {
        ConstraintType::Coincidence | ConstraintType::SurfaceContact => PairKind::Coincidence,
        ConstraintType::Contact if planes || !read => PairKind::Contact,
        ConstraintType::PointContact
        | ConstraintType::LineContact
        | ConstraintType::AnnularContact
            if !planes =>
        {
            PairKind::Tangency
        }
        ConstraintType::Parallelism if planes || lines || !read => PairKind::Parallelism,
        ConstraintType::Perpendicularity if planes || lines || !read => PairKind::Perpendicularity,
        ConstraintType::Angle if planes || lines || !read => PairKind::Angle(stored.value()?),
        ConstraintType::Offset => {
            let offset = stored.value()?;
            let signed = first.may_be_plane() || second.may_be_plane();
            (signed || offset >= 0.0).then_some(PairKind::Offset(offset))?
        }
        _ => return None,
    };
    Some(Pair {
        kind,
        orientation: stored.integer("CstAttr_Orientation"),
        mode: stored.integer("mode"),
        elements,
        assumed_type,
    })
}

/// The property of a connector family that names its proxies.
const PROXIES: &str = "_ToProxies";
/// The property of a connector family that names published elements.
const PUBLICATIONS: &str = "_ToPublicNames";

/// The proxy that a connector family links.
enum ProxyLink {
    /// The family links none, or an entity of another document.
    Unstated,
    Entity(u32),
    Unread,
}

fn proxy_link(family: &NamedRecord<'_>) -> ProxyLink {
    let properties = family.properties();
    let mut links = properties.identities(PROXIES);
    let Some(link) = links.next() else {
        return if properties.states(PROXIES) || properties.lacks(PROXIES) {
            ProxyLink::Unstated
        } else {
            ProxyLink::Unread
        };
    };
    let link = StoredIdentity::read(link).filter(|_| links.next().is_none());
    match link {
        Some(link) if !link.in_document => ProxyLink::Unstated,
        Some(link) => link.entity().map_or(ProxyLink::Unread, ProxyLink::Entity),
        None => ProxyLink::Unread,
    }
}

/// What a geometry record represents.
#[derive(Debug, Clone, Copy)]
enum Represented {
    Definition(u32),
    /// An instance whose flexible component has connections for this place.
    Instance(u32),
}

/// The records that own connections and connectors.
struct Links {
    /// By geometry record.
    represented: HashMap<u32, Represented>,
    /// The geometry record that lists each connection.
    geometry: Owners,
    /// The instance that lists each connector.
    connectors: Owners,
    /// The family that lists each connector.
    families: Owners,
}

impl Links {
    fn new(instances: &Instances<'_, '_, '_>, structure: &Structure) -> Result<Self, CodecError> {
        let (ctx, product) = (instances.ctx, instances.product);
        let mut represented = HashMap::new();
        for definition in &structure.definitions {
            let Some(record) = product.record(definition.entity_id) else {
                continue;
            };
            for entity_id in record.fields().entities(REPRESENTED) {
                represented.insert(*entity_id, Represented::Definition(definition.entity_id));
            }
        }
        for record in product.records() {
            for entity_id in record.fields().entities(REPRESENTED) {
                represented
                    .entry(*entity_id)
                    .or_insert(Represented::Instance(record.entity.entity_id));
            }
        }
        Ok(Self {
            represented,
            geometry: Owners::of(ctx, product, "_hasConnections")?,
            connectors: Owners::of(ctx, product, "_Connectors")?,
            families: Owners::of(ctx, product, CONNECTOR_LIST)?,
        })
    }

    fn owner(&self, connection: u32) -> Option<Represented> {
        let geometry = self.geometry.of_member(connection)?;
        self.represented.get(&geometry).copied()
    }

    fn family<'r, 'a>(
        &self,
        product: Graph<'r, 'a>,
        connector: u32,
    ) -> Option<&'r NamedRecord<'a>> {
        product.record(self.families.of_member(connector)?)
    }
}

/// The field of a definition or an instance that lists its geometry records.
const REPRESENTED: &str = "_RepresentedBy";

#[cfg(test)]
mod tests;
