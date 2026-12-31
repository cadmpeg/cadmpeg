// SPDX-License-Identifier: Apache-2.0
//! The property types of `FreeCAD` that the reader knows.

use crate::native::PropertyFamily;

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
            Self::Link => "Link",
            Self::LinkList => "LinkList",
            Self::LinkSub => "LinkSub",
            Self::LinkSubList => "LinkSubList",
            Self::XLink => "XLink",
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
}

pub(crate) fn is_vector_type(type_name: &str) -> bool {
    property_type(type_name).is_some_and(|spec| spec.root == Some("PropertyVector"))
}

pub(crate) fn property_type(type_name: &str) -> Option<PropertyType> {
    use PropertyFamily as Family;
    if let Some(link) = LinkForm::of(type_name) {
        return Some(PropertyType {
            family: Family::Link,
            root: Some(link.root()),
            link: Some(link),
        });
    }
    let (family, root) = match type_name {
        "App::PropertyBool" => (Family::Scalar, BOOL_TAG),
        "App::PropertyInteger" | "App::PropertyIntegerConstraint" | "App::PropertyPercent" => {
            (Family::Scalar, INTEGER_TAG)
        }
        "App::PropertyFloat" | "App::PropertyFloatConstraint" => (Family::Scalar, FLOAT_TAG),
        "App::PropertyEnumeration" => (Family::Enumeration, INTEGER_TAG),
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
        | "App::PropertyVolume" => (Family::Quantity, FLOAT_TAG),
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
        | "App::PropertyPrecision"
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
        | "App::PropertyYoungsModulus" => (Family::Unknown, FLOAT_TAG),
        "App::PropertyString" => (Family::String, STRING_TAG),
        "App::PropertyPath" => (Family::String, "Path"),
        "App::PropertyUUID" => (Family::String, "Uuid"),
        "App::PropertyFont" | "App::PropertyPersistentObject" => (Family::Unknown, STRING_TAG),
        "App::PropertyFile" => (Family::File, STRING_TAG),
        "App::PropertyFileIncluded" => (Family::File, "FileIncluded"),
        "App::PropertyVector" => (Family::Vector, VECTOR_TAG),
        "App::PropertyVectorDistance" | "App::PropertyPosition" | "App::PropertyDirection" => {
            (Family::Unknown, VECTOR_TAG)
        }
        "App::PropertyVectorList" => (Family::Vector, VECTOR_LIST_TAG),
        "App::PropertyMatrix" => (Family::Matrix, "PropertyMatrix"),
        "App::PropertyPlacement" => (Family::Placement, PLACEMENT_TAG),
        "App::PropertyPlacementList" => (Family::Placement, PLACEMENT_LIST_TAG),
        "App::PropertyRotation" => (Family::Unknown, "PropertyRotation"),
        "App::PropertyBoolList" => (Family::List, "BoolList"),
        "App::PropertyFloatList" => (Family::List, FLOAT_LIST_TAG),
        "App::PropertyIntegerList" => (Family::List, "IntegerList"),
        "App::PropertyIntegerSet" => (Family::List, "IntegerSet"),
        "App::PropertyStringList" => (Family::List, "StringList"),
        "App::PropertyMap" => (Family::Map, "Map"),
        "App::PropertyPythonObject" => (Family::PythonObject, "Python"),
        "App::PropertyColor" => (Family::Unknown, "PropertyColor"),
        "App::PropertyColorList" => (Family::Unknown, "ColorList"),
        "App::PropertyMaterial" | "Materials::PropertyMaterial" => {
            (Family::Unknown, "PropertyMaterial")
        }
        "App::PropertyMaterialList" => (Family::Unknown, "MaterialList"),
        "Part::PropertyGeometryList" => (Family::Geometry, GEOMETRY_LIST_TAG),
        "Mesh::PropertyMeshKernel" => (Family::Geometry, "Mesh"),
        "Points::PropertyPointKernel" => (Family::Geometry, POINTS_TAG),
        "Part::PropertyTopoShapeList" => (Family::List, "ShapeList"),
        "Sketcher::PropertyConstraintList" => (Family::List, CONSTRAINT_LIST_TAG),
        "Part::PropertyFilletEdges" => (Family::Unknown, "FilletEdges"),
        _ => {
            let family = match type_name {
                "App::PropertyExpression" | "App::PropertyExpressionEngine" => Family::Expression,
                "Part::PropertyPartShape" => Family::Geometry,
                "TechDraw::PropertyCenterLineList"
                | "TechDraw::PropertyCosmeticEdgeList"
                | "TechDraw::PropertyCosmeticVertexList"
                | "TechDraw::PropertyGeomFormatList" => Family::List,
                "Path::PropertyPath" => Family::String,
                "Part::PropertyShapeHistory" | "Part::PropertyShapeCache" => Family::Unknown,
                _ => return None,
            };
            return Some(PropertyType {
                family,
                root: None,
                link: None,
            });
        }
    };
    Some(PropertyType {
        family,
        root: Some(root),
        link: None,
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
