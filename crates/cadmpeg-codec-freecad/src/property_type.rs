// SPDX-License-Identifier: Apache-2.0
//! The property types of `FreeCAD` that the reader knows.

use cadmpeg_ir::design::units::Quantity;
use serde::{Deserialize, Serialize};

/// Format-level property value families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PropertyFamily {
    /// Boolean, integer, or floating scalar.
    Scalar,
    /// Unit-bearing quantity.
    Quantity,
    /// Enumeration value and option table.
    Enumeration,
    /// Two-, three-, or four-component vector.
    Vector,
    /// Matrix value.
    Matrix,
    /// Placement or transform value.
    Placement,
    /// Text, path, UUID, or byte-string value.
    String,
    /// Key/value map.
    Map,
    /// Ordered list.
    List,
    /// Object, subobject, or external link.
    Link,
    /// Expression bindings.
    Expression,
    /// Embedded or external file reference.
    File,
    /// Exact geometry, mesh, or point carrier.
    Geometry,
    /// Inert serialized Python value.
    PythonObject,
    /// Type without a settled family mapping.
    Unknown,
}

/// The elements that hold the value of a property, as [`property_type`] gives
/// them, for a reader that states the type or takes the element of any type.
pub(crate) const BOOL_TAG: &str = "Bool";
pub(crate) const INTEGER_TAG: &str = "Integer";
pub(crate) const FLOAT_TAG: &str = "Float";
pub(crate) const STRING_TAG: &str = "String";
pub(crate) const VECTOR_TAG: &str = "PropertyVector";
pub(crate) const VECTOR_LIST_TAG: &str = "VectorList";
pub(crate) const FLOAT_LIST_TAG: &str = "FloatList";
pub(crate) const PLACEMENT_TAG: &str = "PropertyPlacement";
pub(crate) const PLACEMENT_LIST_TAG: &str = "PlacementList";
pub(crate) const GEOMETRY_LIST_TAG: &str = "GeometryList";
pub(crate) const CONSTRAINT_LIST_TAG: &str = "ConstraintList";
/// The element of a `Part::PropertyPartShape`, which other elements may follow.
pub(crate) const PART_SHAPE_TAG: &str = "Part";
pub(crate) const POINTS_TAG: &str = "Points";
pub(crate) const BOOL_LIST_TAG: &str = "BoolList";
pub(crate) const COLOR_LIST_TAG: &str = "ColorList";
pub(crate) const MATERIAL_TAG: &str = "PropertyMaterial";
pub(crate) const MATERIAL_LIST_TAG: &str = "MaterialList";
pub(crate) const FILE_INCLUDED_TAG: &str = "FileIncluded";
pub(crate) const INTEGER_LIST_TAG: &str = "IntegerList";
pub(crate) const INTEGER_ITEM_TAG: &str = "I";
pub(crate) const INTEGER_SET_TAG: &str = "IntegerSet";
pub(crate) const STRING_LIST_TAG: &str = "StringList";
pub(crate) const MAP_TAG: &str = "Map";
pub(crate) const MAP_ITEM_TAG: &str = "Item";
pub(crate) const PYTHON_TAG: &str = "Python";
pub(crate) const PERSISTENT_OBJECT_TAG: &str = "PersistentObject";
pub(crate) const EXPRESSION_ENGINE_TAG: &str = "ExpressionEngine";
pub(crate) const EXPRESSION_TAG: &str = "Expression";
pub(crate) const LINK_TAG: &str = "Link";
pub(crate) const SUB_TAG: &str = "Sub";
pub(crate) const XLINK_TAG: &str = "XLink";

/// The value that a property of a runtime type holds in its root element.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoredKind {
    Boolean,
    Integer,
    Enumeration,
    /// A finite number that states no dimension.
    Number,
    /// A finite number in the internal units of `FreeCAD`. The dimension is
    /// absent where the decoder has none for the type.
    Quantity(Option<Quantity>),
    Text,
    PersistentObject,
    FileIncluded,
    Vector,
    /// A list that a side entry holds.
    SideList,
    BoolList,
    IntegerList,
    IntegerSet,
    StringList,
    Map,
    Matrix,
    Placement,
    Rotation,
    Color,
    Material,
    MaterialList,
    PythonObject,
    /// Links, geometry and the types that have no one value.
    Other,
}

/// The dimension of the quantity type `App::Property<name>`.
fn dimension(name: &str) -> Option<Quantity> {
    Some(match name {
        "Quantity" | "QuantityConstraint" => Quantity::REAL,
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
        "HeatFlux" => Quantity::of(0, 1, 0, -3),
        "Stiffness" => Quantity::of(0, 1, 0, -2),
        "StiffnessDensity" => Quantity::of(-2, 1, 0, -2),
        _ => return None,
    })
}

/// The dimension of the number that a property of the type holds, where it
/// holds a number whose dimension is read.
pub(crate) fn property_quantity(type_name: &str) -> Option<Quantity> {
    match property_type(type_name)?.value {
        StoredKind::Quantity(dimension) => dimension,
        StoredKind::Number | StoredKind::Integer => Some(Quantity::REAL),
        _ => None,
    }
}

/// The form of the links that a link property stores.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkForm {
    Link,
    LinkList,
    LinkSub,
    LinkSubList,
    XLink,
    XLinkSubList,
}

impl LinkForm {
    pub(crate) fn root(self) -> &'static str {
        match self {
            Self::Link => LINK_TAG,
            Self::LinkList => "LinkList",
            Self::LinkSub => "LinkSub",
            Self::LinkSubList => "LinkSubList",
            Self::XLink => XLINK_TAG,
            Self::XLinkSubList => "XLinkSubList",
        }
    }

    fn of(type_name: &str) -> Option<Self> {
        Some(match type_name {
            "App::PropertyLink"
            | "App::PropertyLinkChild"
            | "App::PropertyLinkGlobal"
            | "App::PropertyLinkHidden"
            | "App::PropertyPlacementLink" => Self::Link,
            "App::PropertyLinkList"
            | "App::PropertyLinkListChild"
            | "App::PropertyLinkListGlobal"
            | "App::PropertyLinkListHidden" => Self::LinkList,
            "App::PropertyLinkSub"
            | "App::PropertyLinkSubChild"
            | "App::PropertyLinkSubGlobal"
            | "App::PropertyLinkSubHidden" => Self::LinkSub,
            "App::PropertyLinkSubList"
            | "App::PropertyLinkSubListChild"
            | "App::PropertyLinkSubListGlobal"
            | "App::PropertyLinkSubListHidden" => Self::LinkSubList,
            "App::PropertyXLink" | "App::PropertyXLinkSub" | "App::PropertyXLinkSubHidden" => {
                Self::XLink
            }
            "App::PropertyXLinkSubList" | "App::PropertyXLinkList" => Self::XLinkSubList,
            _ => return None,
        })
    }
}

pub(crate) struct PropertyType {
    pub(crate) family: PropertyFamily,
    /// The one element that holds the value, where a value has such a form.
    pub(crate) root: Option<&'static str>,
    pub(crate) link: Option<LinkForm>,
    pub(crate) value: StoredKind,
}

pub(crate) fn is_vector_type(type_name: &str) -> bool {
    property_type(type_name).is_some_and(|spec| spec.root == Some(VECTOR_TAG))
}

pub(crate) fn property_type(type_name: &str) -> Option<PropertyType> {
    use PropertyFamily as Family;
    use StoredKind as Value;
    if let Some(link) = LinkForm::of(type_name) {
        return Some(PropertyType {
            family: Family::Link,
            root: Some(link.root()),
            link: Some(link),
            value: Value::Other,
        });
    }
    let (family, root, value) = match type_name {
        "App::PropertyBool" => (Family::Scalar, BOOL_TAG, Value::Boolean),
        "App::PropertyInteger" | "App::PropertyIntegerConstraint" | "App::PropertyPercent" => {
            (Family::Scalar, INTEGER_TAG, Value::Integer)
        }
        "App::PropertyFloat" | "App::PropertyFloatConstraint" => {
            (Family::Scalar, FLOAT_TAG, Value::Number)
        }
        "App::PropertyPrecision" => (Family::Unknown, FLOAT_TAG, Value::Number),
        "App::PropertyEnumeration" => (Family::Enumeration, INTEGER_TAG, Value::Enumeration),
        "App::PropertyAcceleration"
        | "App::PropertyAngle"
        | "App::PropertyArea"
        | "App::PropertyDistance"
        | "App::PropertyForce"
        | "App::PropertyLength"
        | "App::PropertyPressure"
        | "App::PropertyQuantity"
        | "App::PropertyQuantityConstraint"
        | "App::PropertySpeed"
        | "App::PropertyVolume" => (
            Family::Quantity,
            FLOAT_TAG,
            Value::Quantity(type_name.strip_prefix("App::Property").and_then(dimension)),
        ),
        "App::PropertyAmountOfSubstance"
        | "App::PropertyCompressiveStrength"
        | "App::PropertyCurrentDensity"
        | "App::PropertyDensity"
        | "App::PropertyDissipationRate"
        | "App::PropertyDynamicViscosity"
        | "App::PropertyElectricCharge"
        | "App::PropertyElectricCurrent"
        | "App::PropertyElectricPotential"
        | "App::PropertyElectricalCapacitance"
        | "App::PropertyElectricalConductance"
        | "App::PropertyElectricalConductivity"
        | "App::PropertyElectricalInductance"
        | "App::PropertyElectricalResistance"
        | "App::PropertyElectromagneticPotential"
        | "App::PropertyFrequency"
        | "App::PropertyHeatFlux"
        | "App::PropertyInverseArea"
        | "App::PropertyInverseLength"
        | "App::PropertyInverseVolume"
        | "App::PropertyKinematicViscosity"
        | "App::PropertyLuminousIntensity"
        | "App::PropertyMagneticFieldStrength"
        | "App::PropertyMagneticFlux"
        | "App::PropertyMagneticFluxDensity"
        | "App::PropertyMagnetization"
        | "App::PropertyMass"
        | "App::PropertyMoment"
        | "App::PropertyPower"
        | "App::PropertyShearModulus"
        | "App::PropertySpecificEnergy"
        | "App::PropertySpecificHeat"
        | "App::PropertyStiffness"
        | "App::PropertyStiffnessDensity"
        | "App::PropertyStress"
        | "App::PropertySurfaceChargeDensity"
        | "App::PropertyTemperature"
        | "App::PropertyThermalConductivity"
        | "App::PropertyThermalExpansionCoefficient"
        | "App::PropertyThermalTransferCoefficient"
        | "App::PropertyTime"
        | "App::PropertyUltimateTensileStrength"
        | "App::PropertyVacuumPermittivity"
        | "App::PropertyVelocity"
        | "App::PropertyVolumeChargeDensity"
        | "App::PropertyVolumeFlowRate"
        | "App::PropertyVolumetricThermalExpansionCoefficient"
        | "App::PropertyWork"
        | "App::PropertyYieldStrength"
        | "App::PropertyYoungsModulus" => (
            Family::Unknown,
            FLOAT_TAG,
            Value::Quantity(type_name.strip_prefix("App::Property").and_then(dimension)),
        ),
        "App::PropertyString" => (Family::String, STRING_TAG, Value::Text),
        "App::PropertyPath" => (Family::String, "Path", Value::Text),
        "App::PropertyUUID" => (Family::String, "Uuid", Value::Text),
        "App::PropertyFont" => (Family::Unknown, STRING_TAG, Value::Text),
        "App::PropertyPersistentObject" => (Family::Unknown, STRING_TAG, Value::PersistentObject),
        "App::PropertyFile" => (Family::File, STRING_TAG, Value::Text),
        "App::PropertyFileIncluded" => (Family::File, FILE_INCLUDED_TAG, Value::FileIncluded),
        "App::PropertyVector" => (Family::Vector, VECTOR_TAG, Value::Vector),
        "App::PropertyVectorDistance" | "App::PropertyPosition" | "App::PropertyDirection" => {
            (Family::Unknown, VECTOR_TAG, Value::Vector)
        }
        "App::PropertyVectorList" => (Family::Vector, VECTOR_LIST_TAG, Value::SideList),
        "App::PropertyMatrix" => (Family::Matrix, "PropertyMatrix", Value::Matrix),
        "App::PropertyPlacement" => (Family::Placement, PLACEMENT_TAG, Value::Placement),
        "App::PropertyPlacementList" => (Family::Placement, PLACEMENT_LIST_TAG, Value::SideList),
        "App::PropertyRotation" => (Family::Unknown, "PropertyRotation", Value::Rotation),
        "App::PropertyBoolList" => (Family::List, BOOL_LIST_TAG, Value::BoolList),
        "App::PropertyFloatList" => (Family::List, FLOAT_LIST_TAG, Value::SideList),
        "App::PropertyIntegerList" => (Family::List, INTEGER_LIST_TAG, Value::IntegerList),
        "App::PropertyIntegerSet" => (Family::List, INTEGER_SET_TAG, Value::IntegerSet),
        "App::PropertyStringList" => (Family::List, STRING_LIST_TAG, Value::StringList),
        "App::PropertyMap" => (Family::Map, MAP_TAG, Value::Map),
        "App::PropertyPythonObject" => (Family::PythonObject, PYTHON_TAG, Value::PythonObject),
        "App::PropertyColor" => (Family::Unknown, "PropertyColor", Value::Color),
        "App::PropertyColorList" => (Family::Unknown, COLOR_LIST_TAG, Value::SideList),
        "App::PropertyMaterial" | "Materials::PropertyMaterial" => {
            (Family::Unknown, MATERIAL_TAG, Value::Material)
        }
        "App::PropertyMaterialList" => (Family::Unknown, MATERIAL_LIST_TAG, Value::MaterialList),
        "Part::PropertyGeometryList" => (Family::Geometry, GEOMETRY_LIST_TAG, Value::Other),
        "Mesh::PropertyMeshKernel" => (Family::Geometry, "Mesh", Value::Other),
        "Points::PropertyPointKernel" => (Family::Geometry, POINTS_TAG, Value::Other),
        "Part::PropertyTopoShapeList" => (Family::List, "ShapeList", Value::Other),
        "Sketcher::PropertyConstraintList" => (Family::List, CONSTRAINT_LIST_TAG, Value::Other),
        "Part::PropertyFilletEdges" => (Family::Unknown, "FilletEdges", Value::Other),
        "TechDraw::PropertyCenterLineList" => (Family::List, "CenterLineList", Value::Other),
        "TechDraw::PropertyCosmeticEdgeList" => (Family::List, "CosmeticEdgeList", Value::Other),
        "TechDraw::PropertyCosmeticVertexList" => {
            (Family::List, "CosmeticVertexList", Value::Other)
        }
        "TechDraw::PropertyGeomFormatList" => (Family::List, "GeomFormatList", Value::Other),
        "App::PropertyExpressionEngine" => {
            (Family::Expression, EXPRESSION_ENGINE_TAG, Value::Other)
        }
        _ => {
            let family = match type_name {
                "App::PropertyExpression" => Family::Expression,
                "Part::PropertyPartShape" => Family::Geometry,
                "Path::PropertyPath" => Family::String,
                "Part::PropertyShapeHistory" | "Part::PropertyShapeCache" => Family::Unknown,
                _ => return None,
            };
            return Some(PropertyType {
                family,
                root: None,
                link: None,
                value: Value::Other,
            });
        }
    };
    Some(PropertyType {
        family,
        root: Some(root),
        link: None,
        value,
    })
}

pub(crate) fn property_family(type_name: &str) -> PropertyFamily {
    property_type(type_name).map_or(PropertyFamily::Unknown, |known| known.family)
}

pub(crate) fn link_form(type_name: &str) -> Option<LinkForm> {
    property_type(type_name)?.link
}

pub(crate) fn is_xlink_type(type_name: &str) -> bool {
    matches!(
        link_form(type_name),
        Some(LinkForm::XLink | LinkForm::XLinkSubList)
    )
}

/// Whether the value of a property of the type is one link to subelements.
pub(crate) fn is_single_sub_link(type_name: &str) -> bool {
    matches!(link_form(type_name), Some(LinkForm::LinkSub))
        || matches!(
            type_name,
            "App::PropertyXLinkSub" | "App::PropertyXLinkSubHidden"
        )
}
