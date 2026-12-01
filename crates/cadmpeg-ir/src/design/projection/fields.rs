// SPDX-License-Identifier: Apache-2.0
//! The fields of the model records that design records restate. Each key is
//! a field name of the record type in its JSON form, and the impls of each enum destructure the record by
//! those names, so every variant names a field and every field has one.

use crate::features::parameters::DesignParameter as ModelParameter;
use crate::features::serialization::FeatureWriteWire;
use crate::sketches::{Sketch as ModelSketch, SketchConstraint as ModelSketchConstraint};

/// A field of a record, named by its wire key.
pub trait Field: Copy + Ord + 'static {
    /// The field's wire key.
    fn key(self) -> &'static str;
}

/// Implements [`Field`] for the field enum `$name`, each variant keyed by its
/// field name.
macro_rules! field_keys {
    ($name:ident { $($field:ident => $variant:ident),+ $(,)? }) => {
        impl $name {
            /// Every field, in declared order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];
        }

        impl Field for $name {
            fn key(self) -> &'static str {
                match self {
                    $(Self::$variant => stringify!($field)),+
                }
            }
        }
    };
}

/// Implements [`Field`] for the field enum of a model record type. A field
/// the type gains or renames fails to compile here.
macro_rules! model_fields {
    ($name:ident of $record:ident $(<$lifetime:lifetime>)? { $($field:ident => $variant:ident),+ $(,)? }) => {
        field_keys!($name { $($field => $variant),+ });

        const _: fn(&$record$(<$lifetime>)?) = |record| {
            let $record { id: _, $($field: _),+ } = record;
        };
    };
}

/// A field of a model feature, as the wire writes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModelFeatureField {
    /// `product_definition`
    ProductDefinition,
    /// `ordinal`
    Ordinal,
    /// `name`
    Name,
    /// `suppressed`
    Suppressed,
    /// `regeneration_parent`
    RegenerationParent,
    /// `dependencies`
    Dependencies,
    /// `source_properties`
    SourceProperties,
    /// `source_tag`
    SourceTag,
    /// `source_text`
    SourceText,
    /// `source_content`
    SourceContent,
    /// `outputs`
    Outputs,
    /// `definition`
    Definition,
    /// `native_ref`
    NativeRef,
}

model_fields! {
    ModelFeatureField of FeatureWriteWire<'_> {
        product_definition => ProductDefinition,
        ordinal => Ordinal,
        name => Name,
        suppressed => Suppressed,
        regeneration_parent => RegenerationParent,
        dependencies => Dependencies,
        source_properties => SourceProperties,
        source_tag => SourceTag,
        source_text => SourceText,
        source_content => SourceContent,
        outputs => Outputs,
        definition => Definition,
        native_ref => NativeRef,
    }
}

/// A field of a model parameter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModelParameterField {
    /// `product_definition`
    ProductDefinition,
    /// `owner`
    Owner,
    /// `ordinal`
    Ordinal,
    /// `name`
    Name,
    /// `expression`
    ExpressionText,
    /// `display`
    Display,
    /// `value`
    Value,
    /// `dependencies`
    Dependencies,
    /// `properties`
    Properties,
    /// `pmi`
    Pmi,
    /// `native_ref`
    NativeRef,
}

model_fields! {
    ModelParameterField of ModelParameter {
        product_definition => ProductDefinition,
        owner => Owner,
        ordinal => Ordinal,
        name => Name,
        expression => ExpressionText,
        display => Display,
        value => Value,
        dependencies => Dependencies,
        properties => Properties,
        pmi => Pmi,
        native_ref => NativeRef,
    }
}

/// A field of a model sketch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModelSketchField {
    /// `name`
    Name,
    /// `configuration`
    Configuration,
    /// `visible`
    Visible,
    /// `placement`
    Placement,
    /// `profiles`
    Profiles,
    /// `native_ref`
    NativeRef,
}

model_fields! {
    ModelSketchField of ModelSketch {
        name => Name,
        configuration => Configuration,
        visible => Visible,
        placement => Placement,
        profiles => Profiles,
        native_ref => NativeRef,
    }
}

/// A field of a model sketch entity. The type keeps its identity private,
/// so the serialization test checks these keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModelSketchEntityField {
    /// `sketch`
    Sketch,
    /// `construction`
    Construction,
    /// `native_ref`
    NativeRef,
    /// `geometry_ref`
    GeometryRef,
    /// `endpoint_refs`
    EndpointRefs,
    /// `center_ref`
    CenterRef,
    /// `geometry`
    Geometry,
}

field_keys!(ModelSketchEntityField {
    sketch => Sketch,
    construction => Construction,
    native_ref => NativeRef,
    geometry_ref => GeometryRef,
    endpoint_refs => EndpointRefs,
    center_ref => CenterRef,
    geometry => Geometry,
});

/// A field of a model sketch constraint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModelSketchConstraintField {
    /// `sketch`
    Sketch,
    /// `definition`
    Definition,
    /// `name`
    Name,
    /// `driving`
    Driving,
    /// `active`
    Active,
    /// `virtual_space`
    VirtualSpace,
    /// `visible`
    Visible,
    /// `orientation`
    Orientation,
    /// `label_distance`
    LabelDistance,
    /// `label_position`
    LabelPosition,
    /// `metadata`
    Metadata,
    /// `native_ref`
    NativeRef,
}

model_fields! {
    ModelSketchConstraintField of ModelSketchConstraint {
        sketch => Sketch,
        definition => Definition,
        name => Name,
        driving => Driving,
        active => Active,
        virtual_space => VirtualSpace,
        visible => Visible,
        orientation => Orientation,
        label_distance => LabelDistance,
        label_position => LabelPosition,
        metadata => Metadata,
        native_ref => NativeRef,
    }
}

#[cfg(test)]
mod tests;
