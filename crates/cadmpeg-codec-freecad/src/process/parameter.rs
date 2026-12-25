// SPDX-License-Identifier: Apache-2.0
//! The values of CAM objects, as literals and as process parameters.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroI8;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParamRef, ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{self, Expression, Neutral, Node};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::{ProcessParameterId, ProgramId, SetupId};
use cadmpeg_ir::design::parameter::{ParameterOwner, ParameterValue};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::process::groups::{ProcessDefinition, ProcessOwner, ProcessParameter};
use cadmpeg_ir::process::{Choice, ProcessDimension};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;

use super::source::{self, Graph};
use crate::design::cell_content::formula::{
    self, Kind, Path, Python, Reference, Scope, Unparsed, Value,
};
use crate::design::neutral::{self, stored_unit, Assigned, Operand, Operands};
use crate::design::v11::parameters::{property_kind, property_python, property_quantity};
use crate::loss::FreecadLossCode;
use crate::native::{id_key, ObjectRecord, PropertyRecord};

/// The properties whose value the application computes from the job and
/// stores.
const COMPUTED: [&str; 10] = [
    "OpStartDepth",
    "OpFinalDepth",
    "OpToolDiameter",
    "OpStockZMax",
    "OpStockZMin",
    "AreaParams",
    "PathParams",
    "CycleTime",
    "LastPostProcessDate",
    "LastPostProcessOutput",
];

/// The properties that hold no manufacturing value: the object's identity,
/// its stored results, and its display.
const STRUCTURE: [&str; 11] = [
    "Proxy",
    "Label",
    "ExpressionEngine",
    "Visibility",
    "Path",
    "Group",
    "Shape",
    "ShapeMaterial",
    "removalshape",
    "AdaptiveInputState",
    "AdaptiveOutputState",
];

/// The record that owns the parameters of an object's properties.
#[derive(Clone)]
pub(super) enum Owner {
    /// One record owns them all. The prefix tells apart the properties of two
    /// objects of one record.
    Record { owner: ProcessOwner, prefix: String },
    /// A job is a setup and the program that outputs it.
    Job { setup: SetupId, program: ProgramId },
}

/// The job properties that state how the program is output.
const PROGRAM: [&str; 6] = [
    "OrderOutputBy",
    "SplitOutput",
    "PostProcessorArgs",
    "PostProcessorOutputFile",
    "LastPostProcessDate",
    "LastPostProcessOutput",
];

/// The unit of a plain number whose meaning its property's name gives: a
/// spindle speed in revolutions per minute and a dwell in seconds.
fn named_unit(property: &PropertyRecord) -> Option<Unit> {
    if property.type_name != "App::PropertyFloat" {
        return None;
    }
    match property.name.as_str() {
        "SpindleSpeed" => {
            let factor = |symbol, power| {
                Some(UnitFactor {
                    symbol,
                    power: NonZeroI8::new(power)?,
                })
            };
            Some(Unit(vec![
                factor(UnitSymbol::Rev, 1)?,
                factor(UnitSymbol::Min, -1)?,
            ]))
        }
        "DwellTime" => Some(Unit::from(UnitSymbol::S)),
        _ => None,
    }
}

/// A property's value, or the value of one of its components, as a
/// parameter holds it.
struct Stored {
    kind: ValueKind,
    value: ParameterValue,
    literal: Node<ParamRef>,
    /// The unit in which `FreeCAD` takes a plain number for the value.
    unit: Unit,
}

impl Stored {
    fn quantity(number: f64, unit: Unit) -> Option<Self> {
        let (factor, quantity) = unit.canonical()?;
        Some(Self {
            kind: ValueKind::Quantity(quantity),
            value: ParameterValue::Number(FiniteReal::new(number * factor)?),
            literal: neutral::literal(number, unit.clone())?,
            unit,
        })
    }

    fn text(text: String) -> Option<Self> {
        (!text.is_empty()).then(|| Self {
            kind: ValueKind::Text,
            value: ParameterValue::Text(text.clone()),
            literal: Node::Text(text),
            unit: Unit::default(),
        })
    }

    fn integer(number: i64) -> Option<Self> {
        Some(Self {
            kind: ValueKind::Integer,
            value: ParameterValue::Integer(number),
            literal: expr::parse(&number.to_string(), &[], &[]).ok()?,
            unit: Unit::default(),
        })
    }

    /// The value of the property's component `sub`, or of the property where
    /// `sub` is empty. An empty text or list is no value.
    fn of(graph: &Graph<'_>, property: &PropertyRecord, sub: &[&str]) -> Option<Self> {
        let name = property.type_name.strip_prefix("App::Property")?;
        match (name, sub) {
            ("VectorDistance" | "Position", [axis]) => Self::quantity(
                source::component(property, axis)?,
                Unit::from(UnitSymbol::Mm),
            ),
            ("Vector", [axis]) => {
                Self::quantity(source::component(property, axis)?, Unit::default())
            }
            ("Placement", ["Base", axis]) => {
                Self::quantity(source::base(property, axis)?, Unit::from(UnitSymbol::Mm))
            }
            ("Bool", []) => {
                let flag = source::flag(property)?;
                Some(Self {
                    kind: ValueKind::Boolean,
                    value: ParameterValue::Boolean(flag),
                    literal: Node::Boolean(flag),
                    unit: Unit::default(),
                })
            }
            ("Enumeration", []) => match source::option(property) {
                Some(option) => Self::text(option.to_owned()),
                None if source::options(property).is_empty() => {
                    Self::integer(source::integer(property)?)
                }
                None => None,
            },
            ("String" | "File" | "FileIncluded" | "Font", []) => {
                Self::text(source::value(property)?.to_owned())
            }
            ("StringList", []) => Self::text(source::strings(property).join("\n")),
            ("Integer" | "IntegerConstraint" | "Percent", []) => {
                Self::integer(source::integer(property)?)
            }
            (
                "Link" | "LinkGlobal" | "LinkChild" | "LinkHidden" | "LinkList" | "LinkListGlobal",
                [],
            ) => Self::text(
                property
                    .links()
                    .iter()
                    .flatten()
                    .filter_map(|target| {
                        Some(graph.names.object(target.object()?)?.name().as_str())
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            (name, []) => {
                let unit =
                    named_unit(property).or_else(|| property_quantity(name).map(stored_unit))?;
                Self::quantity(source::number(property)?, unit)
            }
            _ => None,
        }
    }
}

/// What a formula's path names.
enum Target<'a> {
    /// A property of a CAM object, or its component.
    Process(&'a ObjectRecord, String),
    Design(ParameterId, Option<ValueKind>),
}

/// An expression as a parameter holds it, and the reference it is where it
/// is no more than one.
struct Translated {
    expression: Expression<ParamRef>,
    lone: Option<ParamRef>,
}

/// A design parameter and its kind, absent where the parameter states none.
type DesignValue = (ParameterId, Option<ValueKind>);

/// The values of the document's CAM objects.
pub(super) struct Parameters<'a> {
    pub(super) graph: Graph<'a>,
    /// The design parameters, by the key of the object that holds them and
    /// the name a path gives them. A name that two parameters share names
    /// neither.
    design: HashMap<(String, String), Option<DesignValue>>,
    owners: HashMap<&'a str, Owner>,
    expressions: HashMap<&'a str, BTreeMap<String, &'a str>>,
    /// The values that an expression of a CAM object names.
    referenced: HashSet<(&'a str, String)>,
    minted: BTreeMap<ProcessParameterId, ProcessParameter>,
    /// The values whose field binds the one parameter that drives them.
    bound: HashSet<(&'a str, String)>,
    /// The objects whose expressions [`Fields::expressions`] has read.
    read: HashSet<&'a str>,
    pub(super) losses: Vec<LossNote>,
}

impl<'a> Parameters<'a> {
    pub(super) fn new(graph: Graph<'a>, ir: &CadIr) -> Self {
        let mut design = HashMap::new();
        for parameter in &ir.design.parameters {
            let owner = match &parameter.owner {
                Some(ParameterOwner::Feature(id)) => id_key(id.as_str()),
                Some(ParameterOwner::Container(id)) => id_key(id.as_str()),
                Some(ParameterOwner::Attribute(_)) | None => continue,
            };
            let mut names = BTreeSet::new();
            if let Some(name) = &parameter.name {
                names.insert(name.as_str().to_owned());
                names.insert(format!("Constraints.{}", name.as_str()));
            }
            if let Some(address) = id_key(parameter.id.as_str())
                .strip_prefix(owner)
                .and_then(|rest| rest.strip_prefix(":cell:"))
            {
                names.insert(address.to_owned());
            }
            // The feature that lists a pattern stage owns the parameters of
            // the stage. A path names them by the stage's object.
            let stage = parameter.name.as_ref().and_then(|name| {
                let (stage, property) = name.as_str().split_once('.')?;
                let object = id_key(graph.names.named(stage)?.id());
                let (holder, _) = id_key(parameter.id.as_str()).rsplit_once(':')?;
                (holder == object && object != owner)
                    .then(|| (object.to_owned(), property.to_owned()))
            });
            let keys = names
                .into_iter()
                .map(|name| (owner.to_owned(), name))
                .chain(stage);
            for key in keys {
                design
                    .entry(key)
                    .and_modify(|found| *found = None)
                    .or_insert_with(|| Some((parameter.id.clone(), parameter.kind.clone())));
            }
        }
        Self {
            graph,
            design,
            owners: HashMap::new(),
            expressions: HashMap::new(),
            referenced: HashSet::new(),
            minted: BTreeMap::new(),
            bound: HashSet::new(),
            read: HashSet::new(),
            losses: Vec::new(),
        }
    }

    /// Makes `owner` own the object's parameters. Returns whether no other
    /// record owns them.
    pub(super) fn own(&mut self, object: &'a ObjectRecord, owner: Owner) -> bool {
        if self.owners.contains_key(object.id().as_str()) {
            return false;
        }
        self.owners.insert(object.id(), owner);
        let mut expressions = BTreeMap::new();
        for value in self
            .graph
            .names
            .property(object, "ExpressionEngine")
            .into_iter()
            .flat_map(PropertyRecord::values)
        {
            let path = value.attributes.get("path");
            let text = value.attributes.get("expression");
            if let (Some(path), Some(text)) = (path, text) {
                let path = path.trim_start_matches('.');
                if !path.is_empty() && !text.trim().is_empty() {
                    expressions.insert(path.to_owned(), text.as_str());
                }
            }
        }
        self.expressions.insert(object.id(), expressions);
        true
    }

    pub(super) fn owns(&self, object: &ObjectRecord) -> bool {
        self.owners.contains_key(object.id().as_str())
    }

    /// Whether `owner` owns all the object's parameters.
    pub(super) fn owned_by(&self, object: &ObjectRecord, owner: &ProcessOwner) -> bool {
        matches!(
            self.owners.get(object.id().as_str()),
            Some(Owner::Record { owner: known, .. }) if known == owner
        )
    }

    /// Finds the values that the expressions of the owned objects name.
    pub(super) fn find_references(&mut self) {
        let mut referenced = HashSet::new();
        for (object, expressions) in &self.expressions {
            let Some(object) = self.graph.names.object(object) else {
                continue;
            };
            for text in expressions.values() {
                let Ok(node) = formula::parse(text) else {
                    continue;
                };
                for reference in node.references() {
                    let Reference::Path(path) = reference else {
                        continue;
                    };
                    if let Some((Target::Process(target, path), _)) = self.resolve(object, path) {
                        referenced.insert((target.id().as_str(), path));
                    }
                }
            }
        }
        self.referenced = referenced;
    }

    /// What `path` names in an expression of `object`, and whether the path goes
    /// on to the `Value` of it.
    fn resolve(&self, object: &'a ObjectRecord, path: &Path) -> Option<(Target<'a>, bool)> {
        let named = self.graph.names.resolve(object, path)?;
        named.parameter(|object, path| {
            self.process(object, path)
                .or_else(|| self.design(object, path))
        })
    }

    fn design(&self, object: &ObjectRecord, path: &[String]) -> Option<Target<'a>> {
        let name = path
            .iter()
            .map(|name| name.replace('$', ""))
            .collect::<Vec<_>>()
            .join(".");
        let key = (id_key(object.id()).to_owned(), name);
        let (id, kind) = self.design.get(&key)?.as_ref()?;
        Some(Target::Design(id.clone(), kind.clone()))
    }

    fn process(&self, object: &'a ObjectRecord, path: &[String]) -> Option<Target<'a>> {
        if !self.owns(object) {
            return None;
        }
        let (name, sub) = path.split_first()?;
        let sub = sub.iter().map(String::as_str).collect::<Vec<_>>();
        Stored::of(&self.graph, self.graph.names.property(object, name)?, &sub)?;
        Some(Target::Process(object, path.join(".")))
    }

    fn stored(&self, object: &ObjectRecord, path: &str) -> Option<Stored> {
        let mut components = path.split('.');
        let property = self.graph.names.property(object, components.next()?)?;
        Stored::of(&self.graph, property, &components.collect::<Vec<_>>())
    }

    fn expression(&self, object: &ObjectRecord, path: &str) -> Option<&'a str> {
        self.expressions
            .get(object.id().as_str())?
            .get(path)
            .copied()
    }

    /// Whether the value is a parameter whatever field states it.
    pub(super) fn driven(&self, object: &'a ObjectRecord, path: &str) -> bool {
        self.expression(object, path).is_some()
            || self
                .referenced
                .contains(&(object.id().as_str(), path.to_owned()))
    }

    /// The parameter that a field of the value binds, or `None` where the
    /// field holds the value itself.
    fn bound(&mut self, object: &'a ObjectRecord, path: &str) -> Option<ParamRef> {
        if !self.driven(object, path) {
            return None;
        }
        let referenced = self
            .referenced
            .contains(&(object.id().as_str(), path.to_owned()));
        if !referenced {
            let stored = self.stored(object, path)?;
            let text = self.expression(object, path)?;
            if let Some(lone) = self.translate(object, path, text, &stored).lone {
                self.bound.insert((object.id(), path.to_owned()));
                return Some(lone);
            }
        }
        self.mint(object, path).map(ParamRef::Process)
    }

    /// The parameter that holds the value, which is made where no field has
    /// asked for it.
    pub(super) fn mint(
        &mut self,
        object: &'a ObjectRecord,
        path: &str,
    ) -> Option<ProcessParameterId> {
        let id = parameter_id(object, path).ok()?;
        if self.minted.contains_key(&id) {
            return Some(id);
        }
        let stored = self.stored(object, path)?;
        let definition = match self.expression(object, path) {
            Some(text) => {
                let translated = self.translate(object, path, text, &stored);
                self.charge_unresolved(object, path, text);
                ProcessDefinition::Expression(translated.expression)
            }
            None if COMPUTED.contains(&path) => ProcessDefinition::Computed,
            None => ProcessDefinition::Expression(Expression::Neutral(Neutral(stored.literal))),
        };
        let (owner, prefix) = match self.owners.get(object.id().as_str())? {
            Owner::Record { owner, prefix } => (owner.clone(), prefix.as_str()),
            Owner::Job { program, .. } if PROGRAM.contains(&path) => {
                (ProcessOwner::Program(program.clone()), "")
            }
            Owner::Job { setup, .. } => (ProcessOwner::Setup(setup.clone()), ""),
        };
        let parameter = ProcessParameter {
            id: id.clone(),
            owner,
            name: NonBlankString::new(format!("{prefix}{path}"))?,
            kind: Some(stored.kind),
            definition,
            value: Some(stored.value),
        };
        self.minted.insert(id.clone(), parameter);
        Some(id)
    }

    /// A parameter that holds what a field states of other values of the
    /// object, by a formula over them.
    fn mint_derived(
        &mut self,
        object: &'a ObjectRecord,
        name: &str,
        quantity: Quantity,
        tree: Node<ParamRef>,
        value: f64,
    ) -> Option<ProcessParameterId> {
        let Some(Owner::Record { owner, prefix }) = self.owners.get(object.id().as_str()).cloned()
        else {
            return None;
        };
        let id = parameter_id(object, name).ok()?;
        let parameter = ProcessParameter {
            id: id.clone(),
            owner,
            name: NonBlankString::new(format!("{prefix}{name}"))?,
            kind: Some(ValueKind::Quantity(quantity)),
            definition: ProcessDefinition::Expression(Expression::Neutral(Neutral(tree))),
            value: FiniteReal::new(value).map(ParameterValue::Number),
        };
        self.minted.insert(id.clone(), parameter);
        Some(id)
    }

    fn charge_unresolved(&mut self, object: &'a ObjectRecord, path: &str, text: &str) {
        let node = match formula::parse(text) {
            Ok(node) => node,
            Err(Unparsed::Syntax) => return,
            Err(Unparsed::Limit) => {
                self.losses
                    .push(FreecadLossCode::ParameterDependencyDropped.note(format!(
                        "FCStd CAM value {}.{path} has a formula larger than the reader parses; \
                         its dependencies are not stated",
                        object.name()
                    )));
                return;
            }
        };
        let dropped = node
            .references()
            .into_iter()
            .filter_map(|reference| match reference {
                Reference::Path(path) => self
                    .operand(object, path)
                    .is_none()
                    .then(|| text[path.span.clone()].to_owned()),
                Reference::Range(range) => {
                    Some(text[range.spans[0].start..range.spans[1].end].to_owned())
                }
            })
            .collect::<Vec<_>>();
        if !dropped.is_empty() {
            self.losses
                .push(FreecadLossCode::ParameterDependencyDropped.note(format!(
                    "FCStd CAM value {}.{path} has dependencies in {} without source reference \
                     tokens",
                    object.name(),
                    dropped.join(", ")
                )));
        }
    }

    /// The parameter that `path` names in an expression of `object`, and what
    /// `FreeCAD` reads of it.
    fn operand(&self, object: &'a ObjectRecord, path: &Path) -> Option<Operand<ParamRef>> {
        let (target, value) = self.resolve(object, path)?;
        let operand = match target {
            Target::Process(object, path) => {
                let property = self.graph.names.property(object, path.split('.').next()?)?;
                let operand = Operand::new(
                    ParamRef::Process(parameter_id(object, &path).ok()?),
                    Some(self.stored(object, &path)?.kind),
                );
                if let Some(unit) = named_unit(property) {
                    return Some(operand.in_unit(unit));
                }
                operand
            }
            Target::Design(id, kind) => Operand::new(
                ParamRef::Design(ParameterRef {
                    target: RefTarget::Parameter(id),
                    through: None,
                }),
                kind,
            ),
        };
        if value {
            operand.value()
        } else {
            Some(operand)
        }
    }

    /// The expression `text` of the object's value at `path` as a parameter
    /// of that value's kind holds it: a neutral tree where every construct
    /// translates, and the source's tokens otherwise.
    fn translate(
        &self,
        object: &'a ObjectRecord,
        path: &str,
        text: &str,
        stored: &Stored,
    ) -> Translated {
        let mut operands = Operands::default();
        let Ok(node) = formula::parse(text) else {
            return Translated {
                expression: operands.source(text),
                lone: None,
            };
        };
        for reference in node.references() {
            if let Reference::Path(path) = reference {
                if let Some(operand) = self.operand(object, path) {
                    operands.insert(path.span.clone(), operand);
                }
            }
        }
        let mut lookup = Lookup {
            parameters: self,
            object,
        };
        let kind = node.kind(&mut lookup);
        let options = self
            .graph
            .names
            .property(object, path)
            .map_or_else(Vec::new, source::options);
        let assigned = Assigned {
            kind: &stored.kind,
            unit: stored.unit.clone(),
            options: &options,
        };
        match operands.neutral(&node, &mut lookup, kind, Some(&assigned)) {
            Some(tree) => Translated {
                lone: match &tree {
                    Node::Reference(reference) => Some(reference.clone()),
                    _ => None,
                },
                expression: Expression::Neutral(Neutral(tree)),
            },
            None => Translated {
                expression: operands.source(text),
                lone: None,
            },
        }
    }

    /// The objects whose expressions are all held or charged.
    pub(super) fn read_expressions(&self) -> HashSet<String> {
        self.read.iter().map(|&object| object.to_owned()).collect()
    }

    /// The parameters of the document, with each value that an expression
    /// names.
    pub(super) fn finish(mut self) -> (Vec<ProcessParameter>, Vec<LossNote>) {
        let mut referenced = self
            .referenced
            .iter()
            .filter_map(|(object, path)| Some((self.graph.names.object(object)?, path.clone())))
            .collect::<Vec<_>>();
        referenced.sort_by(|a, b| (a.0.id(), &a.1).cmp(&(b.0.id(), &b.1)));
        for (object, path) in referenced {
            self.mint(object, &path);
        }
        (self.minted.into_values().collect(), self.losses)
    }
}

/// The kinds that the paths of an expression of `object` name.
struct Lookup<'p, 'a> {
    parameters: &'p Parameters<'a>,
    object: &'a ObjectRecord,
}

impl Scope for Lookup<'_, '_> {
    fn path(&mut self, path: &Path) -> Value {
        let unknown = Value::new(Kind::Unknown, Python::Object);
        let Some((target, value)) = self.parameters.resolve(self.object, path) else {
            return unknown;
        };
        let Some(operand) = self.parameters.operand(self.object, path) else {
            return unknown;
        };
        let kind = operand.kind();
        let python = match &target {
            _ if value && kind == Kind::Quantity(Quantity::REAL) => Python::Float,
            Target::Process(object, name) => {
                let mut components = name.split('.');
                let property = components
                    .next()
                    .and_then(|name| self.parameters.graph.names.property(object, name));
                let sub = components.map(str::to_owned).collect::<Vec<_>>();
                match property {
                    Some(property) if property_kind(&property.type_name, &sub) == kind => {
                        property_python(&property.type_name, &sub)
                    }
                    _ => Python::Unsettled,
                }
            }
            Target::Design(..) if kind == Kind::Quantity(Quantity::REAL) => Python::Unsettled,
            Target::Design(..) => Python::Object,
        };
        Value::new(kind, python)
    }

    fn range(&mut self, _from: &str, _to: &str) -> Option<Vec<Value>> {
        None
    }

    fn assume_integer(&mut self) {}
}

fn parameter_id(object: &ObjectRecord, path: &str) -> Result<ProcessParameterId, CodecError> {
    let encoded = cadmpeg_ir::ids::IdentityKey::encode_segment(path);
    ProcessParameterId::mint(format!(
        "fcstd:process:parameter#{}/{encoded}",
        id_key(object.id())
    ))
    .map_err(CodecError::malformed)
}

/// The values of one object, read field by field. A value that no field
/// takes is a parameter of the record that owns the object.
pub(super) struct Fields<'p, 'a> {
    pub(super) parameters: &'p mut Parameters<'a>,
    pub(super) object: &'a ObjectRecord,
    taken: BTreeSet<String>,
    pub(super) unstated: bool,
}

impl<'p, 'a> Fields<'p, 'a> {
    pub(super) fn new(parameters: &'p mut Parameters<'a>, object: &'a ObjectRecord) -> Self {
        Self {
            parameters,
            object,
            taken: BTreeSet::new(),
            unstated: false,
        }
    }

    pub(super) fn property(&self, name: &str) -> Option<&'a PropertyRecord> {
        self.parameters.graph.names.property(self.object, name)
    }

    /// A stored fact that no field states: the loss, and the mark.
    pub(super) fn charge(&mut self, detail: &str) {
        self.unstated = true;
        self.note(detail);
    }

    /// A member that its record needs: where it is not read, the record is
    /// marked.
    pub(super) fn needed<T>(&mut self, name: &str, member: Option<T>) -> Option<T> {
        if member.is_none() {
            self.charge(&format!("{name} is not a value that the record can state"));
        }
        member
    }

    /// A loss that leaves the record stated.
    pub(super) fn note(&mut self, detail: &str) {
        let label = self.parameters.graph.label(self.object);
        self.parameters.losses.push(
            FreecadLossCode::ProcessOperandNotTransferred
                .note(format!("FCStd CAM object {label}: {detail}")),
        );
    }

    /// Marks the property as one a field states, or one with no meaning for
    /// the record.
    pub(super) fn take(&mut self, name: &str) {
        self.taken.insert(name.to_owned());
    }

    /// The stored text, whatever drives it.
    pub(super) fn text(&self, name: &str) -> Option<&'a str> {
        self.property(name)
            .and_then(source::value)
            .filter(|text| !text.is_empty())
    }

    /// The stored item of an enumeration, whatever drives it.
    pub(super) fn option(&self, name: &str) -> Option<&'a str> {
        source::option(self.property(name)?)
    }

    pub(super) fn number(&self, name: &str) -> Option<f64> {
        source::number(self.property(name)?)
    }

    pub(super) fn flag(&self, name: &str) -> Option<bool> {
        source::flag(self.property(name)?)
    }

    pub(super) fn driven(&self, name: &str) -> bool {
        self.parameters.driven(self.object, name)
    }

    /// A number as a field of `T` holds it: bound where the source drives it,
    /// and a literal where `T` admits it. Another value stays a parameter.
    pub(super) fn dimension<T>(
        &mut self,
        name: &str,
        read: impl Fn(f64) -> Option<T>,
    ) -> Option<ProcessDimension<T>> {
        let number = self.number(name)?;
        let dimension = match self.parameters.bound(self.object, name) {
            Some(reference) => Dimension::Parameter(reference),
            None => Dimension::Literal(read(number)?),
        };
        self.take(name);
        Some(dimension)
    }

    /// A count of at least `least`.
    pub(super) fn count(&mut self, name: &str, least: u32) -> Option<ProcessDimension<u32>> {
        let count = u32::try_from(source::integer(self.property(name)?)?)
            .ok()
            .filter(|count| *count >= least);
        let dimension = match self.parameters.bound(self.object, name) {
            Some(reference) => Dimension::Parameter(reference),
            None => Dimension::Literal(count?),
        };
        self.take(name);
        Some(dimension)
    }

    pub(super) fn boolean(&mut self, name: &str) -> Option<ProcessDimension<bool>> {
        let flag = self.flag(name)?;
        self.take(name);
        Some(match self.parameters.bound(self.object, name) {
            Some(reference) => Dimension::Parameter(reference),
            None => Dimension::Literal(flag),
        })
    }

    /// An enumeration as a choice among the arms that `read` gives. An item
    /// with no arm stays a parameter.
    pub(super) fn choice<T>(
        &mut self,
        name: &str,
        read: impl Fn(&str) -> Option<T>,
    ) -> Option<Choice<T>> {
        let property = self.property(name)?;
        let Some(option) = source::option(property) else {
            if source::integer(property).is_some() {
                self.charge(&format!("{name} stores an index with no list item"));
            }
            return None;
        };
        let value = read(option);
        if self.driven(name) {
            let id = self.parameters.mint(self.object, name)?;
            self.take(name);
            return Some(Choice {
                value,
                parameters: BTreeSet::from([id]),
            });
        }
        let value = value?;
        self.take(name);
        Some(super::chosen(value))
    }

    /// The parameters that hold the named values, for a choice read from them
    /// together.
    pub(super) fn held(&mut self, names: &[&str]) -> BTreeSet<ProcessParameterId> {
        names
            .iter()
            .filter_map(|name| {
                let id = self.parameters.mint(self.object, name)?;
                self.take(name);
                Some(id)
            })
            .collect()
    }

    /// A field that states a formula over stored values: a literal, or where
    /// the source drives one of them a parameter that holds the formula.
    /// `template` names operand i as `{i}` and gives the parameter its name.
    pub(super) fn derived<T>(
        &mut self,
        names: &[&str],
        template: &str,
        quantity: Quantity,
        compute: impl Fn(&[f64]) -> f64,
        read: impl Fn(f64) -> Option<T>,
    ) -> Option<ProcessDimension<T>> {
        let numbers = names
            .iter()
            .map(|name| self.number(name))
            .collect::<Option<Vec<_>>>()?;
        let value = compute(&numbers);
        if !names.iter().any(|name| self.driven(name)) {
            let literal = read(value)?;
            for name in names {
                self.take(name);
            }
            return Some(Dimension::Literal(literal));
        }
        let mut text = template.to_owned();
        let mut label = template.to_owned();
        let mut refs = Vec::new();
        for (index, name) in names.iter().enumerate() {
            let operand = format!("{{{index}}}");
            let id = self.parameters.mint(self.object, name)?;
            refs.push(ParamRef::Process(id));
            text = text.replace(&operand, &format!("${index}"));
            label = label.replace(&operand, name);
            self.take(name);
        }
        let tree = expr::parse(&text, &refs, &[]).ok()?;
        let (factor, _) = stored_unit(quantity).canonical()?;
        let id =
            self.parameters
                .mint_derived(self.object, &label, quantity, tree, value * factor)?;
        Some(Dimension::Parameter(ParamRef::Process(id)))
    }

    /// The object's placement.
    pub(super) fn placement(&mut self) -> Option<Transform> {
        let property = self.property("Placement")?;
        self.take("Placement");
        let placement = source::placement(property);
        if placement.is_none() {
            self.charge("Placement is not a frame");
        }
        placement
    }

    /// Charges a placement the record has no field for.
    pub(super) fn unplaced(&mut self) {
        if self
            .placement()
            .is_some_and(|placement| placement != Transform::identity())
        {
            self.held(&["Placement.Base.x", "Placement.Base.y", "Placement.Base.z"]);
            self.charge("Placement moves the record, which has no field for it");
        }
    }

    /// Makes each expression that no field binds a parameter. A field that
    /// states the value an expression drives does not bind it.
    fn expressions(&mut self) {
        self.parameters.read.insert(self.object.id().as_str());
        let unbound = self
            .parameters
            .expressions
            .get(self.object.id().as_str())
            .into_iter()
            .flat_map(BTreeMap::keys)
            .filter(|path| {
                let key = (self.object.id().as_str(), (*path).clone());
                !self.parameters.bound.contains(&key)
                    && !parameter_id(self.object, path)
                        .is_ok_and(|id| self.parameters.minted.contains_key(&id))
            })
            .cloned()
            .collect::<Vec<_>>();
        for path in unbound {
            if self.parameters.mint(self.object, &path).is_none() {
                self.charge(&format!("the expression of {path} is not read"));
            } else if self.taken.contains(path.split('.').next().unwrap_or(&path)) {
                self.charge(&format!(
                    "a field states the value of {path} and does not bind its expression"
                ));
            }
        }
    }

    /// Makes each value that no field has taken a parameter. An empty text,
    /// list, or link is no value.
    pub(super) fn rest(&mut self) {
        let properties = self.parameters.graph.properties(self.object).to_vec();
        for property in properties {
            let name = property.name.as_str();
            if self.taken.contains(name) || STRUCTURE.contains(&name) {
                continue;
            }
            if name == "Placement" {
                self.unplaced();
                continue;
            }
            if source::unreadable(property) {
                self.charge(&format!("{name} is unreadable"));
                continue;
            }
            if property.type_name == "App::PropertyEnumeration"
                && source::option(property) == Some("")
            {
                continue;
            }
            let points = property.type_name == "App::PropertyVectorList";
            if points
                && self
                    .parameters
                    .graph
                    .points(property)
                    .is_some_and(|points| points.is_empty())
            {
                continue;
            }
            let paths = match property.type_name.as_str() {
                "App::PropertyVectorDistance" | "App::PropertyVector" | "App::PropertyPosition" => {
                    vec![
                        format!("{name}.x"),
                        format!("{name}.y"),
                        format!("{name}.z"),
                    ]
                }
                _ => vec![name.to_owned()],
            };
            let held = paths
                .iter()
                .filter(|path| self.parameters.mint(self.object, path).is_some())
                .count();
            if held == 0 && holds_value(property) {
                self.charge(&format!("{name} is not read"));
            }
        }
        self.expressions();
    }
}

/// Whether the property stores more than an empty text, list, or link.
fn holds_value(property: &PropertyRecord) -> bool {
    if property.links().iter().flatten().next().is_some() || !property.side_entries().is_empty() {
        return true;
    }
    property.values().iter().any(|value| {
        value
            .attributes
            .iter()
            .any(|(name, text)| match name.as_str() {
                "count" => text != "0",
                "file" | "value" | "obj" | "name" | "sub" => !text.is_empty(),
                _ => true,
            })
    })
}
