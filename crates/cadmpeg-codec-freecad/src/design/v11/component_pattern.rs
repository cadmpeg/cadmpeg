// SPDX-License-Identifier: Apache-2.0
//! The `ComponentPattern` of each `Draft` array whose numbers give the
//! placement of its copies (§6.7). The first copy, which no feature creates,
//! is the seed, and the other copies are the instances. The feature names the
//! definition of the array as its component, so the layout is in the frame of
//! the copies.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    kinds, AnyConstruction, AxisValue, Construction, ConstructionInput, InputReference, InputRole,
    Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::assembly::{ComponentInstance, ComponentPattern};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, CompositeStage, InstanceOrientation, LinearLayout, LinearRun, PatternLayout,
    PatternRun, RunSides, Spacing,
};
use cadmpeg_ir::design::selection::{Anchor, Members, PickTarget, Picked, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{Identity, OccurrenceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use super::super::component_parameters;
use super::super::stored::StoredParameter;
use super::super::{feature_id, parameter_id, ParameterPlace};
use super::operations::{dimension, linear_layout, Parameters};
use super::{joints, Source};
use crate::loss::FreecadLossCode;
use crate::native::{ObjectRecord, PropertyRecord};
use crate::product::array_layout::{CopyLayout, CopyPattern, CopyRun};

const AXES: [&str; 3] = ["x", "y", "z"];

pub(super) fn parameters(
    patterns: &[CopyPattern],
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    reads: &[StoredParameter],
    existing_minted: &[StoredParameter],
    source: &Source<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<StoredParameter>, CodecError> {
    let mut parameters = Vec::new();
    if patterns.is_empty() {
        return Ok(parameters);
    }
    let mut existing = HashSet::new();
    let mut existing_owned = HashSet::new();
    for parameter in reads.iter().chain(existing_minted) {
        existing.insert(parameter.id.clone());
        if let Some(owner) = parameter.owner.as_ref() {
            existing_owned.insert((owner.clone(), parameter.name.clone()));
        }
    }
    let by_id = objects
        .iter()
        .map(|object| (object.id().as_str(), object))
        .collect::<HashMap<_, _>>();
    let mut targets = HashSet::new();
    for pattern in patterns {
        targets.insert(pattern.object.as_str());
        let (Some(&object), Some(engine)) = (
            by_id.get(pattern.object.as_str()),
            source.property(&pattern.object, "ExpressionEngine"),
        ) else {
            continue;
        };
        let owner = feature_id(object)?;
        for binding in engine.bindings() {
            let Some(expression) = binding.expression else {
                continue;
            };
            let path = binding.path;
            let (name, component) = path
                .split_once('.')
                .map_or((path, None), |(name, component)| (name, Some(component)));
            let Some(property) = source
                .property(&pattern.object, name)
                .filter(|_| pattern.layout.reads(name))
            else {
                continue;
            };
            let two = component.map(|component| [name, component]);
            let one = [name];
            let component_path = two.as_ref().map_or(&one[..], |pair| &pair[..]);
            let Some(read) =
                component_parameters::component(&[property], component_path, false, false, true)
            else {
                losses.push(FreecadLossCode::FeatureOperandNotTransferred.note(format!(
                    "array {} binds {path}, which is no one number; the pattern states its stored value",
                    pattern.object
                )));
                continue;
            };
            let value = read.value;
            let id = parameter_id(object, ParameterPlace::Property(path))?;
            if !existing.insert(id.clone())
                || !existing_owned.insert((owner.clone(), path.to_owned()))
            {
                continue;
            }
            let position = u32::try_from(property.order)
                .map_err(|_| CodecError::malformed("FreeCAD parameter ordinal overflow"))?;
            parameters.push(StoredParameter {
                id,
                owner: Some(owner.clone()),
                position,
                name: path.to_owned(),
                expression: expression.to_owned(),
                value: Some(value),
                properties: BTreeMap::from([(
                    cadmpeg_core::nonblank_literal!("expression_native_ref"),
                    engine.id.clone(),
                )]),
                native_ref: Some(property.id.clone()),
            });
        }
    }
    component_parameters::append_referenced(
        &mut parameters,
        &mut existing,
        &mut existing_owned,
        objects,
        properties,
        reads,
        &targets,
    )?;
    Ok(parameters)
}

impl CopyLayout {
    fn reads(&self, name: &str) -> bool {
        match self {
            Self::Ortho(_) => ["Number", "Interval"].iter().any(|stem| {
                name.strip_prefix(stem)
                    .is_some_and(|end| matches!(end, "X" | "Y" | "Z"))
            }),
            Self::Polar { .. } => matches!(name, "NumberPolar" | "Angle" | "Axis" | "Center"),
            Self::Path { .. } => matches!(name, "Count"),
        }
    }
}

pub(super) fn project(
    ir: &CadIr,
    patterns: &[CopyPattern],
    features: &mut [Feature],
    parameters: &Parameters<'_>,
    spanned: &BTreeSet<&str>,
    losses: &mut Vec<LossNote>,
) {
    if patterns.is_empty() {
        return;
    }
    let definitions = ir
        .model
        .product_definitions
        .iter()
        .filter_map(|definition| Some((definition.native_ref.as_ref()?.as_str(), definition)))
        .collect::<HashMap<_, _>>();
    let patterns = patterns
        .iter()
        .map(|pattern| (pattern.object.as_str(), pattern))
        .collect::<HashMap<_, _>>();
    for feature in features {
        let FeatureOperation::PlaceSet(set) = &feature.definition.operation else {
            continue;
        };
        let Some((object, pattern)) = feature
            .native_ref
            .as_ref()
            .map(Identity::as_str)
            .and_then(|object| Some((object, *patterns.get(object)?)))
        else {
            continue;
        };
        let Some(&definition) = definitions.get(object) else {
            continue;
        };
        let mut stating = Stating {
            feature: &feature.id,
            parameters,
            followed: BTreeSet::new(),
        };
        let Some(operation) = operation(pattern, definition, set.occurrences.len(), &mut stating)
        else {
            continue;
        };
        for (_, name) in parameters
            .keys()
            .filter(|(owner, name)| **owner == feature.id && !stating.followed.contains(*name))
        {
            losses.push(
                FreecadLossCode::FeatureOperandNotTransferred.note(format!(
                    "array {object} states {name} by its stored value; the pattern does not follow its expression"
                )),
            );
        }
        feature.definition.operation = operation;
        feature.component = (spanned.len() > 1 && spanned.contains(definition.id.as_str()))
            .then(|| definition.id.clone());
    }
}

fn operation(
    pattern: &CopyPattern,
    definition: &ProductDefinition,
    copies: usize,
    stating: &mut Stating<'_>,
) -> Option<FeatureOperation> {
    let placed = definition.occurrences.iter().collect::<BTreeSet<_>>();
    let mut instances = Vec::new();
    let mut seed = None;
    for position in 0..copies {
        let copy = OccurrenceId::mint(crate::native::model_id(
            "occurrence",
            &pattern.object,
            position.to_string(),
        ))
        .ok()
        .filter(|copy| placed.contains(copy))?;
        if position == 0 {
            seed = Some(copy);
        } else {
            instances.push(ComponentInstance {
                occurrences: vec![copy],
                ..ComponentInstance::new(InstanceIndex(pattern.layout.index(position)?))
            });
        }
    }
    let seed = joints::pick(vec![seed?], String::new());
    Some(FeatureOperation::ComponentPattern(Box::new(
        ComponentPattern {
            instances,
            ..ComponentPattern::new(
                Selection::new(
                    Anchor::Current,
                    Picks::Named(Members::new(vec![seed]).ok()?),
                ),
                stating.layout(&pattern.layout)?,
            )
        },
    )))
}

struct Stating<'a> {
    feature: &'a FeatureId,
    parameters: &'a Parameters<'a>,
    followed: BTreeSet<String>,
}

impl Stating<'_> {
    fn dimension<T>(&mut self, name: &str, value: T, number: f64) -> Dimension<T> {
        let stated = dimension(self.feature, self.parameters, name, value, number);
        if !matches!(stated, Dimension::Literal(_)) {
            self.followed.insert(name.to_owned());
        }
        stated
    }

    fn layout(&mut self, layout: &CopyLayout) -> Option<PatternLayout> {
        let runs = match layout {
            CopyLayout::Ortho(runs) => runs,
            CopyLayout::Path {
                path_object,
                count,
                span,
                ..
            } => {
                let path_sketch = SketchId::mint(format!(
                    "fcstd:design:sketch#{}",
                    crate::native::id_key(path_object)
                ))
                .ok()?;
                let span = Length::new(*span)?;
                return Some(PatternLayout::Path {
                    path: Selection::new(
                        Anchor::Current,
                        Picks::Named(
                            Members::new(vec![Picked::new(PickTarget::Sketch(path_sketch))])
                                .ok()?,
                        ),
                    ),
                    run: PatternRun::new(
                        Spacing::Span {
                            count: Some(self.dimension("Count", *count, f64::from(*count))),
                            span: Some(Dimension::Literal(span)),
                        },
                        Some(RunSides::One),
                    ),
                    orientation: Some(InstanceOrientation::Fixed),
                });
            }
            CopyLayout::Polar {
                count,
                degrees,
                axis,
                center,
            } => {
                let angle = Angle::new(degrees.to_radians())?;
                return Some(PatternLayout::Circular(CircularLayout {
                    orientation: Some(InstanceOrientation::Follow),
                    ..CircularLayout::new(
                        self.axis(*axis, *center)?,
                        PatternRun::new(
                            Spacing::Span {
                                count: Some(self.dimension(
                                    "NumberPolar",
                                    *count,
                                    f64::from(*count),
                                )),
                                span: Some(self.dimension("Angle", angle, angle.get())),
                            },
                            Some(RunSides::One),
                        ),
                    )
                }));
            }
        };
        Some(match runs.as_slice() {
            [] => return None,
            [first] => PatternLayout::Linear(self.linear(first, None)?),
            [first, second] => PatternLayout::Linear(self.linear(first, Some(second))?),
            [first, second, rest @ ..] => {
                let mut stages = vec![CompositeStage::Linear(self.linear(first, Some(second))?)];
                for run in rest {
                    stages.push(CompositeStage::Linear(self.linear(run, None)?));
                }
                PatternLayout::Composite(stages)
            }
        })
    }

    fn linear(&mut self, first: &CopyRun, second: Option<&CopyRun>) -> Option<LinearLayout> {
        let first = self.linear_run(first)?;
        let second = match second {
            Some(second) => Some(self.linear_run(second)?),
            None => None,
        };
        Some(linear_layout(first, second))
    }

    fn linear_run(&mut self, read: &CopyRun) -> Option<LinearRun> {
        let interval = read.interval;
        let components = [interval.x, interval.y, interval.z];
        let mut along = AXES
            .iter()
            .zip(components)
            .filter(|(_, component)| *component != 0.0);
        let pitch = match (along.next(), along.next()) {
            (Some((axis, component)), None) => {
                let pitch = component.abs();
                let name = format!("Interval{}.{axis}", read.name);
                self.dimension(&name, Length::new(pitch)?, pitch)
            }
            _ => Dimension::Literal(Length::new(interval.norm())?),
        };
        Some(LinearRun {
            direction: Construction::new(Vec::new(), Some(UnitVector3::normalized(interval)?)),
            run: PatternRun::new(
                Spacing::Pitch {
                    count: Some(self.dimension(
                        &format!("Number{}", read.name),
                        read.count,
                        f64::from(read.count),
                    )),
                    pitch: Some(pitch),
                },
                Some(RunSides::One),
            ),
        })
    }

    fn axis(&mut self, axis: Vector3, center: Vector3) -> Option<Construction<kinds::Axis>> {
        let origin = FinitePoint3::new(Point3::new(center.x, center.y, center.z))?;
        let followed = self.followed.len();
        let mut lengths = Vec::new();
        let mut reals = Vec::new();
        for (name, (at, along)) in
            AXES.iter()
                .zip([(center.x, axis.x), (center.y, axis.y), (center.z, axis.z)])
        {
            lengths.push(self.dimension(&format!("Center.{name}"), Length::new(at)?, at));
            reals.push(self.dimension(&format!("Axis.{name}"), FiniteReal::new(along)?, along));
        }
        let [x, y, z] = <[_; 3]>::try_from(lengths).ok()?;
        let position = ScalarDimension::Position { x, y, z };
        let [x, y, z] = <[_; 3]>::try_from(reals).ok()?;
        let components = ScalarDimension::Components { x, y, z };
        let input = |relation, reference, value| ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation,
            }),
            reference,
            value,
            ..ConstructionInput::new()
        };
        let inputs = if self.followed.len() == followed {
            Vec::new()
        } else {
            let coordinates = input(Relation::Coordinates, None, Some(position));
            let point = Construction::new(vec![coordinates], Some(origin));
            let point = InputReference::Built(Box::new(AnyConstruction::Point(point)));
            vec![
                input(Relation::Coincident, Some(point), None),
                input(Relation::Coordinates, None, Some(components)),
            ]
        };
        let direction = UnitVector3::normalized(axis)?;
        Some(Construction::new(
            inputs,
            Some(AxisValue { origin, direction }),
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use cadmpeg_ir::math::Vector3;

    use crate::native::{ObjectRecord, PropertyBody, PropertyRecord, ValueRecord};
    use crate::product::array_layout::{CopyLayout, CopyPattern, CopyRun};

    use super::super::Source;
    use super::{feature_id, parameters, StoredParameter};
    use cadmpeg_ir::design::ids::ParameterId;

    fn prop(
        owner: &str,
        name: &str,
        type_name: &str,
        order: usize,
        values: Vec<ValueRecord>,
    ) -> PropertyRecord {
        PropertyRecord {
            id: format!("{owner}:{name}"),
            owner: owner.to_owned(),
            name: name.to_owned(),
            type_name: type_name.to_owned(),
            family: crate::native::PropertyFamily::Unknown,
            status: None,
            order,
            body: PropertyBody::Persisted {
                values,
                links: Vec::new(),
                side_entries: Vec::new(),
                dynamic: None,
            },
            xml: crate::native::RetainedXml::from_text("<Property/>".to_owned(), 0).unwrap(),
        }
    }

    fn val(tag: &str, attrs: &[(&str, &str)]) -> ValueRecord {
        ValueRecord {
            tag: tag.to_owned(),
            order: 0,
            attributes: attrs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            text: None,
            raw_xml: String::new(),
        }
    }

    fn object(name: &str) -> ObjectRecord {
        ObjectRecord {
            identity: crate::native::object_identity::ObjectIdentity::from_name(name.to_owned()),
            type_name: "Part::FeaturePython".to_owned(),
            persistent_id: None,
            view_type: None,
            attributes: BTreeMap::new(),
            dependencies: Vec::new(),
            dependency_allow_partial: None,
            order: 0,
            data: None,
        }
    }

    fn ortho_pattern(object: &str) -> CopyPattern {
        CopyPattern {
            object: object.to_owned(),
            layout: CopyLayout::Ortho(vec![
                CopyRun {
                    name: "X",
                    count: 2,
                    interval: Vector3::new(10.0, 0.0, 0.0),
                },
                CopyRun {
                    name: "Y",
                    count: 3,
                    interval: Vector3::new(0.0, 10.0, 0.0),
                },
            ]),
        }
    }

    #[test]
    fn parameter_positions_follow_property_order_not_expression_order() {
        let objects = [object("Arr")];
        let properties = [
            prop(
                "fcstd:native:object#Arr",
                "NumberX",
                "App::PropertyInteger",
                5,
                vec![val("Integer", &[("value", "2")])],
            ),
            prop(
                "fcstd:native:object#Arr",
                "NumberY",
                "App::PropertyInteger",
                8,
                vec![val("Integer", &[("value", "3")])],
            ),
            prop(
                "fcstd:native:object#Arr",
                "ExpressionEngine",
                "App::PropertyExpressionEngine",
                9,
                vec![
                    val("Expression", &[("path", "NumberY"), ("expression", "3")]),
                    val("Expression", &[("path", "NumberX"), ("expression", "2")]),
                ],
            ),
        ];
        let source = Source::of(
            &objects,
            &properties,
            crate::persistence::Vocabulary::Objects,
        );
        let mut losses = Vec::new();
        let params = parameters(
            &[ortho_pattern("fcstd:native:object#Arr")],
            &objects,
            &properties,
            &[],
            &[],
            &source,
            &mut losses,
        )
        .unwrap();
        let by_name: BTreeMap<_, _> = params
            .iter()
            .map(|p| (p.name.as_str(), p.position))
            .collect();
        assert_eq!(by_name.get("NumberX"), Some(&5));
        assert_eq!(by_name.get("NumberY"), Some(&8));
    }

    #[test]
    fn duplicate_value_elements_are_rejected_with_loss() {
        let objects = [object("Arr")];
        let properties = [
            prop(
                "fcstd:native:object#Arr",
                "NumberX",
                "App::PropertyInteger",
                1,
                vec![
                    val("Integer", &[("value", "2")]),
                    val("Integer", &[("value", "9")]),
                ],
            ),
            prop(
                "fcstd:native:object#Arr",
                "ExpressionEngine",
                "App::PropertyExpressionEngine",
                2,
                vec![val(
                    "Expression",
                    &[("path", "NumberX"), ("expression", "2")],
                )],
            ),
        ];
        let source = Source::of(
            &objects,
            &properties,
            crate::persistence::Vocabulary::Objects,
        );
        let mut losses = Vec::new();
        let params = parameters(
            &[ortho_pattern("fcstd:native:object#Arr")],
            &objects,
            &properties,
            &[],
            &[],
            &source,
            &mut losses,
        )
        .unwrap();
        assert!(
            params.is_empty(),
            "duplicate value elements must be rejected: {} params",
            params.len()
        );
        assert!(
            !losses.is_empty(),
            "expected loss for duplicate value elements"
        );
    }

    #[test]
    fn incoming_spreadsheet_reference_to_array_property_mints_parameter() {
        use crate::test_support::test_archive::archive;
        use crate::FcstdCodec;
        use cadmpeg_ir::{Codec, DecodeOptions};
        use std::io::Cursor;
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="Part::Box" name="Box"/>
 <Object type="Part::FeaturePython" name="Arr"/>
 <Object type="Spreadsheet::Sheet" name="Sheet"/>
</Objects>
<ObjectData Count="3">
 <Object name="Box"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
 </Properties></Object>
 <Object name="Arr"><Properties Count="9">
  <Property name="Proxy" type="App::PropertyPythonObject"><Python value="e30=" module="Draft" class="_Array"/></Property>
  <Property name="Base" type="App::PropertyLink"><Link value="Box"/></Property>
  <Property name="ArrayType" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="NumberX" type="App::PropertyInteger"><Integer value="2"/></Property>
  <Property name="NumberY" type="App::PropertyInteger"><Integer value="1"/></Property>
  <Property name="NumberZ" type="App::PropertyInteger"><Integer value="1"/></Property>
  <Property name="IntervalX" type="App::PropertyVectorDistance"><PropertyVector valueX="20" valueY="0" valueZ="0"/></Property>
  <Property name="IntervalY" type="App::PropertyVectorDistance"><PropertyVector valueX="0" valueY="20" valueZ="0"/></Property>
  <Property name="IntervalZ" type="App::PropertyVectorDistance"><PropertyVector valueX="0" valueY="0" valueZ="20"/></Property>
 </Properties></Object>
 <Object name="Sheet"><Properties Count="1">
  <Property name="cells" type="Spreadsheet::PropertySheet"><Cells Count="1">
   <Cell address="A1" content="=Arr.NumberX"/>
  </Cells></Property>
 </Properties></Object>
</ObjectData></Document>"#;
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("decode");
        assert!(
            decoded
                .ir()
                .design
                .parameters
                .iter()
                .any(|p| p.id.as_str().contains("Arr:NumberX")),
            "expected minted parameter for Arr.NumberX: {:?}",
            decoded
                .ir()
                .design
                .parameters
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn incoming_spreadsheet_reference_to_draft_array_mints_owned_parameter() {
        let mut sheet = object("Sheet");
        sheet.type_name = "Spreadsheet::Sheet".to_owned();
        let objects = [object("Arr"), sheet];
        let properties = [
            prop(
                "fcstd:native:object#Arr",
                "NumberX",
                "App::PropertyInteger",
                3,
                vec![val("Integer", &[("value", "2")])],
            ),
            prop(
                "fcstd:native:object#Arr",
                "IntervalX",
                "App::PropertyVectorDistance",
                4,
                vec![val(
                    "PropertyVector",
                    &[("valueX", "20"), ("valueY", "0"), ("valueZ", "0")],
                )],
            ),
        ];
        let reads = [
            StoredParameter {
                id: ParameterId::mint("fcstd:design:parameter#Sheet:cell:A1".to_owned()).unwrap(),
                owner: Some(feature_id(&objects[1]).unwrap()),
                position: 0,
                name: "A1".to_owned(),
                expression: "=Arr.NumberX".to_owned(),
                value: None,
                properties: BTreeMap::new(),
                native_ref: None,
            },
            StoredParameter {
                id: ParameterId::mint("fcstd:design:parameter#Sheet:cell:A2".to_owned()).unwrap(),
                owner: Some(feature_id(&objects[1]).unwrap()),
                position: 1,
                name: "A2".to_owned(),
                expression: "=Arr.IntervalX.x".to_owned(),
                value: None,
                properties: BTreeMap::new(),
                native_ref: None,
            },
        ];
        let source = Source::of(
            &objects,
            &properties,
            crate::persistence::Vocabulary::Objects,
        );
        let mut losses = Vec::new();
        let params = parameters(
            &[ortho_pattern("fcstd:native:object#Arr")],
            &objects,
            &properties,
            &reads,
            &[],
            &source,
            &mut losses,
        )
        .unwrap();
        let owner = feature_id(&objects[0]).unwrap();
        let by_name: BTreeMap<_, _> = params
            .iter()
            .map(|p| (p.name.as_str(), (p.owner.as_ref(), p.position)))
            .collect();
        assert_eq!(by_name.get("NumberX"), Some(&(Some(&owner), 3)));
        assert_eq!(by_name.get("IntervalX.x"), Some(&(Some(&owner), 4)));
    }
}
