// SPDX-License-Identifier: Apache-2.0
//! The property types of `FreeCAD` that the reader knows.

use crate::native::PropertyFamily;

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
        "App::PropertyBool" => (Family::Scalar, "Bool"),
        "App::PropertyInteger" | "App::PropertyIntegerConstraint" | "App::PropertyPercent" => {
            (Family::Scalar, "Integer")
        }
        "App::PropertyFloat" | "App::PropertyFloatConstraint" => (Family::Scalar, "Float"),
        "App::PropertyEnumeration" => (Family::Enumeration, "Integer"),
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
        | "App::PropertyVolume" => (Family::Quantity, "Float"),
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
        | "App::PropertyYoungsModulus" => (Family::Unknown, "Float"),
        "App::PropertyString" => (Family::String, "String"),
        "App::PropertyPath" => (Family::String, "Path"),
        "App::PropertyUUID" => (Family::String, "Uuid"),
        "App::PropertyFont" | "App::PropertyPersistentObject" => (Family::Unknown, "String"),
        "App::PropertyFile" => (Family::File, "String"),
        "App::PropertyFileIncluded" => (Family::File, "FileIncluded"),
        "App::PropertyVector" => (Family::Vector, "PropertyVector"),
        "App::PropertyVectorDistance" | "App::PropertyPosition" | "App::PropertyDirection" => {
            (Family::Unknown, "PropertyVector")
        }
        "App::PropertyVectorList" => (Family::Vector, "VectorList"),
        "App::PropertyMatrix" => (Family::Matrix, "PropertyMatrix"),
        "App::PropertyPlacement" => (Family::Placement, "PropertyPlacement"),
        "App::PropertyPlacementList" => (Family::Placement, "PlacementList"),
        "App::PropertyRotation" => (Family::Unknown, "PropertyRotation"),
        "App::PropertyBoolList" => (Family::List, "BoolList"),
        "App::PropertyFloatList" => (Family::List, "FloatList"),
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
        "Part::PropertyGeometryList" => (Family::Geometry, "GeometryList"),
        "Mesh::PropertyMeshKernel" => (Family::Geometry, "Mesh"),
        "Points::PropertyPointKernel" => (Family::Geometry, "Points"),
        "Part::PropertyTopoShapeList" => (Family::List, "ShapeList"),
        "Sketcher::PropertyConstraintList" => (Family::List, "ConstraintList"),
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
