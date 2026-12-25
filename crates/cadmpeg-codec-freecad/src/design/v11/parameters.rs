// SPDX-License-Identifier: Apache-2.0
//! The properties and sketch constraints of a Body's features, and the
//! properties of the Body, as v11 parameters.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::convert::f64_from_i64;
use cadmpeg_core::graph::dependency_order;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{self, Expression, ExpressionDialect, Neutral, Node};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use cadmpeg_ir::design::spreadsheet::CellAddress;

use crate::design::cell_content::formula::{
    self, Kind, Origin, Path, Python, Reference, Scope, Unparsed, Value,
};
use crate::design::cell_content::{self, CellContent, CellKind};
use crate::design::names::{refused, Names};
use crate::design::neutral::{self, stored_unit, Assigned, Operand, Operands};
use crate::design::stored::{StoredParameter, StoredValue};
use crate::loss::FreecadLossCode;
use crate::native::{ObjectRecord, PropertyRecord};

/// The property type of a sketch's constraints, whose values `FreeCAD` stores
/// in millimetres and radians.
const CONSTRAINT_LIST: &str = "Sketcher::PropertyConstraintList";

/// The property type of a placement, whose base components the decoder
/// generates as parameters.
const PLACEMENT: &str = "App::PropertyPlacement";

/// The property type of a spreadsheet's cells, one parameter each (§5.12).
const SHEET: &str = "Spreadsheet::PropertySheet";

/// The display attributes of a cell, each kept as `fcstd:<attribute>`.
const CELL_DISPLAY: [&str; 4] = ["alignment", "style", "foregroundColor", "backgroundColor"];

/// A cell's display unit, kept as `fcstd:displayUnit` where it is no `unit`
/// of the cell's parameter.
const DISPLAY_UNIT: &str = "displayUnit";

/// The list a `FreeCAD` object lists a parameter in.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum List {
    /// The object's property list.
    Properties,
    /// A sketch's constraint list.
    Constraints,
}

/// Each parameter of `parameters` that one of `features` or a Body owns, in
/// the scope of `definition`. `parameters` holds the parameters read from the
/// document and the parameters joint records mint. `containers` maps a Body's
/// feature to its container. The parameters of a stage of a `MultiTransform`,
/// which is no feature, are those of the `MultiTransform`.
pub(super) fn project(
    parameters: [&[StoredParameter]; 2],
    definition: &ProductDefinitionId,
    containers: &BTreeMap<FeatureId, ContainerId>,
    features: &[Feature],
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    losses: &mut Vec<LossNote>,
) -> Vec<DesignParameter> {
    let real_angles = objects
        .iter()
        .filter(|object| crate::design::has_real_angle(&object.type_name))
        .map(|object| object.id().as_str())
        .collect::<HashSet<_>>();
    let carriers = properties
        .iter()
        .map(|property| {
            (
                property.id.as_str(),
                if property.name == "Angle" && real_angles.contains(property.owner.as_str()) {
                    "App::PropertyAngle"
                } else {
                    property.type_name.as_str()
                },
            )
        })
        .collect::<HashMap<_, _>>();
    let features = features
        .iter()
        .map(|feature| &feature.id)
        .collect::<BTreeSet<_>>();
    let stages = super::stage_owners(objects, properties, &features);
    let [model, minted] = parameters;
    let all = || model.iter().chain(minted);
    let owners = all()
        .filter_map(|parameter| {
            let owner = match parameter.owner.as_ref() {
                Some(owner) => Some(containers.get(owner).map_or_else(
                    || {
                        let holder = holder(owner, &stages);
                        features
                            .contains(holder)
                            .then(|| ParameterOwner::Feature(holder.clone()))
                    },
                    |container| Some(ParameterOwner::Container(container.clone())),
                )?),
                None => None,
            };
            Some((&parameter.id, owner))
        })
        .collect::<BTreeMap<_, Option<ParameterOwner>>>();
    let stage_objects = super::multi_transform_stages(objects, properties);
    let stage_features = objects
        .iter()
        .filter(|object| stage_objects.contains(object.id().as_str()))
        .filter_map(|object| crate::design::feature_id(object).ok())
        .collect::<BTreeSet<_>>();
    for parameter in all().filter(|parameter| {
        parameter
            .owner
            .as_ref()
            .is_some_and(|owner| stage_features.contains(owner))
            && !owners.contains_key(&parameter.id)
    }) {
        losses.push(FreecadLossCode::ParameterStageNotTransferred.note(format!(
            "{}: no feature lists the pattern stage that holds the parameter; it is not stated \
             in design",
            parameter.id
        )));
    }
    let by_id = all()
        .filter(|parameter| owners.contains_key(&parameter.id))
        .map(|parameter| (&parameter.id, parameter))
        .collect::<BTreeMap<_, _>>();
    let is_cell = |parameter: &StoredParameter| {
        parameter
            .native_ref
            .as_deref()
            .and_then(|property| carriers.get(property).copied())
            == Some(SHEET)
    };
    let catalog = Catalog::new(&by_id, objects, properties);
    let mut lists = BTreeMap::<&FeatureId, BTreeSet<(&FeatureId, List)>>::new();
    let listed = by_id
        .values()
        .filter_map(|parameter| {
            let list = list(parameter, &carriers)?;
            let object = parameter.owner.as_ref()?;
            lists
                .entry(holder(object, &stages))
                .or_default()
                .insert((object, list));
            Some(&parameter.id)
        })
        .collect::<BTreeSet<_>>();
    let formulas = by_id
        .values()
        .filter(|parameter| is_cell(parameter))
        .filter_map(
            |parameter| match cell_content::read(&parameter.expression) {
                CellContent::Formula(text) => Some((&parameter.id, formula::parse(text))),
                CellContent::Text(_) | CellContent::Value(_) => None,
            },
        )
        .collect::<BTreeMap<_, _>>();
    let (values, assumed) = cell_values(&by_id, &formulas, &catalog, &is_cell);
    let mut projected = Vec::new();
    for parameter in all() {
        let Some(owner) = owners.get(&parameter.id) else {
            continue;
        };
        if !std::ptr::eq(by_id[&parameter.id], parameter) {
            continue;
        }
        let carrier = parameter
            .native_ref
            .as_deref()
            .and_then(|property| carriers.get(property).copied());
        let one_list = parameter
            .owner
            .as_ref()
            .and_then(|owner| lists.get(holder(owner, &stages)))
            .is_some_and(|lists| lists.len() == 1);
        let position = (one_list && listed.contains(&parameter.id)).then_some(parameter.position);
        let sheet = carrier == Some(SHEET);
        let context = Context {
            catalog: &catalog,
            values: &values,
            assumed: &assumed,
        };
        let (kind, value, parameter_definition) = if sheet {
            let (kind, value, expression) =
                cell(parameter, formulas.get(&parameter.id), &context, losses);
            (kind, value, ParameterDefinition::Expression(expression))
        } else {
            let (kind, value) = kind_and_value(parameter.value.as_ref());
            let parameter_definition = if property(parameter, "is_driving") == Some("0") {
                ParameterDefinition::Driven
            } else {
                ParameterDefinition::Expression(expression(
                    parameter,
                    &context,
                    kind.as_ref(),
                    carrier,
                    losses,
                ))
            };
            (kind, value, parameter_definition)
        };
        let (name, unit, native_options, source_settings) = if sheet {
            let unit = display_unit(parameter, kind.as_ref());
            let (native_options, source_settings) =
                cell_settings(parameter, kind.as_ref(), unit.is_none());
            (
                property(parameter, "alias")
                    .and_then(|alias| NonBlankString::new(alias.to_owned())),
                unit,
                native_options,
                source_settings,
            )
        } else {
            (
                match parameter.owner.as_ref().and_then(|owner| stages.get(owner)) {
                    Some(stage) => {
                        NonBlankString::new(format!("{}.{}", stage.name, parameter.name))
                    }
                    None if owner.is_none() => catalog
                        .owner_object(parameter)
                        .and_then(|object| {
                            NonBlankString::new(format!("{}.{}", object.name(), parameter.name))
                        })
                        .or_else(|| name(parameter, false)),
                    None => name(parameter, carrier == Some(CONSTRAINT_LIST)),
                },
                None,
                shadowed_name(parameter),
                BTreeMap::default(),
            )
        };
        projected.push(DesignParameter {
            id: parameter.id.clone(),
            scope: definition.clone(),
            owner: owner.clone(),
            position: owner.is_some().then_some(position).flatten(),
            name,
            kind,
            unit,
            definition: parameter_definition,
            value,
            display: None,
            tolerance: None,
            decimals: None,
            comment: None,
            native_options,
            source_settings,
            native_ref: parameter.native_ref.clone().and_then(native_record_id),
        });
    }
    projected.sort_by(|a, b| a.id.cmp(&b.id));
    projected
}

/// The feature that the parameters of the object `owner` are listed under.
fn holder<'a>(
    owner: &'a FeatureId,
    stages: &'a BTreeMap<FeatureId, super::Stage<'_>>,
) -> &'a FeatureId {
    stages.get(owner).map_or(owner, |stage| &stage.owner)
}

/// The objects, properties, and parameters that a formula's paths name.
struct Catalog<'a> {
    parameters: &'a BTreeMap<&'a ParameterId, &'a StoredParameter>,
    names: Names<'a>,
    /// Each object by its feature.
    objects: HashMap<FeatureId, &'a ObjectRecord>,
    /// The owning object of each property, by property id.
    property_owners: HashMap<&'a str, &'a ObjectRecord>,
    /// Each parameter by its owning object id and a name a path gives it: a
    /// property's name, `Constraints.<name>`, and a cell's alias and
    /// address. A name that two parameters share names neither.
    named: HashMap<(&'a str, String), Option<&'a ParameterId>>,
    /// The cells of each sheet, with their addresses.
    cells: HashMap<&'a str, Vec<(CellAddress, &'a ParameterId)>>,
}

/// What a path names.
enum Target<'a> {
    Parameter {
        id: &'a ParameterId,
        /// The Python type of the parameter's property, where the property has
        /// a stated type.
        python: Option<Python>,
        /// The path names the `Value` of the parameter.
        value: bool,
    },
    /// A property that is no parameter, with its value.
    Property(Value),
    /// A property of another document or of a sub-object.
    Outside,
    Unresolved,
}

impl<'a> Catalog<'a> {
    fn new(
        parameters: &'a BTreeMap<&'a ParameterId, &'a StoredParameter>,
        objects: &'a [ObjectRecord],
        properties: &'a [PropertyRecord],
    ) -> Self {
        let mut catalog = Self {
            parameters,
            names: Names::new(objects, properties),
            objects: HashMap::new(),
            property_owners: HashMap::new(),
            named: HashMap::new(),
            cells: HashMap::new(),
        };
        for object in objects {
            if let Ok(feature) = crate::design::feature_id(object) {
                catalog.objects.insert(feature, object);
            }
        }
        for property in properties {
            if let Some(object) = catalog.names.object(property.owner.as_str()) {
                catalog.property_owners.insert(property.id.as_str(), object);
            }
        }
        for parameter in parameters.values() {
            let object = parameter
                .owner
                .as_ref()
                .and_then(|owner| catalog.objects.get(owner).copied())
                .or_else(|| {
                    parameter
                        .native_ref
                        .as_deref()
                        .and_then(|property| catalog.property_owners.get(property).copied())
                });
            let Some(object) = object else {
                continue;
            };
            if let Some(owner) = parameter.owner.as_ref() {
                catalog.objects.entry(owner.clone()).or_insert(object);
            }
            let object_id = object.id().as_str();
            let mut names = vec![parameter.name.clone()];
            names.extend(property(parameter, "alias").map(str::to_owned));
            if let Some(address) = property(parameter, "address") {
                names.push(address.to_owned());
                if let Some(address) = CellAddress::parse(address) {
                    catalog
                        .cells
                        .entry(object_id)
                        .or_default()
                        .push((address, &parameter.id));
                }
            }
            names.extend(
                property(parameter, "source_name").map(|name| format!("Constraints.{name}")),
            );
            names.sort();
            names.dedup();
            for name in names {
                catalog
                    .named
                    .entry((object_id, name))
                    .and_modify(|found| *found = None)
                    .or_insert(Some(&parameter.id));
            }
        }
        catalog
    }

    fn owner_object(&self, parameter: &StoredParameter) -> Option<&'a ObjectRecord> {
        parameter
            .owner
            .as_ref()
            .and_then(|owner| self.objects.get(owner).copied())
            .or_else(|| {
                parameter
                    .native_ref
                    .as_deref()
                    .and_then(|property| self.property_owners.get(property).copied())
            })
    }

    /// What `path` names in a formula of `owner`.
    fn resolve(&self, owner: Option<&'a ObjectRecord>, path: &Path) -> Target<'a> {
        if path.origin == Origin::Outside {
            return Target::Outside;
        }
        let Some(named) = owner.and_then(|own| self.names.resolve(own, path)) else {
            return Target::Unresolved;
        };
        let Some((property, sub)) = named.rest.split_first() else {
            return Target::Unresolved;
        };
        let stored = self.names.property(named.object, property);
        if let Some((id, value)) = named.parameter(|object, rest| self.parameter(object, rest)) {
            let python = stored.map(|property| property_python(&property.type_name, sub));
            return Target::Parameter { id, python, value };
        }
        // A component that the linked object does not store is one of the link.
        let (property, sub) = match (stored, named.links.last()) {
            (Some(property), _) => (property, sub),
            (None, Some(link)) => (*link, named.rest),
            (None, None) => return Target::Unresolved,
        };
        if refused(property) {
            return Target::Property(Value::new(Kind::Unknown, Python::Refused));
        }
        Target::Property(Value::new(
            property_kind(&property.type_name, sub),
            property_python(&property.type_name, sub),
        ))
    }

    /// The parameter of `object` at `path`, from the object's property on.
    fn parameter(&self, object: &ObjectRecord, path: &[String]) -> Option<&'a ParameterId> {
        let (property, sub) = path.split_first()?;
        let name = std::iter::once(property.replace('$', ""))
            .chain(sub.iter().cloned())
            .collect::<Vec<_>>()
            .join(".");
        *self.named.get(&(object.id().as_str(), name))?
    }

    /// The cells of the sheet `owner` from `from` to `to`, each an address or
    /// an alias.
    fn range(
        &self,
        owner: Option<&'a ObjectRecord>,
        from: &str,
        to: &str,
    ) -> Option<impl Iterator<Item = &'a ParameterId> + '_> {
        let owner = owner?.id().as_str();
        let cells = self.cells.get(owner)?;
        let (from, to) = (
            self.range_address(owner, from)?,
            self.range_address(owner, to)?,
        );
        let rows = from.row().min(to.row())..=from.row().max(to.row());
        let columns = from.col().min(to.col())..=from.col().max(to.col());
        Some(
            cells
                .iter()
                .filter(move |(address, _)| {
                    rows.contains(&address.row()) && columns.contains(&address.col())
                })
                .map(|(_, id)| *id),
        )
    }

    fn range_address(&self, owner: &'a str, name: &str) -> Option<CellAddress> {
        CellAddress::parse(&name.replace('$', "")).or_else(|| {
            let id = (*self.named.get(&(owner, name.to_owned()))?)?;
            CellAddress::parse(property(self.parameters.get(id)?, "address")?)
        })
    }
}

/// The kind of the value of a property of type `type_name`, or of its
/// component `sub` (§5.12, Kind). A link property's `Label` and `Label2`
/// are those of the object it names.
pub(crate) fn property_kind(type_name: &str, sub: &[String]) -> Kind {
    let sub = sub.iter().map(String::as_str).collect::<Vec<_>>();
    let quantity = match (type_name.strip_prefix("App::Property"), sub.as_slice()) {
        (Some("Placement"), ["Base", "x" | "y" | "z"])
        | (Some("VectorDistance" | "Position"), ["x" | "y" | "z"]) => Quantity::LENGTH,
        (Some("Placement"), ["Rotation", "Angle"]) => Quantity::ANGLE,
        (
            Some("Placement"),
            ["Rotation", "Axis", "x" | "y" | "z"] | ["Rotation", "Yaw" | "Pitch" | "Roll"],
        ) => Quantity::REAL,
        (Some("Bool"), []) => return Kind::Boolean,
        (Some("String" | "Enumeration" | "File" | "FileIncluded" | "Font"), [])
        | (
            Some("Link" | "LinkChild" | "LinkGlobal" | "LinkHidden" | "XLink"),
            ["Label" | "Label2"],
        ) => return Kind::Text,
        (Some(name), []) => match property_quantity(name) {
            Some(quantity) => quantity,
            None => return Kind::Unknown,
        },
        _ => return Kind::Unknown,
    };
    Kind::Quantity(quantity)
}

/// The Python type of the value of a property of type `type_name`, or of its
/// component `sub` (`getPyObject`, `getPyPathValue`): a link with sub-names
/// and a color are tuples, an integer set is a `set`, and a Python object
/// property holds an object of any type.
pub(crate) fn property_python(type_name: &str, sub: &[String]) -> Python {
    let sub = sub.iter().map(String::as_str).collect::<Vec<_>>();
    match (type_name.strip_prefix("App::Property"), sub.as_slice()) {
        (Some("Integer" | "IntegerConstraint" | "Percent" | "Bool"), []) => Python::Int,
        (Some("Float" | "FloatConstraint" | "Precision"), [])
        | (
            Some("Placement"),
            ["Rotation", "Axis", "x" | "y" | "z"] | ["Rotation", "Yaw" | "Pitch" | "Roll"],
        ) => Python::Float,
        (
            Some(
                "LinkSub" | "LinkSubChild" | "LinkSubGlobal" | "LinkSubHidden" | "XLinkSub"
                | "XLinkSubHidden" | "Color" | "IntegerSet",
            ),
            [],
        ) => Python::Refused,
        (Some("PythonObject"), []) => Python::Opaque,
        _ => Python::Object,
    }
}

/// The quantity of a quantity property `App::Property<name>`.
pub(crate) fn property_quantity(name: &str) -> Option<Quantity> {
    Some(match name {
        "Length" | "Distance" => Quantity::LENGTH,
        "Angle" => Quantity::ANGLE,
        "Area" => Quantity::of(2, 0, 0, 0),
        "Volume" => Quantity::of(3, 0, 0, 0),
        "Mass" => Quantity::of(0, 1, 0, 0),
        "Time" => Quantity::of(0, 0, 0, 1),
        "Frequency" => Quantity::of(0, 0, 0, -1),
        "Force" => Quantity::of(1, 1, 0, -2),
        "Pressure"
        | "Stress"
        | "ShearModulus"
        | "YoungsModulus"
        | "YieldStrength"
        | "UltimateTensileStrength"
        | "CompressiveStrength" => Quantity::of(-1, 1, 0, -2),
        "Speed" | "Velocity" => Quantity::of(1, 0, 0, -1),
        "Acceleration" => Quantity::of(1, 0, 0, -2),
        "Power" => Quantity::of(2, 1, 0, -3),
        "Work" | "Moment" => Quantity::of(2, 1, 0, -2),
        "Density" => Quantity::of(-3, 1, 0, 0),
        "InverseLength" => Quantity::of(-1, 0, 0, 0),
        "InverseArea" => Quantity::of(-2, 0, 0, 0),
        "InverseVolume" => Quantity::of(-3, 0, 0, 0),
        "VolumeFlowRate" => Quantity::of(3, 0, 0, -1),
        "KinematicViscosity" => Quantity::of(2, 0, 0, -1),
        "DynamicViscosity" => Quantity::of(-1, 1, 0, -1),
        "SpecificEnergy" => Quantity::of(2, 0, 0, -2),
        "DissipationRate" => Quantity::of(2, 0, 0, -3),
        "Float" | "FloatConstraint" | "Precision" | "Integer" | "IntegerConstraint" | "Percent" => {
            Quantity::REAL
        }
        _ => return None,
    })
}

/// The values of the cells of each sheet, each formula after the cells it
/// references, and the formula cells whose kind takes a plain number of
/// unstated value as an `int`. A value cell's number is an `int` where it is
/// whole. A formula in a cycle has no kind the file determines.
fn cell_values<'a>(
    parameters: &BTreeMap<&'a ParameterId, &'a StoredParameter>,
    formulas: &BTreeMap<&'a ParameterId, Result<formula::Node<'a>, Unparsed>>,
    catalog: &Catalog<'a>,
    is_cell: &dyn Fn(&StoredParameter) -> bool,
) -> (HashMap<&'a ParameterId, Value>, BTreeSet<&'a ParameterId>) {
    let text = Value::new(Kind::Text, Python::Object);
    let mut values = HashMap::new();
    let mut assumed = BTreeSet::new();
    for parameter in parameters.values().filter(|parameter| is_cell(parameter)) {
        let value = match cell_content::read(&parameter.expression) {
            CellContent::Text(_) => text,
            CellContent::Value(value) => match value.kind {
                CellKind::Quantity(Quantity::REAL) => {
                    Value::new(Kind::Quantity(Quantity::REAL), Python::of(value.number))
                }
                CellKind::Quantity(quantity) => {
                    Value::new(Kind::Quantity(quantity), Python::Object)
                }
                CellKind::Native(_) => Value::new(Kind::Unknown, Python::Object),
            },
            CellContent::Formula(_) => match formulas.get(&parameter.id) {
                Some(Err(Unparsed::Syntax)) => text,
                Some(Ok(_) | Err(Unparsed::Limit)) | None => continue,
            },
        };
        values.insert(&parameter.id, value);
    }
    let pending = formulas
        .iter()
        .filter_map(|(id, node)| Some((*id, node.as_ref().ok()?)))
        .collect::<Vec<_>>();
    let owner = |id: &ParameterId| catalog.owner_object(parameters.get(id)?);
    let sources = |index: usize| {
        let (id, node) = pending[index];
        let owner = owner(id);
        let mut sources = BTreeSet::new();
        for reference in node.references() {
            match reference {
                Reference::Path(path) => {
                    if let Target::Parameter { id, .. } = catalog.resolve(owner, path) {
                        sources.insert(id);
                    }
                }
                Reference::Range(formula::CellRange {
                    endpoints: [from, to],
                    ..
                }) => {
                    sources.extend(catalog.range(owner, from, to).into_iter().flatten());
                }
            }
        }
        sources
            .into_iter()
            .filter_map(|source| pending.binary_search_by(|(id, _)| (*id).cmp(source)).ok())
            .collect::<Vec<_>>()
    };
    for index in dependency_order(pending.len(), sources, |index| index) {
        let (id, node) = pending[index];
        let mut lookup = Lookup {
            catalog,
            values: &values,
            owner: owner(id),
            assumed: false,
        };
        let value = node.value(&mut lookup);
        if lookup.assumed {
            assumed.insert(id);
        }
        values.insert(id, Value::new(value.kind, node.stored(value)));
    }
    for id in formulas.keys() {
        values
            .entry(*id)
            .or_insert(Value::new(Kind::Unknown, Python::Unsettled));
    }
    (values, assumed)
}

/// The values a formula's paths take: a parameter's from its cell's value
/// or its stored value, and a property's from its type.
struct Lookup<'c, 'a> {
    catalog: &'c Catalog<'a>,
    values: &'c HashMap<&'a ParameterId, Value>,
    owner: Option<&'a ObjectRecord>,
    /// The formula's kind takes a plain number of unstated value as an
    /// `int`.
    assumed: bool,
}

impl Lookup<'_, '_> {
    /// The value of parameter `id`, whose property has Python type `typed`
    /// where the property has a stated type.
    fn parameter(&self, id: &ParameterId, typed: Option<Python>) -> Value {
        if let Some(value) = self.values.get(id) {
            return *value;
        }
        let Some(parameter) = self.catalog.parameters.get(id) else {
            return Value::new(Kind::Unknown, Python::Object);
        };
        let (kind, python) = match &parameter.value {
            Some(StoredValue::Length(_)) => (Kind::Quantity(Quantity::LENGTH), Python::Object),
            Some(StoredValue::Angle(_)) => (Kind::Quantity(Quantity::ANGLE), Python::Object),
            Some(StoredValue::Real(_)) => (Kind::Quantity(Quantity::REAL), Python::Unsettled),
            Some(StoredValue::Integer(_)) => (Kind::Quantity(Quantity::REAL), Python::Int),
            Some(StoredValue::Boolean(_)) => (Kind::Boolean, Python::Int),
            Some(StoredValue::String(_)) => (Kind::Text, Python::Object),
            None => (Kind::Unknown, Python::Object),
        };
        Value::new(kind, typed.unwrap_or(python))
    }
}

impl Scope for Lookup<'_, '_> {
    fn path(&mut self, path: &Path) -> Value {
        match self.catalog.resolve(self.owner, path) {
            Target::Parameter { id, python, value } => {
                let parameter = self.parameter(id, python);
                match parameter.kind {
                    _ if !value => parameter,
                    Kind::Quantity(_) => Value::new(Kind::Quantity(Quantity::REAL), Python::Float),
                    _ => Value::new(Kind::Unknown, Python::Object),
                }
            }
            Target::Property(value) => value,
            Target::Outside | Target::Unresolved => Value::new(Kind::Unknown, Python::Object),
        }
    }

    fn range(&mut self, from: &str, to: &str) -> Option<Vec<Value>> {
        let ids = self.catalog.range(self.owner, from, to)?;
        Some(ids.map(|id| self.parameter(id, None)).collect())
    }

    fn assume_integer(&mut self) {
        self.assumed = true;
    }
}

/// What the projection of a parameter's expression reads.
struct Context<'c, 'a> {
    catalog: &'c Catalog<'a>,
    values: &'c HashMap<&'a ParameterId, Value>,
    /// The formula cells whose kind takes a plain number of unstated value
    /// as an `int`.
    assumed: &'c BTreeSet<&'a ParameterId>,
}

/// The list `parameter`'s ordinal places it in: a sketch's constraint list,
/// or its object's property list for a property the source stores. A
/// placement's base component is generated, and a spreadsheet cell is placed
/// by its sheet, so neither has one.
fn list(parameter: &StoredParameter, carriers: &HashMap<&str, &str>) -> Option<List> {
    match carriers.get(parameter.native_ref.as_deref()?).copied()? {
        CONSTRAINT_LIST => Some(List::Constraints),
        PLACEMENT | SHEET => None,
        _ => Some(List::Properties),
    }
}

fn property<'a>(parameter: &'a StoredParameter, key: &str) -> Option<&'a str> {
    parameter
        .properties
        .iter()
        .find(|(name, _)| name.as_str() == key)
        .map(|(_, value)| value.as_str())
}

/// The source's name of the parameter: the name of a sketch constraint
/// (`constraint`) that `FreeCAD` resolves it by, or the property's name
/// (§5.12).
fn name(parameter: &StoredParameter, constraint: bool) -> Option<NonBlankString> {
    let name = property(parameter, "source_name");
    let name = if constraint {
        name?
    } else {
        name.unwrap_or(&parameter.name)
    };
    NonBlankString::new(name.to_owned())
}

/// The `Name` of a sketch constraint that an earlier constraint of its
/// sketch also stores, as the native option `fcstd:constraint_name`
/// (§5.12).
fn shadowed_name(parameter: &StoredParameter) -> BTreeMap<CodecName, NativeOption> {
    property(parameter, "shadowed_name")
        .and_then(|name| NonBlankString::new(name.to_owned()))
        .map(|name| {
            (
                cadmpeg_ir::codec_name!("fcstd:constraint_name"),
                NativeOption::Text(Dimension::Literal(name)),
            )
        })
        .into_iter()
        .collect()
}

/// A cell's kind, value, and expression (§5.12), read as `FreeCAD` reads
/// its content (`cell_content`). A value of a quantity whose units have
/// symbols is a neutral literal; another value is the source's text. A
/// formula that `FreeCAD` does not parse is text. A formula has the kind of
/// its result, and states none where the file does not determine it, with a
/// loss.
fn cell(
    parameter: &StoredParameter,
    formula: Option<&Result<formula::Node<'_>, Unparsed>>,
    context: &Context<'_, '_>,
    losses: &mut Vec<LossNote>,
) -> (Option<ValueKind>, Option<ParameterValue>, Expression) {
    let content = parameter.expression.as_str();
    let text = match cell_content::read(content) {
        CellContent::Formula(text) => text,
        CellContent::Text(text) => return text_cell(text),
        CellContent::Value(value) => {
            let kind = match value.kind {
                CellKind::Quantity(quantity) => ValueKind::Quantity(quantity),
                CellKind::Native(unit) => ValueKind::Native(unit),
            };
            if !value.number.is_finite() {
                losses.push(FreecadLossCode::ParameterValueNonFinite.note(format!(
                    "FCStd cell {} holds a number that is not finite; the cell keeps its \
                     content and has no value",
                    parameter.id.as_str()
                )));
            }
            let expression = value
                .neutral
                .and_then(|text| expr::parse(&text, &[], &[]).ok())
                .map_or_else(
                    || Expression::source(ExpressionDialect::FreeCad, content, [], []),
                    |tree| Expression::Neutral(Neutral(tree)),
                );
            return (
                Some(kind),
                FiniteReal::new(value.number).map(ParameterValue::Number),
                expression,
            );
        }
    };
    let node = match formula {
        Some(Ok(node)) => node,
        Some(Err(Unparsed::Limit)) => {
            unkinded(parameter, losses);
            let expression = Expression::source(ExpressionDialect::FreeCad, text, [], []);
            return (None, None, expression);
        }
        Some(Err(Unparsed::Syntax)) | None => return text_cell(content),
    };
    let kind = context
        .values
        .get(&parameter.id)
        .map_or(Kind::Unknown, |value| value.kind);
    if kind != Kind::Unknown && context.assumed.contains(&parameter.id) {
        integer_assumed(parameter, losses);
    }
    let expression = translated(parameter, text, node, context, kind, None, losses);
    match kind {
        Kind::Quantity(quantity) => {
            let (stored, value) = kind_and_value(parameter.value.as_ref());
            let kind = Some(ValueKind::Quantity(quantity));
            let value = value.filter(|_| stored == kind);
            (kind, value, expression)
        }
        Kind::Boolean => {
            let (stored, value) = kind_and_value(parameter.value.as_ref());
            let value = value.filter(|_| stored == Some(ValueKind::Boolean));
            (Some(ValueKind::Boolean), value, expression)
        }
        Kind::Text => (Some(ValueKind::Text), None, expression),
        Kind::Unknown => {
            unkinded(parameter, losses);
            (None, None, expression)
        }
    }
}

fn text_cell(text: &str) -> (Option<ValueKind>, Option<ParameterValue>, Expression) {
    (
        Some(ValueKind::Text),
        Some(ParameterValue::Text(text.to_owned())),
        Expression::Neutral(Neutral(Node::Text(text.to_owned()))),
    )
}

fn unkinded(parameter: &StoredParameter, losses: &mut Vec<LossNote>) {
    losses.push(FreecadLossCode::ParameterKindUnread.note(format!(
        "FCStd cell {} has a formula whose kind the file does not determine; its parameter \
         states no kind",
        parameter.id.as_str()
    )));
}

fn integer_assumed(parameter: &StoredParameter, losses: &mut Vec<LossNote>) {
    losses.push(FreecadLossCode::ParameterIntegerAssumed.note(format!(
        "FCStd parameter {} repeats a string by a plain number whose value the file does not \
         store; its kind takes that number as an integer",
        parameter.id.as_str()
    )));
}

/// The unit of a cell's display unit, where it has the cell's quantity and
/// each of its words has a symbol (§5.12, Unit).
fn display_unit(parameter: &StoredParameter, kind: Option<&ValueKind>) -> Option<Unit> {
    let Some(ValueKind::Quantity(quantity)) = kind else {
        return None;
    };
    let (found, unit) = cell_content::neutral_unit(property(parameter, DISPLAY_UNIT)?)?;
    (found == *quantity).then_some(unit)
}

/// A cell's display attributes, which only a `FreeCAD` writer writes (Rule N
/// case (b)), and its display unit where `display_unit` is true: a native
/// option of a number, which another writer charges, and a source setting
/// of a text. The first map holds the native options.
fn cell_settings(
    parameter: &StoredParameter,
    kind: Option<&ValueKind>,
    display_unit: bool,
) -> (NativeOptions, NativeOptions) {
    let option = |attribute: &str| {
        let value = NonBlankString::new(property(parameter, attribute)?.to_owned())?;
        let key = CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), attribute)?;
        Some((key, NativeOption::Text(Dimension::Literal(value))))
    };
    let mut settings = CELL_DISPLAY
        .iter()
        .filter_map(|attribute| option(attribute))
        .collect::<NativeOptions>();
    let mut native = NativeOptions::default();
    if let Some((key, value)) = display_unit.then(|| option(DISPLAY_UNIT)).flatten() {
        if kind == Some(&ValueKind::Text) {
            settings.insert(key, value);
        } else {
            native.insert(key, value);
        }
    }
    (native, settings)
}

fn kind_and_value(value: Option<&StoredValue>) -> (Option<ValueKind>, Option<ParameterValue>) {
    let quantity = |quantity, number: f64| {
        (
            Some(ValueKind::Quantity(quantity)),
            FiniteReal::new(number).map(ParameterValue::Number),
        )
    };
    match value {
        Some(StoredValue::Length(value)) => quantity(Quantity::LENGTH, value.get()),
        Some(StoredValue::Angle(value)) => quantity(Quantity::ANGLE, value.get()),
        Some(StoredValue::Real(value)) => quantity(Quantity::REAL, value.get()),
        Some(StoredValue::Integer(value)) => (
            Some(ValueKind::Integer),
            Some(ParameterValue::Integer(*value)),
        ),
        Some(StoredValue::Boolean(value)) => (
            Some(ValueKind::Boolean),
            Some(ParameterValue::Boolean(*value)),
        ),
        Some(StoredValue::String(value)) => (
            Some(ValueKind::Text),
            Some(ParameterValue::Text(value.clone())),
        ),
        None => (None, None),
    }
}

/// The parameter's expression. A text that is one finite number is a literal
/// in the property's unit. Any other text is the expression `FreeCAD` binds,
/// and each path it resolves to a parameter is a reference. A parameter whose
/// expression text is empty is stated with its stored value and charged a loss.
fn expression(
    parameter: &StoredParameter,
    context: &Context<'_, '_>,
    kind: Option<&ValueKind>,
    carrier: Option<&str>,
    losses: &mut Vec<LossNote>,
) -> Expression {
    if let Some(StoredValue::String(text)) = &parameter.value {
        if property(parameter, "expression_native_ref").is_none() {
            return Expression::Neutral(Neutral(Node::Text(text.clone())));
        }
    }
    let text = parameter.expression.as_str();
    if text.trim().is_empty() {
        return empty_expression(parameter, carrier, losses);
    }
    if let Some(literal) = literal(text, parameter.value.as_ref(), carrier) {
        return Expression::Neutral(Neutral(literal));
    }
    let node = match formula::parse(text) {
        Ok(node) => node,
        Err(unparsed) => {
            if unparsed == Unparsed::Limit {
                losses.push(FreecadLossCode::ParameterDependencyDropped.note(format!(
                    "FCStd parameter {} has a formula larger than the reader parses; its \
                     dependencies are not stated",
                    parameter.id.as_str()
                )));
            }
            return Expression::source(ExpressionDialect::FreeCad, text, [], []);
        }
    };
    let mut lookup = Lookup {
        catalog: context.catalog,
        values: context.values,
        owner: context.catalog.owner_object(parameter),
        assumed: false,
    };
    let mut stated = node.kind(&mut lookup);
    if stated != Kind::Unknown && lookup.assumed {
        integer_assumed(parameter, losses);
    }
    // A neutral number is a double, which does not hold each integer.
    let inexact = matches!(
        &parameter.value,
        Some(StoredValue::Integer(integer)) if f64_from_i64(*integer).is_none()
    );
    // A parameter that states no kind has no neutral expression (§5.12).
    if kind.is_none() || inexact {
        stated = Kind::Unknown;
    }
    translated(parameter, text, &node, context, stated, kind, losses)
}

/// The expression of a parameter that stores no expression text: its stored
/// value as a one-literal expression where it is a quantity in a known
/// carrier unit, and otherwise a source expression with no token, the
/// spelling of a text the decoder did not read (interim, gap 20261119-X3-1).
fn empty_expression(
    parameter: &StoredParameter,
    carrier: Option<&str>,
    losses: &mut Vec<LossNote>,
) -> Expression {
    let literal = parameter
        .value
        .as_ref()
        .and_then(|value| stored_literal(value, carrier));
    let stated = if literal.is_some() {
        "its stored value is stated as its expression"
    } else {
        "its expression is stated with no text"
    };
    losses.push(FreecadLossCode::ParameterExpressionEmpty.note(format!(
        "FCStd parameter {} has an empty expression; {stated}",
        parameter.id.as_str()
    )));
    literal.map_or_else(
        || Expression::unread(ExpressionDialect::FreeCad),
        |literal| Expression::Neutral(Neutral(literal)),
    )
}

/// The unit a carrier stores a value in (§5.12): millimetres for a length,
/// degrees for an angle property, radians for a sketch constraint's angle,
/// and no unit for a real. An angle whose carrier the decoder does not know,
/// and a value that is no quantity, has none.
fn carrier_unit(value: &StoredValue, carrier: Option<&str>) -> Option<Unit> {
    match value {
        StoredValue::Length(_) => Some(UnitSymbol::Mm.into()),
        StoredValue::Angle(_) if carrier == Some(CONSTRAINT_LIST) => Some(UnitSymbol::Rad.into()),
        StoredValue::Angle(_) if carrier.is_some_and(|carrier| carrier.contains("Angle")) => {
            Some(UnitSymbol::Deg.into())
        }
        StoredValue::Real(_) => Some(Unit::default()),
        StoredValue::Angle(_)
        | StoredValue::Integer(_)
        | StoredValue::Boolean(_)
        | StoredValue::String(_) => None,
    }
}

/// A stored value's text as a literal in the unit its carrier stores it in.
fn literal(
    text: &str,
    value: Option<&StoredValue>,
    carrier: Option<&str>,
) -> Option<Node<ParameterRef>> {
    if let Some(StoredValue::Integer(integer)) = value {
        if !matches!(
            carrier,
            Some(
                "App::PropertyInteger" | "App::PropertyIntegerConstraint" | "App::PropertyPercent"
            )
        ) || text.trim().parse::<i64>().ok()? != *integer
        {
            return None;
        }
        // A count must survive conversion to a neutral number without rounding.
        return Node::literal(f64_from_i64(*integer)?, Unit::default());
    }
    let stored = crate::native::parse_finite(text.trim())?;
    neutral::literal(stored, carrier_unit(value?, carrier)?)
}

/// A decoded value as a literal in the unit its carrier stores it in.
fn stored_literal(value: &StoredValue, carrier: Option<&str>) -> Option<Node<ParameterRef>> {
    let canonical = match value {
        StoredValue::Length(value) => value.get(),
        StoredValue::Angle(value) => value.get(),
        StoredValue::Real(value) => value.get(),
        StoredValue::Integer(_) | StoredValue::Boolean(_) | StoredValue::String(_) => return None,
    };
    Node::stored(canonical, carrier_unit(value, carrier)?)
}

/// A `FreeCAD` formula of the kind `stated` as a neutral tree of the value that
/// it gives a parameter of `kind`, or of its own result where `kind` is `None`,
/// and as the source's text with each path that resolves to a parameter where
/// the tree does not state it. A reference to a property that is no parameter,
/// and a path of a bound expression that names nothing, stays the source's
/// text, with a loss.
fn translated(
    parameter: &StoredParameter,
    text: &str,
    node: &formula::Node<'_>,
    context: &Context<'_, '_>,
    stated: Kind,
    kind: Option<&ValueKind>,
    losses: &mut Vec<LossNote>,
) -> Expression {
    let catalog = context.catalog;
    let owner = catalog.owner_object(parameter);
    let operand = |id: &ParameterId| {
        let reference = ParameterRef {
            target: RefTarget::Parameter(id.clone()),
            through: None,
        };
        let kind = match context.values.get(id) {
            Some(value) => value.kind.stated(),
            None => catalog
                .parameters
                .get(id)
                .and_then(|parameter| kind_and_value(parameter.value.as_ref()).0),
        };
        Operand::new(reference, kind)
    };
    let mut operands = Operands::default();
    let mut dropped = Vec::new();
    for reference in node.references() {
        match reference {
            Reference::Path(path) => {
                let named = match catalog.resolve(owner, path) {
                    Target::Parameter { id, value, .. } => {
                        let operand = operand(id);
                        if value {
                            operand.value().ok_or("a value that is no quantity")
                        } else {
                            Ok(operand)
                        }
                    }
                    Target::Property(_) => Err("a property that no parameter holds"),
                    Target::Outside => Err("in another document or a sub-object"),
                    // A bound expression states a name that reads nothing.
                    Target::Unresolved => {
                        if property(parameter, "expression_native_ref").is_none() {
                            continue;
                        }
                        Err(if path.indexed {
                            "an indexed value"
                        } else {
                            "no single property of the document"
                        })
                    }
                };
                match named {
                    Ok(operand) => operands.insert(path.span.clone(), operand),
                    Err(why) => dropped.push(format!("{} ({why})", &text[path.span.clone()])),
                }
            }
            Reference::Range(range) => {
                let addresses = range.endpoints.map(|name| {
                    owner.and_then(|owner| catalog.range_address(owner.id().as_str(), name))
                });
                let ids = addresses.map(|address| {
                    let address = address?;
                    catalog
                        .cells
                        .get(owner?.id().as_str())?
                        .iter()
                        .find_map(|(cell, id)| (*cell == address).then_some(*id))
                });
                for ((span, address), id) in range.spans.iter().zip(addresses).zip(ids) {
                    if let Some(id) = id {
                        operands.insert(span.clone(), operand(id));
                    } else if address.is_none() {
                        dropped.push(format!("{} (no cell)", &text[span.clone()]));
                    }
                }
                let [from, to] = range.endpoints;
                if catalog
                    .range(owner, from, to)
                    .is_some_and(|mut members| members.any(|id| !ids.contains(&Some(id))))
                {
                    dropped.push(format!(
                        "{} (cells between its endpoints)",
                        &text[range.spans[0].start..range.spans[1].end]
                    ));
                }
            }
        }
    }
    if !dropped.is_empty() {
        losses.push(FreecadLossCode::ParameterDependencyDropped.note(format!(
            "FCStd parameter {} has dependencies in {} without source reference tokens",
            parameter.id.as_str(),
            dropped.join(", ")
        )));
    }
    let assigned = kind.map(|kind| Assigned {
        kind,
        unit: match kind {
            ValueKind::Quantity(quantity) => stored_unit(*quantity),
            _ => Unit::default(),
        },
        options: &[],
    });
    let mut lookup = Lookup {
        catalog,
        values: context.values,
        owner,
        assumed: false,
    };
    match operands.neutral(node, &mut lookup, stated, assigned.as_ref()) {
        Some(tree) => Expression::Neutral(Neutral(tree)),
        None => operands.source(text),
    }
}

#[cfg(test)]
mod tests;
