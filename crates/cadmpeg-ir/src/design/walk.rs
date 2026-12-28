// SPDX-License-Identifier: Apache-2.0
//! What a design record holds, from one listing of the fields of each design
//! type.
//!
//! [`Walk`] shows a [`Visit`] each selection, construction, dimension,
//! expression, and reference inside a value. [`WalkMut`] gives a [`VisitMut`]
//! each selection and construction, to change in place. One entry of a
//! `walk_fields!` listing implements both, so a validation rule and a decoder
//! reach the same fields.
//!
//! The family modules hold one entry per design type. An entry destructures
//! its type with no rest pattern and no wildcard arm, so the crate does not
//! compile until the entry names each field and each variant:
//!
//! - To add a field, name it in the entry of its type: `field` walks it;
//!   `field => "Type.field"` walks an operand that only a feature marked
//!   `unstated` leaves out; `field: _` skips a field that holds nothing a
//!   visitor takes, or an id that a rule of its own resolves.
//! - To add an operation, add its variant to the `FeatureOperation` entry in
//!   `root.rs`, and an entry for its type to the module of its family. The
//!   validator, the normalizer, and each decoder that walks operations then
//!   reach it. The accessors of `FeatureOperation` in `design/feature.rs` also
//!   list each operation, and the compiler asks for it there.
//!
//! The compiler does not check these places:
//!
//! - `field: _` is the decision of the author of the entry.
//! - The walk of a `Selection` reads its fields by name.
//! - `Walk` shows nothing of a `Picked`, a `DefinitionOverride`, or a
//!   `FeatureStateOverride`. The caller visits what these hold.
//!
//! The names of an entry are in walk order, which decides the order of the
//! findings, so do not sort them.
//!
//! This module holds the walks of the selection, construction, expression,
//! and dimension types, and of the containers. The ids that a rule of their
//! own resolves (picks, dimensions, expressions, occurrence paths, and a
//! sketch's own entities) are not references.

/// Destructures `$value` as `Self` and walks, in written order, each name the
/// matched pattern binds. A pattern that binds `native_options` and then
/// `source_settings` also shows the two maps together.
macro_rules! walk_shape {
    (@name $call:tt _) => {};
    (@name $call:tt $skipped:ident _) => {};
    (@name [walk $ctx:ident $visit:ident] $name:ident) => {
        $crate::design::walk::Walk::walk($name, $ctx, $visit)?;
    };
    (@name [walk $ctx:ident $visit:ident] $name:ident => $operand:literal) => {
        $crate::design::walk::operand($name.as_ref(), $operand, $ctx, $visit)?;
    };
    (@name [walk $ctx:ident $visit:ident] $name:ident => [$operand:literal]) => {
        for entry in $crate::design::walk::Operands::operands($name) {
            $crate::design::walk::operand(entry, $operand, $ctx, $visit)?;
        }
    };
    (@name [walk $ctx:ident $visit:ident] $name:ident => ($place:expr)) => {
        $visit.expression($place, $name)?;
        $crate::design::walk::Walk::walk($name, $ctx, $visit)?;
    };
    (@name [walk_mut $ctx:ident $visit:ident] $name:ident $(=> $operand:tt)?) => {
        $crate::design::walk::WalkMut::walk_mut($name, $ctx, $visit)?;
    };
    (@options [walk $ctx:ident $visit:ident]
        [native_options source_settings $($rest:ident)*]
        [$native:ident $settings:ident $($names:ident)*]) => {
        $visit.options($native, $settings)?;
    };
    (@options [walk $ctx:ident $visit:ident] [source_settings $($rest:ident)*] $names:tt) => {
        compile_error!("name `source_settings` directly after `native_options`");
    };
    (@options [walk $ctx:ident $visit:ident]
        [$first:ident $($rest:ident)*] [$name:ident $($names:ident)*]) => {
        $crate::design::walk::walk_shape!(@options [walk $ctx $visit] [$($rest)*] [$($names)*]);
    };
    (@options $call:tt $fields:tt $names:tt) => {};
    ($value:ident, $call:tt, struct {
        $($field:ident $(: $skip:tt)? $(=> $operand:tt)?),* $(,)?
    }) => {
        let Self { $($field $(: $skip)?),* } = $value;
        $($crate::design::walk::walk_shape!(@name $call $field $($skip)? $(=> $operand)?);)*
        $crate::design::walk::walk_shape!(@options $call [$($field)*] [$($field)*]);
    };
    ($value:ident, $call:tt, enum {
        $($variant:ident $(($($item:tt $(=> $item_operand:tt)?),*))? $({
            $($field:ident $(: $skip:tt)? $(=> $operand:tt)?),* $(,)?
        })?),*
        $(,)?
    }) => {
        match $value {
            $(Self::$variant $(($($item),*))? $({ $($field $(: $skip)?),* })? => {
                $($($crate::design::walk::walk_shape!(@name $call $item $(=> $item_operand)?);)*)?
                $(
                    $($crate::design::walk::walk_shape!(@name $call $field $($skip)? $(=> $operand)?);)*
                    $crate::design::walk::walk_shape!(@options $call [$($field)*] [$($field)*]);
                )?
            })*
        }
    };
}
pub(crate) use walk_shape;

/// Implements [`WalkMut`] for each listed type, whose entry has the form that
/// `walk_fields!` states. A design type has an entry here only where its
/// [`Walk`] needs a function of its own.
macro_rules! walk_mut_fields {
    (@nested $ctx:ident $type:ty) => {
        let _depth = $ctx.enter_nested(stringify!($type))?;
    };
    (@scoped $ctx:ident $type:ty) => {};
    ($($shape:ident $type:ty $(, $marker:ident)? $(where $param:ident $(: $bound:path)?)?
        { $($body:tt)* })*) => {$(
        impl<$($param $(: $bound)?)?> $crate::design::walk::WalkMut for $type {
            fn walk_mut<V: $crate::design::walk::VisitMut>(
                &mut self,
                ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                visit: &mut V,
            ) -> Result<(), cadmpeg_core::CodecError> {
                $($crate::design::walk::walk_mut_fields!(@$marker ctx $type);)?
                $crate::design::walk::walk_shape!(
                    self, [walk_mut ctx visit], $shape { $($body)* }
                );
                Ok(())
            }
        }
    )*};
}
pub(crate) use walk_mut_fields;

/// Implements [`Walk`] and [`WalkMut`] for each listed type. An entry states
/// the type's fields, or its variants, as the patterns that destructure it:
///
/// - `field` walks the field.
/// - `field => "operand"` walks an operand that only a feature marked
///   `unstated` leaves out.
/// - `field => ["operand"]` does so for each entry of a list or an array.
/// - `field => (place)` walks an expression that occurs at `place`.
/// - `field: _` skips the field.
///
/// `scoped` first shows the definition whose design scope the value's `scope`
/// names. `nested` charges a level of nesting, for a type that holds itself.
macro_rules! walk_fields {
    (@nested $value:ident $ctx:ident $visit:ident $type:ty) => {
        let _depth = $ctx.enter_nested(stringify!($type))?;
    };
    (@scoped $value:ident $ctx:ident $visit:ident $type:ty) => {
        $visit.reference($crate::design::walk::Reference {
            kind: $crate::design::walk::Named::Scope,
            id: $value.scope.as_str(),
        })?;
    };
    ($($shape:ident $type:ty $(, $marker:ident)? $(where $param:ident $(: $bound:path)?)?
        { $($body:tt)* })*) => {$(
        impl<$($param $(: $bound)?)?> $crate::design::walk::Walk for $type {
            fn walk<'a, V: $crate::design::walk::Visit<'a>>(
                &'a self,
                ctx: &cadmpeg_core::decode::DecodeContext<'_>,
                visit: &mut V,
            ) -> Result<(), cadmpeg_core::CodecError> {
                $(walk_fields!(@$marker self ctx visit $type);)?
                walk_shape!(self, [walk ctx visit], $shape { $($body)* });
                Ok(())
            }
        }
        walk_mut_fields! {
            $shape $type $(, $marker)? $(where $param $(: $bound)?)? { $($body)* }
        }
    )*};
}
mod assembly;
mod body;
mod configuration_rules;
mod datum;
mod dressup;
mod fabrication;
mod motion;
mod root;
mod route;
mod shared;
mod sheet_metal;
mod sketch;
mod surface;
mod swept;
mod weld;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::assets::AssetId;
use crate::design::configuration::DefinitionOverride;
use crate::design::construction::{
    AnyConstruction, Construction, ConstructionInput, ConstructionKind, FrameValue, InputReference,
    PostStep, ScalarDimension,
};
use crate::design::dimension::{Bound, Dimension, ParameterRef};
use crate::design::expr::{Expression, ExpressionToken, MeasureTarget, Neutral, Node};
use crate::design::ids::{
    ArrangementId, ConfigurationId, ContainerId, FeatureId, MotionStudyId, ParameterId,
    ParameterProgramId, SheetMetalRuleId, SketchId, SpatialSketchId, SpreadsheetId,
};
use crate::design::names::CodecName;
use crate::design::options::NativeOptions;
use crate::design::refs::Member;
use crate::design::selection::{
    MemberOrder, Members, OccurrencePath, PickContext, PickDomain, Picked, Picks, Propagation,
    Selection, SetSelection,
};
use crate::design::units::Quantity;
use crate::ids::{AppearanceId, OccurrenceId, PhysicalMaterialId, ProductDefinitionId};
use crate::scalar::Angle;
use crate::tessellation::TessellationId;

/// A value whose selections, constructions, dimensions, expressions, and
/// references a [`Visit`] can take.
pub trait Walk {
    /// Shows `visit` what this value holds, outermost first.
    ///
    /// # Errors
    ///
    /// Any error that `visit` returns, and a refusal of `ctx` where the value
    /// nests past the recursion ceiling.
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError>;
}

/// A value whose selections and constructions a [`VisitMut`] can change in
/// place.
pub trait WalkMut {
    /// Gives `visit` each selection and construction this value holds.
    ///
    /// # Errors
    ///
    /// Any error that `visit` returns, and a refusal of `ctx` where the value
    /// nests past the recursion ceiling.
    fn walk_mut<V: VisitMut>(
        &mut self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError>;
}

/// What a caller takes from a [`Walk`]. Each method takes nothing unless the
/// caller states it.
pub trait Visit<'a> {
    /// A selection, a reference of a construction included.
    fn selection<O: MemberOrder>(&mut self, _: &'a Selection<O>) -> Result<(), CodecError> {
        Ok(())
    }

    /// The participants of an assembly context under one effect.
    fn participants(&mut self, selection: &'a SetSelection) -> Result<(), CodecError> {
        self.selection(selection)
    }

    /// A construction, before the references of its inputs.
    fn construction<K: ConstructionKind>(
        &mut self,
        _: &'a Construction<K>,
    ) -> Result<(), CodecError> {
        Ok(())
    }

    /// A dimension.
    fn dimension<T: Bound>(&mut self, _: &'a Dimension<T>) -> Result<(), CodecError> {
        Ok(())
    }

    /// The angle of a rotation step, which a turn more or less leaves the
    /// same.
    fn rotation(&mut self, angle: &'a Dimension<Angle>) -> Result<(), CodecError> {
        self.dimension(angle)
    }

    /// An expression inside a feature operation or a sheet-metal rule, before
    /// the selections it measures.
    fn expression(&mut self, _: ExpressionPlace<'a>, _: &'a Expression) -> Result<(), CodecError> {
        Ok(())
    }

    /// A record the value names by a typed id.
    fn reference(&mut self, _: Reference<'a>) -> Result<(), CodecError> {
        Ok(())
    }

    /// An occurrence path held in a design record, pick context, or parameter
    /// reference.
    fn occurrence_path(&mut self, _: &'a OccurrencePath) -> Result<(), CodecError> {
        Ok(())
    }

    /// The frame of a native option.
    fn frame(&mut self, _: &'a FrameValue) -> Result<(), CodecError> {
        Ok(())
    }

    /// The `native_options` and the `source_settings` of one record.
    fn options(&mut self, _: &'a NativeOptions, _: &'a NativeOptions) -> Result<(), CodecError> {
        Ok(())
    }

    /// An operand that its operation needs and the record does not state.
    fn absent(&mut self, _: &'static str) -> Result<(), CodecError> {
        Ok(())
    }
}

/// What a caller changes in a [`WalkMut`]. Each method changes nothing unless
/// the caller states it.
pub trait VisitMut {
    /// A selection, a reference of a construction included.
    fn selection<O: MemberOrder>(&mut self, _: &mut Selection<O>) -> Result<(), CodecError> {
        Ok(())
    }

    /// A construction, after the references of its inputs.
    fn construction<K: ConstructionKind>(
        &mut self,
        _: &mut Construction<K>,
    ) -> Result<(), CodecError> {
        Ok(())
    }
}

/// Where an expression occurs inside a walked feature operation or sheet-metal
/// rule.
#[derive(Debug, Clone, Copy)]
pub enum ExpressionPlace<'a> {
    /// A `Law::Expression`, with the quantity of its law's value type where
    /// that type is a quantity.
    Law(Option<Quantity>),
    /// An `AngleRange.value`, with the quantity its rule's `yields` states.
    BendAllowance(Option<Quantity>),
    /// A pattern instance's expression for the seed parameter it names.
    Seed(&'a str),
}

/// The kind of record a reference names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Named {
    /// An appearance.
    Appearance,
    /// An arrangement.
    Arrangement,
    /// An asset.
    Asset,
    /// A design configuration.
    Configuration,
    /// A container.
    Container,
    /// A product definition.
    Definition,
    /// A feature.
    Feature,
    /// A physical material.
    Material,
    /// A motion study.
    MotionStudy,
    /// An occurrence.
    Occurrence,
    /// A design parameter.
    Parameter,
    /// A parameter program.
    Program,
    /// A sheet-metal rule.
    Rule,
    /// The design scope of a definition.
    Scope,
    /// A planar sketch.
    Sketch,
    /// A spatial sketch.
    SpatialSketch,
    /// A spreadsheet.
    Spreadsheet,
    /// A tessellation.
    Tessellation,
}

/// One record that a design record names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reference<'a> {
    /// The kind of the named record.
    pub kind: Named,
    /// The id of the named record.
    pub id: &'a str,
}

fn operand<'a, T: Walk, V: Visit<'a>>(
    value: Option<&'a T>,
    name: &'static str,
    ctx: &DecodeContext<'_>,
    visit: &mut V,
) -> Result<(), CodecError> {
    match value {
        Some(value) => value.walk(ctx, visit),
        None => visit.absent(name),
    }
}

/// A list or an array whose entries are operands.
trait Operands {
    type Operand;

    fn operands(&self) -> impl Iterator<Item = Option<&Self::Operand>>;
}

impl<T> Operands for Vec<Option<T>> {
    type Operand = T;

    fn operands(&self) -> impl Iterator<Item = Option<&T>> {
        self.iter().map(Option::as_ref)
    }
}

impl<T, const N: usize> Operands for [Option<T>; N] {
    type Operand = T;

    fn operands(&self) -> impl Iterator<Item = Option<&T>> {
        self.iter().map(Option::as_ref)
    }
}

impl<T, const N: usize> Operands for Option<[Option<T>; N]> {
    type Operand = T;

    fn operands(&self) -> impl Iterator<Item = Option<&T>> {
        self.iter().flatten().map(Option::as_ref)
    }
}

impl<T, const N: usize> Operands for Vec<[Option<T>; N]> {
    type Operand = T;

    fn operands(&self) -> impl Iterator<Item = Option<&T>> {
        self.iter().flatten().map(Option::as_ref)
    }
}

impl<O: MemberOrder> Walk for Selection<O> {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        visit.selection(self)?;
        let mut pending: Vec<&'a Picked> = match &self.picks {
            Picks::Named(members) => members.as_slice().iter().collect(),
            Picks::Rule {
                terms, excluded, ..
            } => terms
                .iter()
                .chain(excluded)
                .flat_map(|term| term.seeds.as_slice())
                .collect(),
            Picks::Unread => Vec::new(),
        };
        while let Some(pick) = pending.pop() {
            match &pick.context {
                Some(PickContext::Occurrence(path)) => visit.occurrence_path(path)?,
                Some(PickContext::InContext { own, target, .. }) => {
                    if let Some(path) = own {
                        visit.occurrence_path(path)?;
                    }
                    if let Some(path) = target {
                        visit.occurrence_path(path)?;
                    }
                }
                Some(PickContext::Definition(_)) | None => {}
            }
            if let Some(PickDomain::Limits { start, end }) = &pick.domain {
                if let Some(start) = start {
                    pending.push(start);
                }
                if let Some(end) = end {
                    pending.push(end);
                }
            }
        }
        propagations(self, ctx, visit)
    }
}

impl<O: MemberOrder> WalkMut for Selection<O> {
    fn walk_mut<V: VisitMut>(
        &mut self,
        _: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        visit.selection(self)
    }
}

fn propagations<'a, O: MemberOrder, V: Visit<'a>>(
    selection: &'a Selection<O>,
    ctx: &DecodeContext<'_>,
    visit: &mut V,
) -> Result<(), CodecError> {
    let Picks::Rule {
        terms, excluded, ..
    } = &selection.picks
    else {
        return Ok(());
    };
    terms
        .iter()
        .chain(excluded)
        .try_for_each(|term| term.propagation.walk(ctx, visit))
}

impl<K: ConstructionKind> Walk for Construction<K> {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        let _depth = ctx.enter_nested("construction")?;
        let Self {
            inputs,
            after,
            solution: _,
            mode,
            resolved: _,
            resolved_in: _,
        } = self;
        after.walk(ctx, visit)?;
        visit.construction(self)?;
        inputs.walk(ctx, visit)?;
        mode.walk(ctx, visit)
    }
}

impl<K: ConstructionKind> WalkMut for Construction<K> {
    fn walk_mut<V: VisitMut>(
        &mut self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        let _depth = ctx.enter_nested("construction")?;
        let Self {
            inputs,
            after: _,
            solution: _,
            mode,
            resolved: _,
            resolved_in: _,
        } = self;
        inputs.walk_mut(ctx, visit)?;
        mode.walk_mut(ctx, visit)?;
        visit.construction(self)
    }
}

walk_fields! {
    struct ConstructionInput { role: _, value, reference, reversed: _ }
    enum InputReference { Picks(selection), Built(construction) }
    enum AnyConstruction {
        Point(construction),
        Direction(construction),
        Axis(construction),
        Plane(construction),
        Frame(construction),
        Curve(construction),
    }
    enum ScalarDimension {
        Length(f0),
        Angle(f0),
        Ratio(f0),
        Uv { u, v },
        Position { x, y, z },
        Components { x, y, z },
        PlaneEquation { a, b, c, d },
        ParameterRatio(f0),
    }
    enum Propagation { Connected { continuity: _, angle, gap }, Off, Minimal, Native(_) }
}

impl Walk for PostStep {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        match self {
            Self::Flip(flip) => visit.dimension(flip),
            Self::Translate { axis: _, distance } => visit.dimension(distance),
            Self::Rotate { axis: _, angle } => visit.rotation(angle),
            Self::AxisRotate { axis, angle } => {
                axis.walk(ctx, visit)?;
                visit.rotation(angle)
            }
            Self::Fixed(_) => Ok(()),
        }
    }
}

macro_rules! walk_pair {
    ([$($gen:tt)*] $ty:ty where $t:ident $(: ? $b:ident)?;
        walk($self:ident, $ctx:ident, $visit:ident) $body:expr;
        walk_mut($mself:ident, $mctx:ident, $mvisit:ident) $mbody:expr $(;)?) => {
        impl<$($gen)*> Walk for $ty where $t: Walk $(+ ?$b)? {
            fn walk<'a, V: Visit<'a>>(
                &'a $self,
                $ctx: &DecodeContext<'_>,
                $visit: &mut V,
            ) -> Result<(), CodecError> {
                $body
            }
        }
        impl<$($gen)*> WalkMut for $ty where $t: WalkMut $(+ ?$b)? {
            fn walk_mut<V: VisitMut>(
                &mut $mself,
                $mctx: &DecodeContext<'_>,
                $mvisit: &mut V,
            ) -> Result<(), CodecError> {
                $mbody
            }
        }
    };
}

macro_rules! walk_neutral {
    (Walk, $operands:ident) => {
        impl<R: Walk> Walk for Neutral<R> {
            fn walk<'a, V: Visit<'a>>(
                &'a self,
                ctx: &DecodeContext<'_>,
                visit: &mut V,
            ) -> Result<(), CodecError> {
                let mut stack: Vec<&'a Node<R>> = vec![&self.0];
                while let Some(node) = stack.pop() {
                    match node {
                        Node::Reference(reference) => {
                            reference.walk(ctx, visit)?;
                            continue;
                        }
                        Node::Measure(measure) => {
                            if let MeasureTarget::Selection(selection) = &measure.of {
                                selection.walk(ctx, visit)?;
                            }
                            continue;
                        }
                        _ => {}
                    }
                    let operands: Vec<_> = node.$operands().collect();
                    stack.extend(operands.into_iter().rev());
                }
                Ok(())
            }
        }
    };
    (WalkMut, $operands:ident) => {
        impl<R> WalkMut for Neutral<R> {
            fn walk_mut<V: VisitMut>(
                &mut self,
                ctx: &DecodeContext<'_>,
                visit: &mut V,
            ) -> Result<(), CodecError> {
                let mut stack: Vec<&mut Node<R>> = vec![&mut self.0];
                while let Some(node) = stack.pop() {
                    if let Node::Measure(measure) = &mut *node {
                        if let MeasureTarget::Selection(selection) = &mut measure.of {
                            selection.walk_mut(ctx, visit)?;
                        }
                        continue;
                    }
                    let operands: Vec<_> = node.$operands().collect();
                    stack.extend(operands.into_iter().rev());
                }
                Ok(())
            }
        }
    };
}

macro_rules! walk_expression {
    (Walk) => {
        impl<R: Walk> Walk for Expression<R> {
            fn walk<'a, V: Visit<'a>>(
                &'a self,
                ctx: &DecodeContext<'_>,
                visit: &mut V,
            ) -> Result<(), CodecError> {
                match self {
                    Self::Neutral(neutral) => neutral.walk(ctx, visit),
                    Self::Source {
                        tokens, unplaced, ..
                    } => {
                        tokens.walk(ctx, visit)?;
                        unplaced.walk(ctx, visit)
                    }
                }
            }
        }
    };
    (WalkMut) => {
        impl<R> WalkMut for Expression<R> {
            fn walk_mut<V: VisitMut>(
                &mut self,
                ctx: &DecodeContext<'_>,
                visit: &mut V,
            ) -> Result<(), CodecError> {
                match self {
                    Self::Neutral(neutral) => neutral.walk_mut(ctx, visit),
                    Self::Source { .. } => Ok(()),
                }
            }
        }
    };
}

impl<R> Leaf for ExpressionToken<R> {}

impl<R> WalkMut for ExpressionToken<R> {
    fn walk_mut<V: VisitMut>(
        &mut self,
        _: &DecodeContext<'_>,
        _: &mut V,
    ) -> Result<(), CodecError> {
        Ok(())
    }
}

impl<R: Walk> Walk for ExpressionToken<R> {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        match self {
            Self::Text(_) => Ok(()),
            Self::Reference(reference) => reference.walk(ctx, visit),
        }
    }
}

impl Walk for OccurrencePath {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        _: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        visit.occurrence_path(self)
    }
}

impl Walk for ParameterRef {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        _: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        if let Some(path) = &self.through {
            visit.occurrence_path(path)?;
        }
        Ok(())
    }
}

walk_expression!(Walk);
walk_expression!(WalkMut);
walk_neutral!(Walk, operands);
walk_neutral!(WalkMut, operands_mut);

impl<T: Bound> Walk for Dimension<T> {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        _: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        visit.dimension(self)
    }
}

impl<T: Bound> WalkMut for Dimension<T> {
    fn walk_mut<V: VisitMut>(
        &mut self,
        _: &DecodeContext<'_>,
        _: &mut V,
    ) -> Result<(), CodecError> {
        Ok(())
    }
}

/// A value that holds no selection and no construction, so that a set of it
/// has nothing to change in place.
pub trait Leaf {}

macro_rules! leaves {
    ($($type:ty),* $(,)?) => {$(
        impl Leaf for $type {}

        impl WalkMut for $type {
            fn walk_mut<V: VisitMut>(
                &mut self,
                _: &DecodeContext<'_>,
                _: &mut V,
            ) -> Result<(), CodecError> {
                Ok(())
            }
        }
    )*};
}

macro_rules! empty {
    ($($type:ty),* $(,)?) => {
        leaves!($($type),*);
        $(
            impl Walk for $type {
                fn walk<'a, V: Visit<'a>>(
                    &'a self,
                    _: &DecodeContext<'_>,
                    _: &mut V,
                ) -> Result<(), CodecError> {
                    Ok(())
                }
            }
        )*
    };
}

empty!(bool, u32, CodecName, DefinitionOverride, Picked);
leaves!(OccurrencePath, ParameterRef);

macro_rules! references {
    ($($id:ty => $kind:ident),* $(,)?) => {
        leaves!($($id),*);
        $(
            impl Walk for $id {
                fn walk<'a, V: Visit<'a>>(
                    &'a self,
                    _: &DecodeContext<'_>,
                    visit: &mut V,
                ) -> Result<(), CodecError> {
                    visit.reference(Reference {
                        kind: Named::$kind,
                        id: self.as_str(),
                    })
                }
            }
        )*
    };
}

references! {
    AppearanceId => Appearance,
    ArrangementId => Arrangement,
    AssetId => Asset,
    ConfigurationId => Configuration,
    ContainerId => Container,
    FeatureId => Feature,
    MotionStudyId => MotionStudy,
    OccurrenceId => Occurrence,
    ParameterId => Parameter,
    ParameterProgramId => Program,
    PhysicalMaterialId => Material,
    ProductDefinitionId => Definition,
    SheetMetalRuleId => Rule,
    SketchId => Sketch,
    SpatialSketchId => SpatialSketch,
    SpreadsheetId => Spreadsheet,
    TessellationId => Tessellation,
}

impl Leaf for Member {}

walk_pair! {
    [T] Option<T> where T;
    walk(self, ctx, visit) self.as_ref().map_or(Ok(()), |value| value.walk(ctx, visit));
    walk_mut(self, ctx, visit) self.as_mut().map_or(Ok(()), |value| value.walk_mut(ctx, visit));
}

walk_pair! {
    [T] Box<T> where T: ?Sized;
    walk(self, ctx, visit) (**self).walk(ctx, visit);
    walk_mut(self, ctx, visit) (**self).walk_mut(ctx, visit);
}

walk_pair! {
    [T] [T] where T;
    walk(self, ctx, visit) self.iter().try_for_each(|value| value.walk(ctx, visit));
    walk_mut(self, ctx, visit) self.iter_mut().try_for_each(|value| value.walk_mut(ctx, visit));
}

walk_pair! {
    [T] Vec<T> where T;
    walk(self, ctx, visit) self.as_slice().walk(ctx, visit);
    walk_mut(self, ctx, visit) self.as_mut_slice().walk_mut(ctx, visit);
}

walk_pair! {
    [T, const N: usize] [T; N] where T;
    walk(self, ctx, visit) self.as_slice().walk(ctx, visit);
    walk_mut(self, ctx, visit) self.as_mut_slice().walk_mut(ctx, visit);
}

impl<T: Walk> Walk for BTreeSet<T> {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        self.iter().try_for_each(|value| value.walk(ctx, visit))
    }
}

impl<T: Leaf> WalkMut for BTreeSet<T> {
    fn walk_mut<V: VisitMut>(
        &mut self,
        _: &DecodeContext<'_>,
        _: &mut V,
    ) -> Result<(), CodecError> {
        Ok(())
    }
}

impl<K: Walk, T: Walk> Walk for BTreeMap<K, T> {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        self.keys().try_for_each(|key| key.walk(ctx, visit))?;
        self.values().try_for_each(|value| value.walk(ctx, visit))
    }
}

impl<K, T: WalkMut> WalkMut for BTreeMap<K, T> {
    fn walk_mut<V: VisitMut>(
        &mut self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        self.values_mut()
            .try_for_each(|value| value.walk_mut(ctx, visit))
    }
}

impl<T: Walk, O> Walk for Members<T, O> {
    fn walk<'a, V: Visit<'a>>(
        &'a self,
        ctx: &DecodeContext<'_>,
        visit: &mut V,
    ) -> Result<(), CodecError> {
        self.as_slice().walk(ctx, visit)
    }
}

impl<T: Leaf, O> WalkMut for Members<T, O> {
    fn walk_mut<V: VisitMut>(
        &mut self,
        _: &DecodeContext<'_>,
        _: &mut V,
    ) -> Result<(), CodecError> {
        Ok(())
    }
}

impl crate::document::Design {
    /// Visits every occurrence id referenced anywhere in this design's arenas
    /// through the exhaustive typed design walk, without JSON serialization.
    ///
    /// # Errors
    ///
    /// Returns any error from `visitor` or depth exhaustion from `ctx`.
    #[doc(hidden)]
    pub fn visit_occurrence_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        use crate::schema::rewrite::typed::RewriteIdentities;
        struct OccurrenceIds<'f>(&'f mut dyn FnMut(&str) -> Result<(), CodecError>);
        impl<'a> Visit<'a> for OccurrenceIds<'_> {
            fn reference(&mut self, reference: Reference<'a>) -> Result<(), CodecError> {
                if reference.kind == Named::Occurrence {
                    (self.0)(reference.id)?;
                }
                Ok(())
            }
            fn occurrence_path(&mut self, path: &'a OccurrencePath) -> Result<(), CodecError> {
                for step in &path.0 {
                    if let Some(id) = step.occurrence.occurrence_id() {
                        (self.0)(id.as_str())?;
                    }
                }
                Ok(())
            }
        }
        let mut visit = OccurrenceIds(visitor);
        self.scopes.walk(ctx, &mut visit)?;
        self.containers.walk(ctx, &mut visit)?;
        self.features.walk(ctx, &mut visit)?;
        self.sketches.walk(ctx, &mut visit)?;
        self.sketch_entities.walk(ctx, &mut visit)?;
        self.sketch_constraints.walk(ctx, &mut visit)?;
        self.spatial_sketches.walk(ctx, &mut visit)?;
        self.spatial_sketch_entities.walk(ctx, &mut visit)?;
        self.spatial_sketch_constraints.walk(ctx, &mut visit)?;
        self.parameters.walk(ctx, &mut visit)?;
        self.sheet_metal_rules.walk(ctx, &mut visit)?;
        self.programs.walk(ctx, &mut visit)?;
        for config in &self.configurations {
            config.walk(ctx, &mut visit)?;
            for feature_override in config.overrides.features.values() {
                if let Some(definition) = &feature_override.definition {
                    definition.walk(ctx, &mut visit)?;
                }
            }
        }
        self.arrangements.walk(ctx, &mut visit)?;
        self.publications.walk(ctx, &mut visit)?;
        for evaluation in &self.evaluations {
            if let Some(content) = &evaluation.content {
                let delta = &content.delta;
                delta
                    .members
                    .keys()
                    .try_for_each(|id| id.walk(ctx, &mut visit))?;
                delta
                    .instance_bodies
                    .keys()
                    .try_for_each(|path| visit.occurrence_path(path))?;
                delta
                    .poses
                    .keys()
                    .try_for_each(|path| visit.occurrence_path(path))?;
                delta.records.visit_identity_references(ctx, visit.0)?;
            }
        }
        Ok(())
    }
}
