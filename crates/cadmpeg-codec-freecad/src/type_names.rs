// SPDX-License-Identifier: Apache-2.0
//! What the type name of an object or a property says about it.

pub(crate) fn is_primitive(kind: &str) -> bool {
    matches!(
        kind,
        "Part::Box"
            | "Part::Cylinder"
            | "Part::Cone"
            | "Part::Sphere"
            | "Part::Ellipsoid"
            | "Part::Torus"
            | "Part::Prism"
            | "Part::Wedge"
            | "PartDesign::Box"
            | "PartDesign::AdditiveBox"
            | "PartDesign::SubtractiveBox"
            | "PartDesign::Cylinder"
            | "PartDesign::AdditiveCylinder"
            | "PartDesign::SubtractiveCylinder"
            | "PartDesign::Cone"
            | "PartDesign::AdditiveCone"
            | "PartDesign::SubtractiveCone"
            | "PartDesign::Sphere"
            | "PartDesign::AdditiveSphere"
            | "PartDesign::SubtractiveSphere"
            | "PartDesign::Ellipsoid"
            | "PartDesign::AdditiveEllipsoid"
            | "PartDesign::SubtractiveEllipsoid"
            | "PartDesign::Torus"
            | "PartDesign::AdditiveTorus"
            | "PartDesign::SubtractiveTorus"
            | "PartDesign::Prism"
            | "PartDesign::AdditivePrism"
            | "PartDesign::SubtractivePrism"
            | "PartDesign::Wedge"
            | "PartDesign::AdditiveWedge"
            | "PartDesign::SubtractiveWedge"
    )
}

pub(crate) fn is_link_property_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "App::PropertyLink"
            | "App::PropertyLinkChild"
            | "App::PropertyLinkGlobal"
            | "App::PropertyLinkHidden"
            | "App::PropertyLinkList"
            | "App::PropertyLinkListChild"
            | "App::PropertyLinkListGlobal"
            | "App::PropertyLinkListHidden"
            | "App::PropertyLinkSub"
            | "App::PropertyLinkSubChild"
            | "App::PropertyLinkSubGlobal"
            | "App::PropertyLinkSubHidden"
            | "App::PropertyLinkSubList"
            | "App::PropertyLinkSubListChild"
            | "App::PropertyLinkSubListGlobal"
            | "App::PropertyLinkSubListHidden"
            | "App::PropertyXLink"
            | "App::PropertyXLinkList"
            | "App::PropertyXLinkSub"
            | "App::PropertyXLinkSubHidden"
            | "App::PropertyXLinkSubList"
    )
}

pub(crate) fn is_datum_object(kind: &str) -> bool {
    is_datum(kind)
}

pub(crate) fn is_datum(kind: &str) -> bool {
    matches!(
        kind,
        "PartDesign::Plane"
            | "PartDesign::Line"
            | "PartDesign::Point"
            | "PartDesign::CoordinateSystem"
    )
}
