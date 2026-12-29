<!-- SPDX-License-Identifier: CC-BY-4.0 -->

## Annex A. Record types stated by schema

Each type below is given by the JSON Schema of its wire form, generated from the reference implementation when this document was released and frozen with it; a change to it is a change of wire (§3.6). The declared order of a type below (§2.5, Order) is the order in which the reference implementation declares the fields and variants of its wire form. An object's `properties` and its `required` list, and a `oneOf`'s variants, are listed in that order. Each type's description states every condition a reader enforces on its values (§2.8). §5.6 states the evaluation of the analytic, NURBS, polyline, and placed carriers. A procedural definition is stated by its fields: this document states no evaluation for it beyond the solved carrier its record caches (D23).

### `Area`

```json
{
  "description": "A finite area in square millimetres.",
  "type": "number",
  "format": "double"
}
```

### `BlankText`

```json
{
  "description": "A text of white space only, the empty text included.",
  "type": "string",
  "pattern": "^[\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]*$"
}
```

### `BlendCrossSection`

```json
{
  "description": "Cross-section family of a procedural blend.",
  "oneOf": [
    {
      "description": "Constant-radius circular cross-section.",
      "type": "string",
      "const": "circular"
    },
    {
      "description": "Conic (non-circular quadric) cross-section.",
      "type": "string",
      "const": "conic"
    },
    {
      "description": "Free-form polynomial cross-section.",
      "type": "string",
      "const": "polynomial"
    }
  ]
}
```

### `BlendRadiusLaw`

```json
{
  "description": "Radius law for a procedural blend.",
  "oneOf": [
    {
      "description": "Constant blend radius along the whole spine.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "constant"
        },
        "signed_radius": {
          "description": "Signed radius, in document length units; sign selects the support offset side.",
          "$ref": "#/$defs/Length"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "signed_radius"
      ]
    },
    {
      "description": "Radius varying linearly from `start` to `end` along the spine.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "linear"
        },
        "start": {
          "description": "Signed radius at the spine start, in document length units.",
          "$ref": "#/$defs/Length"
        },
        "end": {
          "description": "Signed radius at the spine end, in document length units.",
          "$ref": "#/$defs/Length"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "start",
        "end"
      ]
    },
    {
      "description": "Radius varying along the spine per an explicit law curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "law"
        },
        "curve": {
          "description": "Curve whose parameterization gives the signed radius along the spine.",
          "$ref": "#/$defs/NurbsCurve"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "curve"
      ]
    }
  ]
}
```

### `BlendSupport`

```json
{
  "description": "One oriented support of a procedural blend.",
  "type": "object",
  "properties": {
    "surface": {
      "description": "The support surface.",
      "$ref": "#/$defs/SurfaceId"
    },
    "reversed": {
      "description": "Selects the opposite surface-normal side when true.",
      "type": "boolean"
    }
  },
  "additionalProperties": false,
  "required": [
    "surface",
    "reversed"
  ]
}
```

### `CacheContract_CacheFirstCurveForm`

```json
{
  "description": "The cache contract of a construction that has both a legacy and a\nrevision-gated layout: the tolerance is stated in exactly one of them.",
  "oneOf": [
    {
      "description": "The construction states its own solved-cache tolerance.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "legacy"
        },
        "cache": {
          "description": "Solved-cache fit contract.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "cache"
      ]
    },
    {
      "description": "Revision-gated layout, which states the tolerance in its cache form.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "revision"
        },
        "form": {
          "description": "Revision-gated form.",
          "$ref": "#/$defs/CacheFirstCurveForm"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "form"
      ]
    }
  ]
}
```

### `CacheContract_RevisionSurfaceForm_VariableFlags_Real`

```json
{
  "description": "The cache contract of a construction that has both a legacy and a\nrevision-gated layout: the tolerance is stated in exactly one of them.",
  "oneOf": [
    {
      "description": "The construction states its own solved-cache tolerance.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "legacy"
        },
        "cache": {
          "description": "Solved-cache fit contract.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "cache"
      ]
    },
    {
      "description": "Revision-gated layout, which states the tolerance in its cache form.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "revision"
        },
        "form": {
          "description": "Revision-gated form.",
          "$ref": "#/$defs/RevisionSurfaceForm_VariableFlags_Real"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "form"
      ]
    }
  ]
}
```

### `CacheContract_RollingBallConstruction`

```json
{
  "description": "The cache contract of a construction that has both a legacy and a\nrevision-gated layout: the tolerance is stated in exactly one of them.",
  "oneOf": [
    {
      "description": "The construction states its own solved-cache tolerance.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "legacy"
        },
        "cache": {
          "description": "Solved-cache fit contract.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "cache"
      ]
    },
    {
      "description": "Revision-gated layout, which states the tolerance in its cache form.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "revision"
        },
        "form": {
          "description": "Revision-gated form.",
          "$ref": "#/$defs/RollingBallConstruction"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "form"
      ]
    }
  ]
}
```

### `CacheContract_SweepRevisionForm`

```json
{
  "description": "The cache contract of a construction that has both a legacy and a\nrevision-gated layout: the tolerance is stated in exactly one of them.",
  "oneOf": [
    {
      "description": "The construction states its own solved-cache tolerance.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "legacy"
        },
        "cache": {
          "description": "Solved-cache fit contract.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "cache"
      ]
    },
    {
      "description": "Revision-gated layout, which states the tolerance in its cache form.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "revision"
        },
        "form": {
          "description": "Revision-gated form.",
          "$ref": "#/$defs/SweepRevisionForm"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "form"
      ]
    }
  ]
}
```

### `CacheFirstCurveForm`

```json
{
  "description": "Cache-first shared-context fields absent from the context-first layout.",
  "type": "object",
  "properties": {
    "revision": {
      "description": "Positive serializer-revision integer selecting the cache-first layout.",
      "$ref": "#/$defs/PositiveI64"
    },
    "cache": {
      "description": "Approximation-cache form selected by the shared context enum.",
      "$ref": "#/$defs/RevisionCacheForm_CacheFirstCurveParameterization"
    },
    "support_bounds": {
      "description": "Optional U/V bound fields following each ordered support surface.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": [
            "number",
            "null"
          ],
          "format": "double"
        },
        "minItems": 4,
        "maxItems": 4
      },
      "minItems": 2,
      "maxItems": 2
    },
    "solved_range": {
      "description": "Optional solved-curve interval endpoints; absent endpoints inherit the\nsolved NURBS domain.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "extension": {
      "description": "Native integer ASM extension following the discontinuity arrays.",
      "type": "integer",
      "format": "int64"
    }
  },
  "additionalProperties": false,
  "required": [
    "revision",
    "cache",
    "support_bounds",
    "solved_range",
    "extension"
  ]
}
```

### `CompositeCurveSegment`

```json
{
  "description": "One directed child use in a composite curve.",
  "type": "object",
  "properties": {
    "curve": {
      "description": "Referenced child curve carrier.",
      "$ref": "#/$defs/CurveId"
    },
    "same_sense": {
      "description": "Whether the child parameter direction is retained.",
      "type": "boolean"
    },
    "transition": {
      "description": "Continuity from this segment to the next, or to the first for the last segment.",
      "$ref": "#/$defs/CompositeCurveTransition"
    }
  },
  "additionalProperties": false,
  "required": [
    "curve",
    "same_sense",
    "transition"
  ]
}
```

### `CompositeCurveSegments`

```json
{
  "description": "Non-empty ordered child uses of a composite curve.",
  "type": "array",
  "items": {
    "$ref": "#/$defs/CompositeCurveSegment"
  }
}
```

### `CompositeCurveTransition`

```json
{
  "description": "STEP composite-curve transition continuity.",
  "oneOf": [
    {
      "description": "No positional continuity is asserted.",
      "type": "string",
      "const": "discontinuous"
    },
    {
      "description": "Positional continuity.",
      "type": "string",
      "const": "continuous"
    },
    {
      "description": "Positional and tangent continuity.",
      "type": "string",
      "const": "cont_same_gradient"
    },
    {
      "description": "Positional, tangent, and curvature continuity.",
      "type": "string",
      "const": "cont_same_gradient_same_curvature"
    }
  ]
}
```

### `CompoundLoftConstruction`

```json
{
  "description": "Complete native compound-loft construction graph.",
  "type": "object",
  "properties": {
    "scales": {
      "description": "Present scales, up to the five native slots.",
      "$ref": "#/$defs/CompoundLoftScales_5"
    },
    "flags": {
      "description": "Two flags before the tail kind.",
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "tail": {
      "description": "Kind-specific trailing graph.",
      "$ref": "#/$defs/CompoundLoftTail"
    }
  },
  "additionalProperties": false,
  "required": [
    "scales",
    "flags",
    "tail"
  ]
}
```

### `CompoundLoftDirection`

```json
{
  "description": "Direction carrier in the zero-kind compound-loft tail.",
  "oneOf": [
    {
      "description": "Inline direction vector. This form has no native selector.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "vector"
        },
        "value": {
          "description": "Stored direction.",
          "$ref": "#/$defs/Vector3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "value"
      ]
    },
    {
      "description": "BS3 direction curve and its nonzero native selector.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "curve"
        },
        "curve": {
          "description": "Stored curve.",
          "$ref": "#/$defs/CurveId"
        },
        "selector": {
          "description": "Exact nonzero native selector retained for byte-faithful export.",
          "type": "integer",
          "format": "int64",
          "not": {
            "const": 0
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "curve",
        "selector"
      ]
    }
  ]
}
```

### `CompoundLoftScale`

```json
{
  "description": "Complete `_readScaleClLoft` payload.",
  "type": "object",
  "properties": {
    "members": {
      "description": "Ordered scale members.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/CompoundLoftScaleMember"
      }
    },
    "path": {
      "description": "Scale path curve.",
      "$ref": "#/$defs/CurveId"
    },
    "auxiliaries": {
      "description": "Ordered BS3 auxiliary curves.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/CurveId"
      }
    },
    "tail": {
      "description": "Two native trailing integers.",
      "type": "array",
      "items": {
        "type": "integer",
        "format": "int64"
      },
      "minItems": 2,
      "maxItems": 2
    }
  },
  "additionalProperties": false,
  "required": [
    "members",
    "path",
    "auxiliaries",
    "tail"
  ]
}
```

### `CompoundLoftScaleMember`

```json
{
  "description": "One member of a compound-loft scale block.",
  "type": "object",
  "properties": {
    "type_code": {
      "description": "Native member integer.",
      "type": "integer",
      "format": "int64"
    },
    "curve": {
      "description": "Member curve.",
      "$ref": "#/$defs/CurveId"
    },
    "data": {
      "description": "Native loft constraint data.",
      "$ref": "#/$defs/LoftProfileData"
    }
  },
  "additionalProperties": false,
  "required": [
    "type_code",
    "curve",
    "data"
  ]
}
```

### `CompoundLoftScales_3`

```json
{
  "description": "A bounded list of compound-loft scales.",
  "type": "array",
  "items": {
    "$ref": "#/$defs/CompoundLoftScale"
  },
  "maxItems": 3
}
```

### `CompoundLoftScales_5`

```json
{
  "description": "A bounded list of compound-loft scales.",
  "type": "array",
  "items": {
    "$ref": "#/$defs/CompoundLoftScale"
  },
  "maxItems": 5
}
```

### `CompoundLoftTail`

```json
{
  "description": "Structurally selected tail of `cl_loft_spl_sur`.",
  "oneOf": [
    {
      "description": "Native kind `6` tail.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "six"
        },
        "flags": {
          "description": "Two leading flags.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "scale": {
          "description": "Required scale block.",
          "$ref": "#/$defs/CompoundLoftScale"
        },
        "selector": {
          "description": "Native integer following the scale.",
          "type": "integer",
          "format": "int64"
        },
        "direction": {
          "description": "Stored direction.",
          "$ref": "#/$defs/Vector3"
        },
        "parameter_range": {
          "description": "Native parameter interval.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "curve": {
          "description": "BS3 tail curve.",
          "$ref": "#/$defs/CurveId"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "flags",
        "scale",
        "selector",
        "direction",
        "parameter_range",
        "curve"
      ]
    },
    {
      "description": "Native kind `7` tail.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "seven"
        },
        "first_flag": {
          "description": "First flag.",
          "type": "boolean"
        },
        "first_scale": {
          "description": "First optional scale block.",
          "$ref": "#/$defs/CompoundLoftScale"
        },
        "second_flag": {
          "description": "Second flag.",
          "type": "boolean"
        },
        "second_scale": {
          "description": "Required second scale block.",
          "$ref": "#/$defs/CompoundLoftScale"
        },
        "selector": {
          "description": "Native selector integer.",
          "type": "integer",
          "format": "int64"
        },
        "direction": {
          "description": "Stored direction.",
          "$ref": "#/$defs/Vector3"
        },
        "trailing_flags": {
          "description": "Two trailing flags.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "first_flag",
        "second_flag",
        "second_scale",
        "selector",
        "direction",
        "trailing_flags"
      ]
    },
    {
      "description": "Native kind `0` tail.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "zero"
        },
        "flags": {
          "description": "Two leading flags.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "direction": {
          "description": "Vector or BS3 curve with its derived native selector.",
          "$ref": "#/$defs/CompoundLoftDirection"
        },
        "trailing_flags": {
          "description": "Two trailing flags.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "flags",
        "direction",
        "trailing_flags"
      ]
    }
  ]
}
```

### `CurveOffsetCoordinate`

```json
{
  "description": "A one-based coordinate of a curve-offset distance function.",
  "type": "integer",
  "format": "uint8",
  "minimum": 0,
  "maximum": 255
}
```

### `CurveOffsetDistanceLaw`

```json
{
  "description": "Variable signed distance law for a planar curve offset.",
  "oneOf": [
    {
      "description": "Linear interpolation between two distance controls.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "linear"
        },
        "basis": {
          "description": "Independent-variable interpretation.",
          "$ref": "#/$defs/CurveOffsetLawBasis"
        },
        "distances": {
          "description": "Ordered signed distances in document length units.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "control_range": {
          "description": "Ordered arc-length or neutral carrier-parameter controls.",
          "$ref": "#/$defs/IncreasingParameterInterval"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "basis",
        "distances",
        "control_range"
      ]
    },
    {
      "description": "One coordinate of another curve defines the signed distance.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "coordinate"
        },
        "function": {
          "description": "Curve carrying the distance function.",
          "$ref": "#/$defs/CurveId"
        },
        "coordinate": {
          "description": "One-based coordinate number on `function`.",
          "$ref": "#/$defs/CurveOffsetCoordinate"
        },
        "basis": {
          "description": "Independent-variable interpretation.",
          "$ref": "#/$defs/CurveOffsetLawBasis"
        },
        "function_parameter_offset": {
          "description": "Function parameter at zero source parameter or arc length.",
          "type": "number",
          "format": "double"
        },
        "function_parameter_scale": {
          "description": "Function-parameter change per neutral source parameter or length unit.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "function",
        "coordinate",
        "basis",
        "function_parameter_offset",
        "function_parameter_scale"
      ]
    }
  ]
}
```

### `CurveOffsetLawBasis`

```json
{
  "description": "Independent variable used by a curve-offset distance law.",
  "oneOf": [
    {
      "description": "Distance measured along the source curve from the offset interval start.",
      "type": "string",
      "const": "arc_length"
    },
    {
      "description": "Native source-curve parameter.",
      "type": "string",
      "const": "parameter"
    }
  ]
}
```

### `CurveOffsetRange`

```json
{
  "description": "Parameter interval and optional variable-distance law of a curve offset.",
  "oneOf": [
    {
      "description": "Constant-distance offset over a retained source interval.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "uniform"
        },
        "parameter_range": {
          "description": "Parameter interval on the source curve.",
          "$ref": "#/$defs/IncreasingParameterInterval"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "parameter_range"
      ]
    },
    {
      "description": "Variable-distance offset over the interval used by its law.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "variable"
        },
        "parameter_range": {
          "description": "Parameter interval on the source curve.",
          "$ref": "#/$defs/IncreasingParameterInterval"
        },
        "distance_law": {
          "description": "Variable signed-distance law.",
          "$ref": "#/$defs/CurveOffsetDistanceLaw"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "parameter_range",
        "distance_law"
      ]
    }
  ]
}
```

### `DeformableCurveData`

```json
{
  "description": "Discriminator-specific payload of a deformable native intcurve.",
  "oneOf": [
    {
      "description": "Mode 8 vector field followed by ordered scalar pairs.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "vector_field"
        },
        "vectors": {
          "description": "Four ordered native vectors.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 4,
          "maxItems": 4
        },
        "parameter_pairs": {
          "description": "Ordered pairs from the mode-8 scalar table.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            },
            "minItems": 2,
            "maxItems": 2
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "vectors",
        "parameter_pairs"
      ]
    },
    {
      "description": "Mode 3 fixed deformation payload.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "mode3"
        },
        "leading_vectors": {
          "description": "Four vectors at the start of the payload.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 4,
          "maxItems": 4
        },
        "leading_parameter": {
          "description": "Scalar following the leading vectors.",
          "type": "number",
          "format": "double"
        },
        "leading_flags": {
          "description": "Three flags following the leading scalar.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 3,
          "maxItems": 3
        },
        "trailing_point": {
          "description": "Position following the leading flags.",
          "$ref": "#/$defs/Point3"
        },
        "trailing_vectors": {
          "description": "Two vectors following the position.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "frame_parameter": {
          "description": "Scalar following the trailing frame.",
          "type": "number",
          "format": "double"
        },
        "frame_flags": {
          "description": "Two flags following the frame scalar.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "parameters": {
          "description": "Three ordered scalars following the frame flags.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 3,
          "maxItems": 3
        },
        "trailing_flags": {
          "description": "Five flags following the ordered scalars.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 5,
          "maxItems": 5
        },
        "trailing_parameter": {
          "description": "Final scalar before the trailing integer.",
          "type": "number",
          "format": "double"
        },
        "trailing_value": {
          "description": "Integer closing the mode-3 payload.",
          "type": "integer",
          "format": "int64"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "leading_vectors",
        "leading_parameter",
        "leading_flags",
        "trailing_point",
        "trailing_vectors",
        "frame_parameter",
        "frame_flags",
        "parameters",
        "trailing_flags",
        "trailing_parameter",
        "trailing_value"
      ]
    }
  ]
}
```

### `DeformableCurveSource`

```json
{
  "description": "Source slot of a deformable native intcurve.",
  "oneOf": [
    {
      "description": "Source geometry resolved to a neutral curve carrier.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "curve"
        },
        "curve": {
          "description": "Curve being deformed.",
          "$ref": "#/$defs/CurveId"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "curve"
      ]
    },
    {
      "description": "Native intcurve reference whose target is absent from the active subtype table.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "native_reference"
        },
        "flag": {
          "description": "Boolean stored before the reference scope.",
          "type": "boolean"
        },
        "index": {
          "description": "Integer stored by the native `ref` subtype.",
          "type": "integer",
          "format": "int64"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "flag",
        "index"
      ]
    }
  ]
}
```

### `DeformableSurfaceConstruction`

```json
{
  "description": "Complete native deformable-surface construction.",
  "type": "object",
  "properties": {
    "support": {
      "description": "Surface being deformed.",
      "$ref": "#/$defs/SurfaceId"
    },
    "data": {
      "description": "Discriminator-selected deformation data.",
      "$ref": "#/$defs/DeformableSurfaceData"
    },
    "cache": {
      "description": "Cache contract: the revision-gated fields surrounding the support and\nshared surface tail, or the legacy solved-cache tolerance this\nconstruction states instead. Absent: it states neither.",
      "$ref": "#/$defs/CacheContract_RevisionSurfaceForm_VariableFlags_Real"
    },
    "discontinuities": {
      "description": "Six ordered solved-surface discontinuity arrays.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "discontinuity_flag": {
      "description": "Native discontinuity tail flag.",
      "type": "boolean"
    }
  },
  "additionalProperties": false,
  "required": [
    "support",
    "data",
    "discontinuities",
    "discontinuity_flag"
  ]
}
```

### `DeformableSurfaceData`

```json
{
  "description": "Structurally selected deformable-surface payload.",
  "oneOf": [
    {
      "description": "Mode-6 full embedded deformation payload.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "full"
        },
        "leading_vectors": {
          "description": "Four leading deformation vectors.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 4,
          "maxItems": 4
        },
        "leading_parameter": {
          "description": "Leading deformation scalar.",
          "type": "number",
          "format": "double"
        },
        "leading_flags": {
          "description": "Three leading flags.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 3,
          "maxItems": 3
        },
        "selector": {
          "description": "Native selector before the secondary support.",
          "type": "integer",
          "format": "int64"
        },
        "surface": {
          "description": "Secondary embedded support surface.",
          "$ref": "#/$defs/SurfaceId"
        },
        "native_id": {
          "description": "Native long after the support.",
          "type": "integer",
          "format": "int64"
        },
        "flag": {
          "description": "Native support-side flag.",
          "type": "boolean"
        },
        "first_parameter": {
          "description": "First scalar after the flag.",
          "type": "number",
          "format": "double"
        },
        "version_value": {
          "description": "Version-gated ASM long when present.",
          "type": "integer",
          "format": "int64"
        },
        "second_parameter": {
          "description": "Second scalar after the optional long.",
          "type": "number",
          "format": "double"
        },
        "curve": {
          "description": "Embedded deformation curve.",
          "$ref": "#/$defs/CurveId"
        },
        "frames": {
          "description": "Two ordered full vector frames.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/DeformableVectorFrame"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "trailing_value": {
          "description": "Native trailing long.",
          "type": "integer",
          "format": "int64"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "leading_vectors",
        "leading_parameter",
        "leading_flags",
        "selector",
        "surface",
        "native_id",
        "flag",
        "first_parameter",
        "second_parameter",
        "curve",
        "frames",
        "trailing_value"
      ]
    },
    {
      "description": "Mode-5 surface-and-curve deformation payload.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "surface_curve"
        },
        "surface": {
          "description": "Secondary embedded support surface.",
          "$ref": "#/$defs/SurfaceId"
        },
        "native_id": {
          "description": "Native long identifier.",
          "type": "integer",
          "format": "int64"
        },
        "flag": {
          "description": "Native leading flag.",
          "type": "boolean"
        },
        "first_parameter": {
          "description": "First native scalar.",
          "type": "number",
          "format": "double"
        },
        "selector": {
          "description": "Native selector integer.",
          "type": "integer",
          "format": "int64"
        },
        "second_parameter": {
          "description": "Second native scalar.",
          "type": "number",
          "format": "double"
        },
        "curve": {
          "description": "Embedded deformation curve.",
          "$ref": "#/$defs/CurveId"
        },
        "vectors": {
          "description": "Four ordered deformation vectors.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 4,
          "maxItems": 4
        },
        "frame_parameter": {
          "description": "Frame scalar after the vectors.",
          "type": "number",
          "format": "double"
        },
        "flags": {
          "description": "Three frame flags.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 3,
          "maxItems": 3
        },
        "parameter_triples": {
          "description": "Counted ordered scalar triples.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            },
            "minItems": 3,
            "maxItems": 3
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "surface",
        "native_id",
        "flag",
        "first_parameter",
        "selector",
        "second_parameter",
        "curve",
        "vectors",
        "frame_parameter",
        "flags",
        "parameter_triples"
      ]
    },
    {
      "description": "Mode-1 deformation frame with counted parameter triples.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "plain"
        },
        "frame": {
          "description": "Shared full deformation frame.",
          "$ref": "#/$defs/DeformableSurfaceFrame"
        },
        "parameter_triples": {
          "description": "Ordered native scalar triples.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            },
            "minItems": 3,
            "maxItems": 3
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "frame",
        "parameter_triples"
      ]
    },
    {
      "description": "Mode-3 deformation frame with a guide scalar.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "guided"
        },
        "frame": {
          "description": "Shared full deformation frame.",
          "$ref": "#/$defs/DeformableSurfaceFrame"
        },
        "selector": {
          "description": "Native guide selector.",
          "type": "integer",
          "format": "int64"
        },
        "guide_parameter": {
          "description": "Native guide scalar.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "frame",
        "selector",
        "guide_parameter"
      ]
    },
    {
      "description": "Mode-8 minimal four-vector scaffold.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "minimal"
        },
        "vectors": {
          "description": "Four ordered deformation vectors.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 4,
          "maxItems": 4
        },
        "selector": {
          "description": "Native trailing selector.",
          "type": "integer",
          "format": "int64"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "vectors",
        "selector"
      ]
    },
    {
      "description": "Revision-gated mode-3 deformation payload.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "revision_mode3"
        },
        "leading_vectors": {
          "description": "Four leading deformation vectors.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 4,
          "maxItems": 4
        },
        "leading_parameter": {
          "description": "Scalar following the leading vectors.",
          "type": "number",
          "format": "double"
        },
        "leading_flags": {
          "description": "Three flags following the leading scalar.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 3,
          "maxItems": 3
        },
        "trailing_point": {
          "description": "Position anchoring the trailing frame.",
          "$ref": "#/$defs/Point3"
        },
        "trailing_vectors": {
          "description": "Two vectors following the trailing point.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "frame_parameter": {
          "description": "Scalar following the trailing vectors.",
          "type": "number",
          "format": "double"
        },
        "frame_flags": {
          "description": "Two flags following the trailing frame scalar.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "parameters": {
          "description": "Three ordered scalar parameters following the trailing frame.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 3,
          "maxItems": 3
        },
        "trailing_flags": {
          "description": "Five flags following the ordered scalar parameters.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 5,
          "maxItems": 5
        },
        "trailing_parameter": {
          "description": "Scalar preceding the payload's final integer.",
          "type": "number",
          "format": "double"
        },
        "trailing_value": {
          "description": "Integer closing the revision mode-3 payload.",
          "type": "integer",
          "format": "int64"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "leading_vectors",
        "leading_parameter",
        "leading_flags",
        "trailing_point",
        "trailing_vectors",
        "frame_parameter",
        "frame_flags",
        "parameters",
        "trailing_flags",
        "trailing_parameter",
        "trailing_value"
      ]
    }
  ]
}
```

### `DeformableSurfaceFrame`

```json
{
  "description": "Shared frame payload of deformable-surface modes 1 and 3.",
  "type": "object",
  "properties": {
    "leading_vectors": {
      "description": "Four leading deformation vectors.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/Vector3"
      },
      "minItems": 4,
      "maxItems": 4
    },
    "leading_parameter": {
      "description": "Leading frame scalar.",
      "type": "number",
      "format": "double"
    },
    "leading_flags": {
      "description": "Three leading frame flags.",
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "minItems": 3,
      "maxItems": 3
    },
    "secondary_vectors": {
      "description": "Three secondary deformation vectors.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/Vector3"
      },
      "minItems": 3,
      "maxItems": 3
    },
    "secondary_parameter": {
      "description": "Secondary frame scalar.",
      "type": "number",
      "format": "double"
    },
    "secondary_flags": {
      "description": "Two secondary frame flags.",
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "point": {
      "description": "Native model-space frame point.",
      "$ref": "#/$defs/Point3"
    },
    "trailing_flags": {
      "description": "Five trailing frame flags.",
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "minItems": 5,
      "maxItems": 5
    }
  },
  "additionalProperties": false,
  "required": [
    "leading_vectors",
    "leading_parameter",
    "leading_flags",
    "secondary_vectors",
    "secondary_parameter",
    "secondary_flags",
    "point",
    "trailing_flags"
  ]
}
```

### `DeformableVectorFrame`

```json
{
  "description": "Four-vector frame used by full deformable surfaces.",
  "type": "object",
  "properties": {
    "vectors": {
      "description": "Four ordered vectors.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/Vector3"
      },
      "minItems": 4,
      "maxItems": 4
    },
    "parameter": {
      "description": "Frame scalar.",
      "type": "number",
      "format": "double"
    },
    "flags": {
      "description": "Three ordered flags.",
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "minItems": 3,
      "maxItems": 3
    }
  },
  "additionalProperties": false,
  "required": [
    "vectors",
    "parameter",
    "flags"
  ]
}
```

### `EdgeOffsetDiscriminator`

```json
{
  "description": "Native edge-offset blend-value sub-discriminator.",
  "type": "integer",
  "format": "int64"
}
```

### `ExactSpline`

```json
{
  "description": "Mutually exclusive legacy and revision-gated exact-spline layouts.",
  "oneOf": [
    {
      "description": "Pre-revision record. Its U and V ranges are the construction's\n`parameter_ranges`.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "legacy"
        },
        "extension": {
          "description": "ASM integer after the parameter ranges.",
          "type": "integer",
          "format": "int64"
        },
        "cache": {
          "description": "Solved-cache fit contract this layout states itself.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "extension"
      ]
    },
    {
      "description": "Revision-gated layout with optional interval bounds and shared form.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "revision"
        },
        "intervals": {
          "description": "Unextended U and V parameter intervals with optional bounds. A\nreversed pair states no interval.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": [
                "number",
                "null"
              ],
              "format": "double"
            },
            "minItems": 2,
            "maxItems": 2
          },
          "minItems": 2,
          "maxItems": 2
        },
        "extension": {
          "description": "Native ASM extension enum following the intervals.",
          "type": "integer",
          "format": "int64"
        },
        "form": {
          "description": "Required revision-gated form.",
          "$ref": "#/$defs/RevisionSurfaceForm_VariableFlags_Real"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "intervals",
        "extension",
        "form"
      ]
    }
  ]
}
```

### `FiniteCoordinates2`

```json
{
  "description": "Finite coordinates.",
  "type": "array",
  "items": {
    "type": "number",
    "format": "double"
  },
  "minItems": 2,
  "maxItems": 2
}
```

### `FinitePoint2`

```json
{
  "description": "A parameter-space point with finite coordinates.",
  "type": "object",
  "properties": {
    "u": {
      "description": "U parameter.",
      "type": "number",
      "format": "double"
    },
    "v": {
      "description": "V parameter.",
      "type": "number",
      "format": "double"
    }
  },
  "additionalProperties": false,
  "required": [
    "u",
    "v"
  ]
}
```

### `FinitePoint3`

```json
{
  "description": "A model-space point with finite coordinates.",
  "$ref": "#/$defs/Point3"
}
```

### `FiniteVector3`

```json
{
  "description": "A displacement with finite components, including zero.",
  "$ref": "#/$defs/Vector3"
}
```

### `G2BlendConstruction`

```json
{
  "description": "Full native G2 blend construction graph.",
  "type": "object",
  "properties": {
    "first": {
      "description": "First side common fields.",
      "$ref": "#/$defs/G2BlendSide"
    },
    "singularity": {
      "description": "Native first-side singularity enum.",
      "type": "integer",
      "format": "int64"
    },
    "first_shape": {
      "description": "First-side singularity payload.",
      "$ref": "#/$defs/G2BlendFirstShape"
    },
    "second": {
      "description": "Second side common fields.",
      "$ref": "#/$defs/G2BlendSide"
    },
    "second_exact_surface": {
      "description": "Exact second-side spline support.",
      "$ref": "#/$defs/SurfaceId"
    },
    "center_curve": {
      "description": "Center or transition curve.",
      "$ref": "#/$defs/CurveId"
    },
    "center_parameters": {
      "description": "Ordered center-curve scalars.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "center_flag": {
      "description": "Native center tail integer.",
      "type": "integer",
      "format": "int64"
    },
    "parameter_ranges": {
      "description": "Native U and V intervals.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        },
        "minItems": 2,
        "maxItems": 2
      },
      "minItems": 2,
      "maxItems": 2
    },
    "trailing_parameters": {
      "description": "Four ordered trailing scalars.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 4,
      "maxItems": 4
    },
    "discontinuities": {
      "description": "Three ordered ASM discontinuity arrays.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 3,
      "maxItems": 3
    }
  },
  "additionalProperties": false,
  "required": [
    "first",
    "singularity",
    "first_shape",
    "second",
    "second_exact_surface",
    "center_curve",
    "center_parameters",
    "center_flag",
    "parameter_ranges",
    "trailing_parameters",
    "discontinuities"
  ]
}
```

### `G2BlendFirstShape`

```json
{
  "description": "Singularity-specific payload of the first G2 blend side.",
  "oneOf": [
    {
      "description": "Full singularity with an optional BS3 support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "full"
        },
        "support": {
          "description": "Exact BS3 support and fit tolerance, when serialized.",
          "$ref": "#/$defs/G2BlendFullSupport"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Non-singular nine-scalar frame and tertiary pcurve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "none"
        },
        "coefficients": {
          "description": "Ordered native frame scalars.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 9,
          "maxItems": 9
        },
        "tolerance": {
          "description": "Native fit tolerance.",
          "$ref": "#/$defs/FitTolerance"
        },
        "extension": {
          "description": "Optional intervening native token.",
          "$ref": "#/$defs/LoftBridgeToken"
        },
        "pcurve": {
          "description": "Tertiary BS2 pcurve, absent for `nullbs`.",
          "$ref": "#/$defs/PcurveGeometry"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "coefficients",
        "tolerance"
      ]
    }
  ]
}
```

### `G2BlendFullSupport`

```json
{
  "description": "Exact support surface and fit tolerance of a full G2 first-side shape.",
  "type": "object",
  "properties": {
    "surface": {
      "description": "Exact BS3 support surface.",
      "$ref": "#/$defs/SurfaceId"
    },
    "tolerance": {
      "description": "Fit tolerance of the support, in document length units.",
      "$ref": "#/$defs/FitTolerance"
    }
  },
  "additionalProperties": false,
  "required": [
    "surface",
    "tolerance"
  ]
}
```

### `G2BlendSide`

```json
{
  "description": "Common carrier fields of one G2 blend side.",
  "type": "object",
  "properties": {
    "label": {
      "description": "Native side label.",
      "type": "string"
    },
    "surface": {
      "description": "Primary support surface.",
      "$ref": "#/$defs/SurfaceId"
    },
    "curve": {
      "description": "Primary side curve.",
      "$ref": "#/$defs/CurveId"
    },
    "pcurves": {
      "description": "First and second ordered BS2 pcurves; each may be `nullbs`.",
      "type": "array",
      "items": {
        "anyOf": [
          {
            "$ref": "#/$defs/PcurveGeometry"
          },
          {
            "type": "null"
          }
        ]
      },
      "minItems": 2,
      "maxItems": 2
    },
    "direction": {
      "description": "Native side direction.",
      "$ref": "#/$defs/Vector3"
    }
  },
  "additionalProperties": false,
  "required": [
    "label",
    "surface",
    "curve",
    "pcurves",
    "direction"
  ]
}
```

### `HelixPathConstruction`

```json
{
  "description": "Finite circular path of a helix surface.",
  "type": "object",
  "properties": {
    "angle_range": {
      "description": "Native helix angle interval.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "center": {
      "description": "Helix center in model space.",
      "$ref": "#/$defs/Point3"
    },
    "major": {
      "description": "Major radial axis vector.",
      "$ref": "#/$defs/Vector3"
    },
    "minor": {
      "description": "Minor radial axis vector.",
      "$ref": "#/$defs/Vector3"
    },
    "pitch": {
      "description": "Axial advance of one turn, as a vector.",
      "$ref": "#/$defs/Vector3"
    },
    "apex_factor": {
      "description": "Native apex taper factor.",
      "type": "number",
      "format": "double"
    },
    "axis": {
      "description": "Helix axis direction.",
      "$ref": "#/$defs/Vector3"
    }
  },
  "additionalProperties": false,
  "required": [
    "angle_range",
    "center",
    "major",
    "minor",
    "pitch",
    "apex_factor",
    "axis"
  ]
}
```

### `HelixSurfaceConstruction`

```json
{
  "description": "Complete helix-surface construction with finite native intervals.",
  "type": "object",
  "properties": {
    "angle_range": {
      "description": "Native profile parameter interval.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "dimension_range": {
      "description": "Native path angle interval.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "path": {
      "description": "Circular path of the helix surface.",
      "$ref": "#/$defs/HelixPathConstruction"
    },
    "profile": {
      "description": "Profile swept along the path.",
      "$ref": "#/$defs/HelixSurfaceProfile"
    }
  },
  "additionalProperties": false,
  "required": [
    "angle_range",
    "dimension_range",
    "path",
    "profile"
  ]
}
```

### `HelixSurfaceProfile`

```json
{
  "description": "Profile-specific tail of a helix surface.",
  "oneOf": [
    {
      "description": "Circular profile swept along the helix.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "circle"
        },
        "angle": {
          "description": "Native angle stored before the path, in radians.",
          "type": "number",
          "format": "double"
        },
        "radius": {
          "description": "Signed circular profile radius.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "angle",
        "radius"
      ]
    },
    {
      "description": "Linear profile swept along the helix.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "line"
        },
        "direction": {
          "description": "Profile direction coefficients: `x` and `y` scale the path's rotated\nmajor and minor vectors, and `z` is a length along the path axis.",
          "$ref": "#/$defs/Vector3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "direction"
      ]
    }
  ]
}
```

### `Identity`

```json
{
  "description": "An entity identity with validated namespace and key grammar.",
  "type": "string",
  "pattern": "^[a-z0-9]+:[^:#\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]+:[^:#\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]+#[^#\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]+(?![\\s\\S])"
}
```

### `InlineTSplineSubtransform`

```json
{
  "description": "An inline T-spline program and its non-empty companion values.",
  "oneOf": [
    {
      "description": "Inline line-oriented T-spline program and companion values.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "inline"
        },
        "program": {
          "description": "Line-oriented topology and geometry program.",
          "type": "string"
        },
        "separator": {
          "description": "Optional native separator boolean.",
          "type": "boolean",
          "default": null
        },
        "values": {
          "description": "Companion values program.",
          "type": "string"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "program",
        "values"
      ]
    }
  ]
}
```

### `IntcurveSupportContext`

```json
{
  "description": "Shared support surfaces, UV curves, interval, and discontinuity arrays of a native intcurve.",
  "type": "object",
  "properties": {
    "sides": {
      "description": "Ordered support sides.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/IntcurveSupportSide"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "parameter_range": {
      "description": "Solved-curve interval.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "discontinuities": {
      "description": "Discontinuity arrays a reader took. Absent when the source did not state them.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 3,
      "maxItems": 3
    }
  },
  "additionalProperties": false,
  "required": [
    "sides",
    "parameter_range"
  ]
}
```

### `IntcurveSupportSide`

```json
{
  "description": "One paired surface and parameter-space curve in an intcurve construction.",
  "type": "object",
  "properties": {
    "surface": {
      "description": "Supporting surface, absent for the native `null_surface` sentinel.",
      "$ref": "#/$defs/SurfaceId"
    },
    "pcurve": {
      "description": "UV curve on `surface`, absent for the native `nullbs` sentinel.",
      "$ref": "#/$defs/SupportPcurve"
    }
  },
  "additionalProperties": false
}
```

### `IntersectionAsm`

```json
{
  "description": "The field that an ASM intersection record states beside its support context.\n\nAn intersection states it only where the source did. A stated `false`\nstays `false`.",
  "type": "object",
  "properties": {
    "discontinuity_flag": {
      "description": "Native boolean following the discontinuity arrays, in the layout whose\nsupport context precedes the solved cache.",
      "type": "boolean"
    },
    "cache_first": {
      "description": "Serializer fields of the layout whose solved cache precedes the support\ncontext, with the solved-cache tolerance.",
      "$ref": "#/$defs/CacheFirstCurveForm"
    }
  },
  "additionalProperties": false
}
```

### `LawCurveVersionForm`

```json
{
  "description": "Version-stamp prefix and unbounded interval carried by the stamped\n`law_int_cur` serializer form.",
  "type": "object",
  "properties": {
    "stamp": {
      "description": "Serializer version stamp emitted after the subtype name.",
      "type": "integer",
      "format": "int64"
    },
    "post_enum": {
      "description": "Native enum following the version stamp.",
      "type": "integer",
      "format": "int64"
    },
    "parameter_range": {
      "description": "Solved-curve interval endpoints; `None` records an unbounded bound.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    }
  },
  "additionalProperties": false,
  "required": [
    "stamp",
    "post_enum",
    "parameter_range"
  ]
}
```

### `LawExpression`

```json
{
  "description": "One native law-expression node.",
  "oneOf": [
    {
      "description": "Zero-payload spelling of the native null law.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "null"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Serializer-preserved textual law expression.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "text"
        },
        "value": {
          "description": "Exact text stored in the native law slot.",
          "$ref": "#/$defs/NonBlankString"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "value"
      ]
    },
    {
      "description": "Tagged integer constant.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "integer"
        },
        "value": {
          "description": "Stored integer value.",
          "type": "integer",
          "format": "int64"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "value"
      ]
    },
    {
      "description": "Tagged double constant.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "double"
        },
        "value": {
          "description": "Stored scalar value.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "value"
      ]
    },
    {
      "description": "Tagged model-space point constant.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "point"
        },
        "value": {
          "description": "Stored point value.",
          "$ref": "#/$defs/Point3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "value"
      ]
    },
    {
      "description": "Tagged direction-vector constant.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "vector"
        },
        "value": {
          "description": "Stored vector value.",
          "$ref": "#/$defs/Vector3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "value"
      ]
    },
    {
      "description": "Inline transform-law payload.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "transform"
        },
        "scalars": {
          "description": "Thirteen ordered transform scalars.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 13,
          "maxItems": 13
        },
        "enums": {
          "description": "Three ordered transform enums.",
          "type": "array",
          "items": {
            "type": "integer",
            "format": "int64"
          },
          "minItems": 3,
          "maxItems": 3
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "scalars",
        "enums"
      ]
    },
    {
      "description": "Vector-serialized transform-law payload: four ordered vectors, a scale,\nand three flags, in place of the thirteen-scalar/three-enum form.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "transform_vec"
        },
        "vectors": {
          "description": "Four ordered transform vectors.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 4,
          "maxItems": 4
        },
        "scale": {
          "description": "Trailing transform scale.",
          "type": "number",
          "format": "double"
        },
        "flags": {
          "description": "Three ordered transform flags.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 3,
          "maxItems": 3
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "vectors",
        "scale",
        "flags"
      ]
    },
    {
      "description": "Curve-backed edge law.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "edge"
        },
        "curve": {
          "description": "Referenced curve carrier.",
          "$ref": "#/$defs/CurveId"
        },
        "endpoints": {
          "description": "Optional parameter endpoints following the curve in a revision-gated encoding.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "parameters": {
          "description": "Two native curve parameters.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "curve",
        "parameters"
      ]
    },
    {
      "description": "Spline-law payload.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "spline"
        },
        "native_id": {
          "description": "Native spline-law integer.",
          "type": "integer",
          "format": "int64"
        },
        "knots": {
          "description": "Ordered spline-law knots.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          }
        },
        "controls": {
          "description": "Ordered spline-law controls.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          }
        },
        "point": {
          "description": "Native model-space point.",
          "$ref": "#/$defs/Point3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "native_id",
        "knots",
        "controls",
        "point"
      ]
    },
    {
      "description": "Algebraic operator and its recursively framed operands.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "algebraic"
        },
        "operator": {
          "description": "Native operator token.",
          "type": "string"
        },
        "operands": {
          "description": "Ordered operands.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/LawExpression"
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "operator",
        "operands"
      ]
    }
  ]
}
```

### `LawFormula`

```json
{
  "description": "One recursively framed native law formula.",
  "oneOf": [
    {
      "description": "The native null law, with no variables.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "null"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Named formula and its ordered recursive variables.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "named"
        },
        "name": {
          "description": "Native formula name.",
          "$ref": "#/$defs/NonBlankString"
        },
        "variables": {
          "description": "Ordered recursive variables.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/LawExpression"
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "name",
        "variables"
      ]
    }
  ]
}
```

### `LawSurfaceConstruction`

```json
{
  "description": "Complete recursive construction stored by a native law spline surface.",
  "type": "object",
  "properties": {
    "parameter_ranges": {
      "description": "Legacy U and V parameter intervals; absent from modern layouts.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        },
        "minItems": 2,
        "maxItems": 2
      },
      "minItems": 2,
      "maxItems": 2
    },
    "primary": {
      "description": "Primary recursive surface law.",
      "$ref": "#/$defs/LawFormula"
    },
    "additional": {
      "description": "Ordered counted auxiliary laws referenced by the primary law.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/LawFormula"
      }
    },
    "tail": {
      "description": "Standard surface-tail mode and its mode-specific fields.",
      "$ref": "#/$defs/LawSurfaceTail"
    },
    "discontinuities": {
      "description": "Six ordered discontinuity arrays from the standard surface tail.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    }
  },
  "additionalProperties": false,
  "required": [
    "primary",
    "additional",
    "tail",
    "discontinuities"
  ]
}
```

### `LawSurfaceTail`

```json
{
  "description": "Mode-specific payload of a native law surface's standard surface tail.",
  "oneOf": [
    {
      "description": "Selector 0; the surface record carries a solved NURBS cache, whose fit\ncontract this tail states.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "full"
        },
        "cache": {
          "description": "Fit contract of the solved cache this tail requires.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "cache"
      ]
    },
    {
      "description": "Selector 1; compact parameter summaries replace the solved cache.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "summary"
        },
        "parameters": {
          "description": "Ordered U and V parameter summaries.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            }
          },
          "minItems": 2,
          "maxItems": 2
        },
        "fit_tolerance": {
          "description": "Native model-space fit tolerance.",
          "$ref": "#/$defs/FitTolerance"
        },
        "closures": {
          "description": "Ordered U and V closure enums.",
          "type": "array",
          "items": {
            "type": "integer",
            "format": "int64"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "singularities": {
          "description": "Ordered U and V singularity enums.",
          "type": "array",
          "items": {
            "type": "integer",
            "format": "int64"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "parameters",
        "fit_tolerance",
        "closures",
        "singularities"
      ]
    },
    {
      "description": "Selector 2; exact parameter intervals and boundary classifications.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "none"
        },
        "parameter_ranges": {
          "description": "Ordered U and V parameter intervals.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            },
            "minItems": 2,
            "maxItems": 2
          },
          "minItems": 2,
          "maxItems": 2
        },
        "closures": {
          "description": "Ordered U and V closure enums.",
          "type": "array",
          "items": {
            "type": "integer",
            "format": "int64"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "singularities": {
          "description": "Ordered U and V singularity enums.",
          "type": "array",
          "items": {
            "type": "integer",
            "format": "int64"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "parameter_ranges",
        "closures",
        "singularities"
      ]
    },
    {
      "description": "Selector 3; no mode-specific payload.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "historical"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Selector 4; no mode-specific payload.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "optimal"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    }
  ]
}
```

### `LegacyCache`

```json
{
  "description": "Fit contract of a solved cache that the construction states itself, used by\nconstructions with no revision-gated [`RevisionCacheForm`].\n\nA stated tolerance, when present, is less than the effective tolerance.",
  "type": "object",
  "properties": {
    "fit_tolerance": {
      "description": "Effective fit tolerance of the solved cache.",
      "$ref": "#/$defs/FitTolerance"
    },
    "stated_fit_tolerance": {
      "description": "Fit tolerance the source record states, present when a completed\ncarrier raised the effective tolerance above it. It is less than\n`fit_tolerance`.",
      "$ref": "#/$defs/FitTolerance"
    }
  },
  "additionalProperties": false,
  "required": [
    "fit_tolerance"
  ]
}
```

### `LegacyExtensionFlags`

```json
{
  "description": "Admitted conditional flag shapes in the pre-revision offset-surface layout.",
  "oneOf": [
    {
      "description": "The compact `offsur` layout has no extension flag.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "absent"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "The extension gate is false, so no dependent flags follow it.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "disabled"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "The extension gate is true and carries its required flag and optional\nlater-revision flag.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "enabled"
        },
        "secondary": {
          "description": "Required flag following the true extension gate.",
          "type": "boolean"
        },
        "tertiary": {
          "description": "Optional flag admitted by the later legacy layout.",
          "type": "boolean"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "secondary"
      ]
    }
  ]
}
```

### `LoftBridgeToken`

```json
{
  "description": "Token retained from the variable bridge preceding a loft solved cache.",
  "oneOf": [
    {
      "description": "Native boolean token.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "boolean"
        },
        "value": {
          "type": "boolean"
        }
      },
      "required": [
        "kind",
        "value"
      ],
      "additionalProperties": false
    },
    {
      "description": "Native integer token.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "integer"
        },
        "value": {
          "type": "integer",
          "format": "int64"
        }
      },
      "required": [
        "kind",
        "value"
      ],
      "additionalProperties": false
    },
    {
      "description": "Native double token.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "double"
        },
        "value": {
          "type": "number",
          "format": "double"
        }
      },
      "required": [
        "kind",
        "value"
      ],
      "additionalProperties": false
    },
    {
      "description": "Native string token.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "text"
        },
        "value": {
          "type": "string"
        }
      },
      "required": [
        "kind",
        "value"
      ],
      "additionalProperties": false
    },
    {
      "description": "Native enum token.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "enum"
        },
        "value": {
          "type": "integer",
          "format": "int64"
        }
      },
      "required": [
        "kind",
        "value"
      ],
      "additionalProperties": false
    }
  ]
}
```

### `LoftClosure`

```json
{
  "description": "Closure of a loft surface in one parameter direction.",
  "oneOf": [
    {
      "description": "The surface is open.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "open"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "The surface is closed.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "closed"
        },
        "interval": {
          "description": "Parameter interval of the closed direction, an ordered `[lo, hi]`\npair. A null bound is one the record leaves open. Stated by a\nrevision record only.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "The surface is closed and its parameter is periodic.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "periodic"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    }
  ]
}
```

### `LoftLayout`

```json
{
  "description": "ASM loft record, filled only by a reader of one. Every pair is U, then V.",
  "oneOf": [
    {
      "description": "Pre-revision loft record.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "legacy"
        },
        "ranges": {
          "description": "Ordered U and V parameter intervals.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            },
            "minItems": 2,
            "maxItems": 2
          },
          "minItems": 2,
          "maxItems": 2
        },
        "closures": {
          "description": "Closure of the U and V directions, with no interval.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/LoftClosure"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "singularities": {
          "description": "ASM singularity codes of the U and V directions.",
          "type": "array",
          "items": {
            "type": "integer",
            "format": "int64"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "mode": {
          "description": "ASM loft mode code.",
          "type": "integer",
          "format": "int64"
        },
        "bridge": {
          "description": "Native bridge tokens in source order.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/LoftBridgeToken"
          }
        },
        "cache": {
          "description": "Solved-cache fit contract, absent when the record states none.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "ranges",
        "closures",
        "singularities",
        "mode",
        "bridge"
      ]
    },
    {
      "description": "Revision-gated loft record. It holds no singularity codes, mode or\nbridge.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "revision"
        },
        "closures": {
          "description": "Closure of the U and V directions. A closed direction states its\ninterval. The record does not state whether it is periodic.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/LoftClosure"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "form": {
          "description": "Revision-gated form.",
          "$ref": "#/$defs/LoftRevisionForm"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "closures",
        "form"
      ]
    }
  ]
}
```

### `LoftMemberForm`

```json
{
  "description": "Type-selected fields of one loft profile member.",
  "oneOf": [
    {
      "description": "Support-surface form. Legacy layouts can use type zero; revision-gated\nlayouts select this form with a nonzero type code.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "support"
        },
        "type_code": {
          "description": "Native member type discriminator.",
          "type": "integer",
          "format": "int64"
        },
        "surface": {
          "description": "Constraint support surface, absent for the native `null_surface`\nsentinel.",
          "$ref": "#/$defs/SurfaceId"
        },
        "support_bounds": {
          "description": "Optional U/V bound fields following the support surface in the\nrevision-gated encoding.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 4,
          "maxItems": 4
        },
        "pcurve": {
          "description": "UV curve on the support, absent for `nullbs`.",
          "$ref": "#/$defs/PcurveGeometry"
        },
        "first_flag": {
          "description": "First native constraint flag.",
          "type": "boolean"
        },
        "asm_extension": {
          "description": "ASM extension integer when the stream version carries it.",
          "type": "integer",
          "format": "int64"
        },
        "subdata": {
          "description": "Native constraint table.",
          "$ref": "#/$defs/LoftSubdata"
        },
        "direction": {
          "description": "Optional direction selected by the second native flag.",
          "$ref": "#/$defs/Vector3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "type_code",
        "support_bounds",
        "first_flag",
        "subdata"
      ]
    },
    {
      "description": "Revision-gated type-zero form with two nullable UV curve slots.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "pcurve_pair"
        },
        "pcurve": {
          "description": "First UV curve slot, absent for `nullbs`.",
          "$ref": "#/$defs/PcurveGeometry"
        },
        "secondary_pcurve": {
          "description": "Second UV curve slot, absent for `nullbs`.",
          "$ref": "#/$defs/PcurveGeometry"
        },
        "asm_extension": {
          "description": "ASM extension integer when the stream version carries it.",
          "type": "integer",
          "format": "int64"
        },
        "subdata": {
          "description": "Native constraint table.",
          "$ref": "#/$defs/LoftSubdata"
        },
        "direction": {
          "description": "Optional direction selected by the second native flag.",
          "$ref": "#/$defs/Vector3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "subdata"
      ]
    }
  ]
}
```

### `LoftPath`

```json
{
  "description": "Native path data attached to one loft section entry.",
  "type": "object",
  "properties": {
    "path": {
      "description": "Primary path curve and its optional endpoints, absent for `null_curve`.",
      "$ref": "#/$defs/LoftPathCurve"
    },
    "auxiliaries": {
      "description": "Ordered auxiliary BS3 curves.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/CurveId"
      }
    },
    "flag": {
      "description": "Native path tail integer.",
      "type": "integer",
      "format": "int64"
    }
  },
  "additionalProperties": false,
  "required": [
    "auxiliaries",
    "flag"
  ]
}
```

### `LoftPathCurve`

```json
{
  "description": "One referenced curve together with its optional native parameter bounds.",
  "type": "object",
  "properties": {
    "curve": {
      "description": "Referenced curve carrier.",
      "$ref": "#/$defs/CurveId"
    },
    "endpoints": {
      "description": "Optional parameter endpoints following the curve in a revision-gated encoding.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    }
  },
  "additionalProperties": false,
  "required": [
    "curve"
  ]
}
```

### `LoftProfileData`

```json
{
  "description": "The complete constraint payload of a classic loft or skin profile.\n\nEvery field the classic form carries is required and every field it cannot\ncarry is absent from the type, so the revision-gated `support_bounds` and\nthe type-zero `secondary_pcurve` are unknown keys here rather than values a\nreader has to refuse.",
  "type": "object",
  "properties": {
    "surface": {
      "description": "Required support surface.",
      "$ref": "#/$defs/SurfaceId"
    },
    "pcurve": {
      "description": "Nullable parameter curve on the support.",
      "$ref": "#/$defs/PcurveGeometry"
    },
    "first_flag": {
      "description": "First native constraint flag.",
      "type": "boolean"
    },
    "asm_extension": {
      "description": "ASM extension integer preceding the subdata.",
      "type": "integer",
      "format": "int64"
    },
    "subdata": {
      "description": "Native constraint table.",
      "$ref": "#/$defs/LoftSubdata"
    },
    "direction": {
      "description": "Optional direction selected by the second native flag.",
      "$ref": "#/$defs/Vector3"
    }
  },
  "additionalProperties": false,
  "required": [
    "surface",
    "first_flag",
    "asm_extension",
    "subdata"
  ]
}
```

### `LoftProfileMember`

```json
{
  "description": "One curve member of a loft profile.",
  "type": "object",
  "properties": {
    "profile": {
      "description": "Profile curve and its revision-gated parameter endpoints.",
      "$ref": "#/$defs/LoftPathCurve"
    },
    "form": {
      "description": "Structurally selected surface-side constraint form.",
      "$ref": "#/$defs/LoftMemberForm"
    }
  },
  "additionalProperties": false,
  "required": [
    "profile",
    "form"
  ]
}
```

### `LoftRevisionForm`

```json
{
  "description": "Revision-gated `loft_spl_sur` form fields.",
  "type": "object",
  "properties": {
    "revision": {
      "description": "Positive serializer-revision integer following the subtype name.",
      "$ref": "#/$defs/PositiveI64"
    },
    "flags": {
      "description": "Four booleans following the parameter intervals.",
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "minItems": 4,
      "maxItems": 4
    },
    "ints": {
      "description": "Two integers preceding the shared tail.",
      "type": "array",
      "items": {
        "type": "integer",
        "format": "int64"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "cache": {
      "description": "Approximation-cache form selected by the shared tail enum.",
      "$ref": "#/$defs/RevisionCacheForm_RevisionSurfaceParameterization"
    },
    "discontinuities": {
      "description": "Six ordered discontinuity arrays following the fit tolerance.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "tail_flag": {
      "description": "Boolean terminating the shared tail.",
      "type": "boolean"
    }
  },
  "additionalProperties": false,
  "required": [
    "revision",
    "flags",
    "ints",
    "cache",
    "discontinuities",
    "tail_flag"
  ]
}
```

### `LoftSection`

```json
{
  "description": "Ordered native loft section.",
  "type": "object",
  "properties": {
    "entries": {
      "description": "Ordered entries in the section.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/LoftSectionEntry"
      }
    }
  },
  "additionalProperties": false,
  "required": [
    "entries"
  ]
}
```

### `LoftSectionEntry`

```json
{
  "description": "One parameterized entry in a native loft section.",
  "type": "object",
  "properties": {
    "parameter": {
      "description": "Native section parameter.",
      "type": "number",
      "format": "double"
    },
    "profile": {
      "description": "Ordered profile members.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/LoftProfileMember"
      }
    },
    "path": {
      "description": "Native path data.",
      "$ref": "#/$defs/LoftPath"
    }
  },
  "additionalProperties": false,
  "required": [
    "parameter",
    "profile",
    "path"
  ]
}
```

### `LoftSubdata`

```json
{
  "description": "Native loft constraint table with structurally consistent dimensions.",
  "oneOf": [
    {
      "description": "Type 211 stores exactly one leading pair and no column pairs.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "type211"
        },
        "dimensions": {
          "description": "Native row/column header values. They do not count this form's payload.",
          "type": "array",
          "items": {
            "type": "integer",
            "format": "int64"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "row": {
          "description": "The sole leading scalar pair.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "dimensions",
        "row"
      ]
    },
    {
      "description": "All other table types store rows of one shared column width.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "table"
        },
        "type_code": {
          "description": "Native loft table type code.",
          "type": "integer",
          "format": "int64"
        },
        "rows": {
          "description": "Table rows, all of one column width.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/LoftSubdataRow"
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "type_code",
        "rows"
      ]
    }
  ]
}
```

### `LoftSubdataRow`

```json
{
  "description": "One scalar row in native loft subdata.",
  "type": "object",
  "properties": {
    "parameters": {
      "description": "Leading ordered scalar pair.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "columns": {
      "description": "Ordered per-column scalar pairs; empty for subdata type 211.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        },
        "minItems": 2,
        "maxItems": 2
      }
    },
    "extra": {
      "description": "Trailing scalar pair stored by the revision-gated row encoding.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    }
  },
  "additionalProperties": false,
  "required": [
    "parameters",
    "columns"
  ]
}
```

### `NetSurfaceConstruction`

```json
{
  "description": "Complete native `net_spl_sur` construction graph.",
  "type": "object",
  "properties": {
    "sections": {
      "description": "Two ordered loft-section graphs.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/LoftSection"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "frame_parameters": {
      "description": "Twelve ordered frame scalars.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 12,
      "maxItems": 12
    },
    "flag": {
      "description": "Native frame integer.",
      "type": "integer",
      "format": "int64"
    },
    "directions": {
      "description": "Four ordered frame directions.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/Vector3"
      },
      "minItems": 4,
      "maxItems": 4
    },
    "formulas": {
      "description": "Four ordered parameter laws.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/LawFormula"
      },
      "minItems": 4,
      "maxItems": 4
    },
    "discontinuities": {
      "description": "Six ordered solved-surface discontinuity arrays.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "discontinuity_flag": {
      "description": "Native discontinuity tail flag.",
      "type": "boolean"
    }
  },
  "additionalProperties": false,
  "required": [
    "sections",
    "frame_parameters",
    "flag",
    "directions",
    "formulas",
    "discontinuities",
    "discontinuity_flag"
  ]
}
```

### `NonzeroVector3`

```json
{
  "description": "Finite coordinates whose squared norm exceeds machine epsilon.",
  "type": "array",
  "items": {
    "type": "number",
    "format": "double"
  },
  "minItems": 3,
  "maxItems": 3
}
```

### `NurbsCurve`

```json
{
  "description": "A NURBS curve knot/pole payload.",
  "type": "object",
  "properties": {
    "degree": {
      "description": "Curve degree.",
      "type": "integer",
      "format": "uint32",
      "minimum": 0
    },
    "knots": {
      "description": "Full knot vector.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      }
    },
    "poles": {
      "description": "Poles in parameter order, with the curve's rational form.",
      "$ref": "#/$defs/NurbsPoles3"
    },
    "periodic": {
      "description": "Whether the curve is periodic.",
      "type": "boolean"
    }
  },
  "required": [
    "degree",
    "knots",
    "poles",
    "periodic"
  ]
}
```

### `NurbsPoleGrid`

```json
{
  "description": "The control grid of a NURBS surface, stating the surface's rational form.\n\nA rational pole carries its weight in its own row, so a weight grid that\ndoes not cover the pole grid has no spelling.\n\nTransposition requires admission as a [`NurbsSurface`].\n\n```compile_fail\nuse cadmpeg_ir::geometry::nurbs::NurbsPoleGrid;\nlet mut grid = NurbsPoleGrid::Polynomial { rows: Vec::new() };\ngrid.transpose();\n```",
  "oneOf": [
    {
      "description": "A polynomial surface: its poles carry no weight.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "polynomial"
        },
        "rows": {
          "description": "Control grid rows: `rows[i][j]` is pole `(i, j)`.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "$ref": "#/$defs/Point3"
            }
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "rows"
      ]
    },
    {
      "description": "A rational surface: every pole carries its weight.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "rational"
        },
        "rows": {
          "description": "Control grid rows: `rows[i][j]` is pole `(i, j)`.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "$ref": "#/$defs/WeightedPole3"
            }
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "rows"
      ]
    }
  ]
}
```

### `NurbsPoles3`

```json
{
  "description": "The poles of a NURBS curve, stating the curve's rational form.\n\nA rational pole carries its weight in its own row, so a weight list that\ndoes not cover the poles has no spelling, and \"the curve is polynomial\" has\nexactly one spelling.",
  "oneOf": [
    {
      "description": "A polynomial curve: its poles carry no weight.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "polynomial"
        },
        "points": {
          "description": "Poles in parameter order.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Point3"
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "points"
      ]
    },
    {
      "description": "A rational curve: every pole carries its weight.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "rational"
        },
        "points": {
          "description": "Pole rows in parameter order.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/WeightedPole3"
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "points"
      ]
    }
  ]
}
```

### `NurbsSurface`

```json
{
  "description": "A tensor-product NURBS surface.\n\nThe control grid is stored as rows: the outer index is u, the inner index\nis v, so the grid states both pole counts. `weights == None` denotes a\nnon-rational surface.",
  "type": "object",
  "properties": {
    "u_degree": {
      "description": "Degree in the u parametric direction.",
      "type": "integer",
      "format": "uint32",
      "minimum": 0
    },
    "v_degree": {
      "description": "Degree in the v parametric direction.",
      "type": "integer",
      "format": "uint32",
      "minimum": 0
    },
    "u_knots": {
      "description": "Full knot vector in u.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      }
    },
    "v_knots": {
      "description": "Full knot vector in v.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      }
    },
    "poles": {
      "description": "Control grid rows, with the surface's rational form.",
      "$ref": "#/$defs/NurbsPoleGrid"
    },
    "normal_reversed": {
      "description": "Whether the carrier's oriented normal is opposite `Pu × Pv`.",
      "type": "boolean"
    },
    "u_periodic": {
      "description": "Whether the surface is periodic in u.",
      "type": "boolean"
    },
    "v_periodic": {
      "description": "Whether the surface is periodic in v.",
      "type": "boolean"
    },
    "cache_fit_tolerance": {
      "description": "Fit tolerance of the source approximation cache, in model length units.",
      "$ref": "#/$defs/FitTolerance"
    }
  },
  "required": [
    "u_degree",
    "v_degree",
    "u_knots",
    "v_knots",
    "poles",
    "normal_reversed",
    "u_periodic",
    "v_periodic"
  ]
}
```

### `OffsetAsm`

```json
{
  "description": "Mutually exclusive pre-revision and revision-gated offset layouts.",
  "oneOf": [
    {
      "description": "Pre-revision record.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "legacy"
        },
        "u_sense": {
          "description": "ASM code of the U sense slot.",
          "type": "integer",
          "format": "int64"
        },
        "v_sense": {
          "description": "ASM code of the V sense slot.",
          "type": "integer",
          "format": "int64"
        },
        "flags": {
          "description": "Conditional flag sequence in its positional wire form.",
          "$ref": "#/$defs/LegacyExtensionFlags"
        },
        "cache": {
          "description": "Solved-cache fit contract this layout states itself.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "u_sense",
        "v_sense",
        "flags"
      ]
    },
    {
      "description": "Revision-gated record with the required four-boolean carrier run, whose\nfirst two booleans take the place of the sense codes.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "revision"
        },
        "form": {
          "description": "Revision-gated form whose carrier run is exactly four booleans.",
          "$ref": "#/$defs/RevisionSurfaceForm_FourFlags_Real"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "form"
      ]
    }
  ]
}
```

### `OffsetSide`

```json
{
  "description": "Orientation carrier of a planar curve offset.",
  "oneOf": [
    {
      "description": "Unit plane normal defining the positive offset side.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "plane_normal"
        },
        "normal": {
          "description": "Unit plane normal.",
          "$ref": "#/$defs/Vector3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "normal"
      ]
    },
    {
      "description": "Explicit offset direction, optionally constrained to a support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "direction"
        },
        "direction": {
          "description": "Nonzero offset direction.",
          "$ref": "#/$defs/Vector3"
        },
        "support": {
          "description": "Support surface within which the offset is measured.",
          "$ref": "#/$defs/SurfaceId"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "direction"
      ]
    }
  ]
}
```

### `ParametricSurfaceCurveFlags`

```json
{
  "description": "Two terminating flags carried only by a parametric surface curve.",
  "type": "object",
  "properties": {
    "flag": {
      "description": "Support-slot selector.",
      "type": "boolean"
    },
    "second_flag": {
      "description": "Optional later-revision terminating flag.",
      "type": "boolean"
    }
  },
  "additionalProperties": false,
  "required": [
    "flag"
  ]
}
```

### `PcurveGeometry`

```json
{
  "description": "The shape of a parameter-space (u, v) curve on a surface.",
  "oneOf": [
    {
      "description": "A straight line in parameter space.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "line"
        },
        "origin": {
          "description": "Parameter-space line origin.",
          "$ref": "#/$defs/Point2"
        },
        "direction": {
          "description": "Parameter-space line direction.",
          "$ref": "#/$defs/Point2"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "origin",
        "direction"
      ]
    },
    {
      "description": "Polar angle and axial coordinate of a first-order harmonic spatial curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "polar_harmonic"
        },
        "radial_center": {
          "description": "Constant radial coefficient.",
          "$ref": "#/$defs/Point2"
        },
        "radial_cos": {
          "description": "Cosine radial coefficient.",
          "$ref": "#/$defs/Point2"
        },
        "radial_sin": {
          "description": "Sine radial coefficient.",
          "$ref": "#/$defs/Point2"
        },
        "axial_origin": {
          "description": "Constant axial coefficient.",
          "type": "number",
          "format": "double"
        },
        "axial_cos": {
          "description": "Cosine axial coefficient.",
          "type": "number",
          "format": "double"
        },
        "axial_sin": {
          "description": "Sine axial coefficient.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "radial_center",
        "radial_cos",
        "radial_sin",
        "axial_origin",
        "axial_cos",
        "axial_sin"
      ]
    },
    {
      "description": "Polar angle and axial coordinate obtained from a rational NURBS vector.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "polar_nurbs"
        },
        "degree": {
          "description": "Polynomial degree.",
          "type": "integer",
          "format": "uint32",
          "minimum": 0
        },
        "knots": {
          "description": "Knots in parameter order, repeated by multiplicity.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          }
        },
        "poles": {
          "description": "Poles in parameter order.",
          "$ref": "#/$defs/PolarNurbsPoles"
        },
        "periodic": {
          "description": "Whether the NURBS parameterization is periodic.",
          "type": "boolean"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "degree",
        "knots",
        "poles",
        "periodic"
      ]
    },
    {
      "description": "Great-circle locus in a sphere's azimuth/latitude parameter chart.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "spherical_great_circle"
        },
        "azimuth_origin": {
          "description": "Azimuth at the parameter origin.",
          "type": "number",
          "format": "double"
        },
        "azimuth_rate": {
          "description": "Azimuth change for one unit of parameter.",
          "type": "number",
          "format": "double"
        },
        "plane_phase": {
          "description": "Phase of the great-circle plane.",
          "type": "number",
          "format": "double"
        },
        "plane_slope": {
          "description": "Slope of the great-circle plane.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "azimuth_origin",
        "azimuth_rate",
        "plane_phase",
        "plane_slope"
      ]
    },
    {
      "description": "Full circle in parameter space.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "circle"
        },
        "center": {
          "description": "Parameter-space circle center.",
          "$ref": "#/$defs/Point2"
        },
        "x_axis": {
          "description": "First parameter-space axis.",
          "$ref": "#/$defs/Point2"
        },
        "y_axis": {
          "description": "Second parameter-space axis.",
          "$ref": "#/$defs/Point2"
        },
        "radius": {
          "description": "Circle radius in parameter space.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "center",
        "x_axis",
        "y_axis",
        "radius"
      ]
    },
    {
      "description": "Full ellipse in parameter space.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "ellipse"
        },
        "center": {
          "description": "Parameter-space ellipse center.",
          "$ref": "#/$defs/Point2"
        },
        "x_axis": {
          "description": "First parameter-space axis.",
          "$ref": "#/$defs/Point2"
        },
        "y_axis": {
          "description": "Second parameter-space axis.",
          "$ref": "#/$defs/Point2"
        },
        "major_radius": {
          "description": "Major semiaxis radius in parameter space.",
          "type": "number",
          "format": "double"
        },
        "minor_radius": {
          "description": "Minor semiaxis radius in parameter space.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "center",
        "x_axis",
        "y_axis",
        "major_radius",
        "minor_radius"
      ]
    },
    {
      "description": "General first-order harmonic curve in parameter space.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "harmonic"
        },
        "center": {
          "description": "Constant parameter-space coefficient.",
          "$ref": "#/$defs/Point2"
        },
        "cosine": {
          "description": "Cosine parameter-space coefficient.",
          "$ref": "#/$defs/Point2"
        },
        "sine": {
          "description": "Sine parameter-space coefficient.",
          "$ref": "#/$defs/Point2"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "center",
        "cosine",
        "sine"
      ]
    },
    {
      "description": "Parabola in parameter space.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "parabola"
        },
        "vertex": {
          "description": "Parameter-space parabola vertex.",
          "$ref": "#/$defs/Point2"
        },
        "x_axis": {
          "description": "First parameter-space axis.",
          "$ref": "#/$defs/Point2"
        },
        "y_axis": {
          "description": "Second parameter-space axis.",
          "$ref": "#/$defs/Point2"
        },
        "focal_distance": {
          "description": "Distance from the vertex to the focus, in parameter space.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "vertex",
        "x_axis",
        "y_axis",
        "focal_distance"
      ]
    },
    {
      "description": "Hyperbola in parameter space.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "hyperbola"
        },
        "center": {
          "description": "Parameter-space hyperbola center.",
          "$ref": "#/$defs/Point2"
        },
        "x_axis": {
          "description": "First parameter-space axis.",
          "$ref": "#/$defs/Point2"
        },
        "y_axis": {
          "description": "Second parameter-space axis.",
          "$ref": "#/$defs/Point2"
        },
        "major_radius": {
          "description": "Transverse semiaxis radius in parameter space.",
          "type": "number",
          "format": "double"
        },
        "minor_radius": {
          "description": "Conjugate semiaxis radius in parameter space.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "center",
        "x_axis",
        "y_axis",
        "major_radius",
        "minor_radius"
      ]
    },
    {
      "description": "General first-order hyperbolic curve in parameter space.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "hyperbolic"
        },
        "center": {
          "description": "Constant parameter-space coefficient.",
          "$ref": "#/$defs/Point2"
        },
        "cosine": {
          "description": "Hyperbolic-cosine parameter-space coefficient.",
          "$ref": "#/$defs/Point2"
        },
        "sine": {
          "description": "Hyperbolic-sine parameter-space coefficient.",
          "$ref": "#/$defs/Point2"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "center",
        "cosine",
        "sine"
      ]
    },
    {
      "description": "A free-form NURBS curve in parameter space (control points are (u, v)).",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "nurbs"
        },
        "degree": {
          "description": "Polynomial degree.",
          "type": "integer",
          "format": "uint32",
          "minimum": 0
        },
        "knots": {
          "description": "Knots in parameter order, repeated by multiplicity.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          }
        },
        "poles": {
          "description": "Poles in parameter order.",
          "$ref": "#/$defs/PcurveNurbsPoles"
        },
        "periodic": {
          "description": "Whether the NURBS parameterization is periodic.",
          "type": "boolean"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "degree",
        "knots",
        "poles",
        "periodic"
      ]
    },
    {
      "description": "Affine replica of a parent pcurve in the same parameter space.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "transformed"
        },
        "basis": {
          "description": "Exact parent pcurve and its parameterization.",
          "$ref": "#/$defs/PcurveGeometry"
        },
        "transform": {
          "description": "Two-dimensional affine map from parent coordinates to replica coordinates.",
          "$ref": "#/$defs/Transform2"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "basis",
        "transform"
      ]
    },
    {
      "description": "Parameter restriction of an exact basis pcurve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "trimmed"
        },
        "parameter_range": {
          "description": "Native parameter interval retained from the basis.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "same_sense": {
          "description": "Whether the trim follows increasing basis parameters.",
          "type": "boolean"
        },
        "basis": {
          "description": "Curve this curve trims.",
          "$ref": "#/$defs/PcurveGeometry"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "parameter_range",
        "same_sense",
        "basis"
      ]
    },
    {
      "description": "Signed planar offset of an exact basis pcurve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "offset"
        },
        "distance": {
          "description": "Signed parameter-space offset distance.",
          "type": "number",
          "format": "double"
        },
        "basis": {
          "description": "Curve this curve is offset from.",
          "$ref": "#/$defs/PcurveGeometry"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "distance",
        "basis"
      ]
    }
  ]
}
```

### `PcurveNurbs`

```json
{
  "description": "Checked two-dimensional NURBS payload for pcurves and sketch curves.",
  "type": "object",
  "properties": {
    "degree": {
      "description": "Polynomial degree.",
      "type": "integer",
      "format": "uint32",
      "minimum": 0
    },
    "knots": {
      "description": "Knots in parameter order, repeated by multiplicity.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      }
    },
    "poles": {
      "description": "Poles in parameter order.",
      "$ref": "#/$defs/PcurveNurbsPoles"
    },
    "periodic": {
      "description": "Whether the NURBS parameterization is periodic.",
      "type": "boolean"
    }
  },
  "required": [
    "degree",
    "knots",
    "poles",
    "periodic"
  ]
}
```

### `PcurveNurbsPoles`

```json
{
  "description": "The poles of a parameter-space NURBS curve.",
  "oneOf": [
    {
      "description": "A polynomial pcurve: its poles carry no weight.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "polynomial"
        },
        "points": {
          "description": "Poles in parameter order.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Point2"
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "points"
      ]
    },
    {
      "description": "A rational pcurve: every pole carries its weight.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "rational"
        },
        "points": {
          "description": "Pole rows in parameter order.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/WeightedPole2"
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "points"
      ]
    }
  ]
}
```

### `Point2`

```json
{
  "description": "A point in 2D surface parameter (u, v) space.",
  "type": "object",
  "properties": {
    "u": {
      "description": "U parameter.",
      "type": "number",
      "format": "double"
    },
    "v": {
      "description": "V parameter.",
      "type": "number",
      "format": "double"
    }
  },
  "additionalProperties": false,
  "required": [
    "u",
    "v"
  ]
}
```

### `Point3`

```json
{
  "description": "A point in 3D model space, in the document's length unit.",
  "type": "object",
  "properties": {
    "x": {
      "description": "X coordinate.",
      "type": "number",
      "format": "double"
    },
    "y": {
      "description": "Y coordinate.",
      "type": "number",
      "format": "double"
    },
    "z": {
      "description": "Z coordinate.",
      "type": "number",
      "format": "double"
    }
  },
  "additionalProperties": false,
  "required": [
    "x",
    "y",
    "z"
  ]
}
```

### `Point3NonEmptyMembers`

```json
{
  "description": "A nonempty sequence of members in source order.\n\nThe members stay contiguous: the sequence is read through slice patterns\nand slice methods. The mint refuses an empty list, `push` only grows, and\n`DerefMut` hands out `&mut [T]`, which cannot shorten the sequence, so no\nreader has to ask whether a member is there.",
  "type": "array",
  "items": {
    "$ref": "#/$defs/Point3"
  },
  "minItems": 1
}
```

### `PolarNurbsPole`

```json
{
  "description": "One paired radial and axial pole of a polar parameter-space NURBS.",
  "type": "object",
  "properties": {
    "radial": {
      "description": "Euclidean radial-plane pole.",
      "$ref": "#/$defs/Point2"
    },
    "axial": {
      "description": "Axial pole value.",
      "type": "number",
      "format": "double"
    }
  },
  "additionalProperties": false,
  "required": [
    "radial",
    "axial"
  ]
}
```

### `PolarNurbsPoles`

```json
{
  "description": "The poles of a polar parameter-space NURBS curve.",
  "oneOf": [
    {
      "description": "A polynomial polar curve: its poles carry no weight.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "polynomial"
        },
        "poles": {
          "description": "Poles in parameter order.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/PolarNurbsPole"
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "poles"
      ]
    },
    {
      "description": "A rational polar curve: every pole carries its weight.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "rational"
        },
        "poles": {
          "description": "Pole rows in parameter order.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/WeightedPolarNurbsPole"
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "poles"
      ]
    }
  ]
}
```

### `PolygonalSurface`

```json
{
  "description": "Source-native polygonal surface. `chordal_deflection` is the source's\nchordal error bound, absent when the source states none.",
  "type": "object",
  "properties": {
    "vertices": {
      "description": "Polygon vertices in source order.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/Point3"
      }
    },
    "triangles": {
      "description": "Vertex indexes of each triangle, in source order.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "integer",
          "format": "uint32",
          "minimum": 0
        },
        "minItems": 3,
        "maxItems": 3
      }
    },
    "chordal_deflection": {
      "description": "Maximum chordal deviation recorded by the source. Absent when the\nsource states none.",
      "type": "number",
      "format": "double"
    }
  },
  "required": [
    "vertices",
    "triangles"
  ]
}
```

### `PolylineSamples`

```json
{
  "description": "The samples of a polyline, with or without source parameters.\n\nA parameterized polyline carries one parameter per sample in the sample\nrow, so a parameter list that does not match the sample count has no\nspelling.",
  "oneOf": [
    {
      "description": "Samples the source did not parameterize.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "unparameterized"
        },
        "points": {
          "description": "Ordered model-space samples.",
          "$ref": "#/$defs/Point3NonEmptyMembers"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "points"
      ]
    },
    {
      "description": "Samples the source parameterized.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "parameterized"
        },
        "vertices": {
          "description": "Ordered samples, each with its source parameter.",
          "$ref": "#/$defs/PolylineVertexNonEmptyMembers"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "vertices"
      ]
    }
  ]
}
```

### `PolylineVertex`

```json
{
  "description": "One polyline sample with the source parameter recorded at it.",
  "type": "object",
  "properties": {
    "parameter": {
      "description": "Source parameter at this sample.",
      "type": "number",
      "format": "double"
    },
    "point": {
      "description": "Model-space sample.",
      "$ref": "#/$defs/Point3"
    }
  },
  "additionalProperties": false,
  "required": [
    "parameter",
    "point"
  ]
}
```

### `PolylineVertexNonEmptyMembers`

```json
{
  "description": "A nonempty sequence of members in source order.\n\nThe members stay contiguous: the sequence is read through slice patterns\nand slice methods. The mint refuses an empty list, `push` only grows, and\n`DerefMut` hands out `&mut [T]`, which cannot shorten the sequence, so no\nreader has to ask whether a member is there.",
  "type": "array",
  "items": {
    "$ref": "#/$defs/PolylineVertex"
  },
  "minItems": 1
}
```

### `PositiveI64`

```json
{
  "description": "A positive value in a native signed 64-bit integer lane.",
  "type": "integer",
  "format": "int64"
}
```

### `ProceduralCurveDefinition`

```json
{
  "description": "Neutral semantics for a procedural curve.",
  "oneOf": [
    {
      "description": "An exact native intcurve whose solved NURBS cache is authoritative.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "exact"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "required": [
        "kind"
      ]
    },
    {
      "description": "Curve defined by recursive native law formulas.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "law"
        },
        "context": {
          "description": "Shared support surfaces, UV curves, interval, and discontinuities.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "version": {
          "description": "Version-stamped serializer form, absent for the legacy layout.",
          "$ref": "#/$defs/LawCurveVersionForm"
        },
        "extension": {
          "description": "Native ASM extension integer.",
          "type": "integer",
          "format": "int64"
        },
        "primary": {
          "description": "Primary recursive law formula.",
          "$ref": "#/$defs/LawFormula"
        },
        "additional": {
          "description": "Counted additional recursive law formulas.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/LawFormula"
          }
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "required": [
        "kind",
        "context",
        "extension",
        "primary",
        "additional"
      ]
    },
    {
      "description": "Ordered compound of native child curves with construction parameters.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "compound"
        },
        "parameters": {
          "description": "Finite leading and per-component construction parameters.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          }
        },
        "components": {
          "description": "Component curves in construction order.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/CompoundComponent_CurveId"
          }
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "parameters",
        "components"
      ]
    },
    {
      "description": "Circular or conical helix around an axis.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "helix"
        },
        "angle_range": {
          "description": "Native helix angle interval.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "center": {
          "description": "Helix center in model space.",
          "$ref": "#/$defs/Point3"
        },
        "major": {
          "description": "Major radial axis vector.",
          "$ref": "#/$defs/Vector3"
        },
        "minor": {
          "description": "Minor radial axis vector.",
          "$ref": "#/$defs/Vector3"
        },
        "pitch": {
          "description": "Axial advance of one turn, as a vector.",
          "$ref": "#/$defs/Vector3"
        },
        "apex_factor": {
          "description": "Native apex taper factor.",
          "type": "number",
          "format": "double"
        },
        "axis": {
          "description": "Helix axis direction.",
          "$ref": "#/$defs/Vector3"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "angle_range",
        "center",
        "major",
        "minor",
        "pitch",
        "apex_factor",
        "axis"
      ]
    },
    {
      "description": "Intersection of two support surfaces.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "intersection"
        },
        "context": {
          "description": "Shared surfaces, UV curves, interval, and discontinuity metadata.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "asm": {
          "description": "ASM record fields, absent when the source states none. A cache-first\nform excludes `cache`.",
          "$ref": "#/$defs/IntersectionAsm"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "required": [
        "kind",
        "context"
      ]
    },
    {
      "description": "Tolerance-bounded intersection relation selected by topology endpoints.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "tolerant_intersection"
        },
        "construction": {
          "description": "Distinct supports and finite endpoint bounds.",
          "$ref": "#/$defs/TolerantIntersectionConstruction"
        },
        "parameterization": {
          "description": "Atomic neutral parameterization established by validated support charts.",
          "$ref": "#/$defs/TolerantIntersectionParameterization"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Intersection constrained by a third ordered support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "three_surface_intersection"
        },
        "context": {
          "description": "Shared support surfaces, UV curves, interval, and discontinuity arrays.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "selector": {
          "description": "Native branch selector code.",
          "type": "integer",
          "format": "int64"
        },
        "third": {
          "description": "Third support side of the intersection.",
          "$ref": "#/$defs/IntcurveSupportSide"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "context",
        "selector",
        "third"
      ]
    },
    {
      "description": "Surface-related curve. An ASM record fills the family's cache-first tail.\nA fit tolerance stated apart from that record is the scalar.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "surface_curve"
        },
        "family": {
          "description": "Native family, support context, and optional ASM cache-first tail.",
          "$ref": "#/$defs/SurfaceCurveFamily"
        },
        "fit_tolerance": {
          "description": "Fit tolerance of a solved cache, absent when the source states none\nand absent when `family` holds a cache-first tail.",
          "$ref": "#/$defs/FitTolerance"
        }
      },
      "required": [
        "kind",
        "family"
      ]
    },
    {
      "description": "Silhouette of a cast surface in a light direction.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "silhouette"
        },
        "context": {
          "description": "Shared first two support pairs.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "silhouette": {
          "description": "Standard, parametric, or taper silhouette semantics.",
          "$ref": "#/$defs/SilhouetteKind"
        },
        "cast_surface": {
          "description": "Surface whose silhouette is constructed.",
          "$ref": "#/$defs/SurfaceId"
        },
        "light_direction": {
          "description": "Native model-space light direction.",
          "$ref": "#/$defs/Vector3"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "context",
        "silhouette",
        "cast_surface",
        "light_direction"
      ]
    },
    {
      "description": "Curve offset relative to a surface parameterization.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "surface_offset"
        },
        "context": {
          "description": "Shared first two support pairs.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "discontinuity_flag": {
          "description": "Native boolean following the discontinuity arrays.",
          "type": "boolean"
        },
        "base_u_range": {
          "description": "Native U interval on the base surface.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "base_v_range": {
          "description": "Native V interval on the base surface.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "base": {
          "description": "Embedded base curve.",
          "$ref": "#/$defs/CurveId"
        },
        "base_range": {
          "description": "Native interval on `base`.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "base_endpoints": {
          "description": "Optional parameter endpoints following the embedded base curve in\nthe cache-first layout.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "cache": {
          "description": "Cache contract: the cache-first shared-context fields, or the legacy\nsolved-cache tolerance the context-first layout states instead.\nAbsent: it states neither.",
          "$ref": "#/$defs/CacheContract_CacheFirstCurveForm"
        },
        "distance": {
          "description": "Signed model-space offset distance.",
          "type": "number",
          "format": "double"
        },
        "shift": {
          "description": "Native unscaled parameter shift.",
          "type": "number",
          "format": "double"
        },
        "scale": {
          "description": "Native unscaled parameter scale.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "context",
        "discontinuity_flag",
        "base_u_range",
        "base_v_range",
        "base",
        "base_range",
        "base_endpoints",
        "distance",
        "shift",
        "scale"
      ]
    },
    {
      "description": "Blend spring guide between two support sides.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "spring"
        },
        "layout": {
          "description": "Native spring record layout.",
          "$ref": "#/$defs/SpringLayout"
        },
        "direction": {
          "description": "Native direction code.",
          "type": "integer",
          "format": "int64"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "layout",
        "direction"
      ]
    },
    {
      "description": "Deformation of an embedded source curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "deformable"
        },
        "context": {
          "description": "Shared cache-first support context.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "cache_first": {
          "description": "Cache-first serializer fields surrounding the solved curve cache.",
          "$ref": "#/$defs/CacheFirstCurveForm"
        },
        "source": {
          "description": "Curve being deformed or its unresolved native reference.",
          "$ref": "#/$defs/DeformableCurveSource"
        },
        "source_parameter_range": {
          "description": "Optional native bounds following the source curve.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "data": {
          "description": "Discriminator-specific deformation payload.",
          "$ref": "#/$defs/DeformableCurveData"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "context",
        "cache_first",
        "source",
        "source_parameter_range",
        "data"
      ]
    },
    {
      "description": "Projection of a source curve onto a support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "projection"
        },
        "context": {
          "description": "Shared support surfaces, UV curves, interval, and discontinuity arrays.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "discontinuity_flag": {
          "description": "Native boolean following the discontinuity arrays.",
          "type": "boolean"
        },
        "source": {
          "description": "Curve being projected.",
          "$ref": "#/$defs/CurveId"
        },
        "tail": {
          "description": "Native projection tail.",
          "$ref": "#/$defs/ProjectionTail"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "context",
        "discontinuity_flag",
        "source",
        "tail"
      ]
    },
    {
      "description": "Offset from a source curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "offset"
        },
        "source": {
          "description": "Curve this curve is offset from.",
          "$ref": "#/$defs/CurveId"
        },
        "distance": {
          "description": "Signed offset distance, in document length units.",
          "type": "number",
          "format": "double"
        },
        "side": {
          "description": "Exclusive plane-normal or explicit-direction carrier.",
          "$ref": "#/$defs/OffsetSide"
        },
        "range": {
          "description": "Retained parameter range, with its distance law when variable.",
          "$ref": "#/$defs/CurveOffsetRange"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "source",
        "distance",
        "side"
      ]
    },
    {
      "description": "Free-space 3D offset using a reference direction.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "spatial_offset"
        },
        "source": {
          "description": "Curve being offset.",
          "$ref": "#/$defs/CurveId"
        },
        "distance": {
          "description": "Signed offset distance.",
          "type": "number",
          "format": "double"
        },
        "reference_direction": {
          "description": "Reference direction controlling the offset frame.",
          "$ref": "#/$defs/Vector3"
        },
        "self_intersect": {
          "description": "Whether the source classifies the result as self-intersecting.",
          "type": "boolean",
          "default": null
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "source",
        "distance",
        "reference_direction"
      ]
    },
    {
      "description": "Intersection of two surfaces after applying independent signed offsets.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "two_sided_offset"
        },
        "context": {
          "description": "Shared surfaces, UV curves, interval, and discontinuity metadata.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "discontinuity_flag": {
          "description": "Native boolean following the discontinuity arrays.",
          "type": "boolean"
        },
        "offsets": {
          "description": "Signed offset distance for each support side, in document length units.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "context",
        "discontinuity_flag",
        "offsets"
      ]
    },
    {
      "description": "Free-space vector offset of a source curve over a parameter interval.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "vector_offset"
        },
        "source": {
          "description": "Curve being offset.",
          "$ref": "#/$defs/CurveId"
        },
        "parameter_range": {
          "description": "Native parameter interval on the source curve.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "offset": {
          "description": "Model-space offset vector.",
          "$ref": "#/$defs/Vector3"
        },
        "roles": {
          "description": "Integer codes attached to the two native roles.",
          "$ref": "#/$defs/VectorOffsetRoles"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "source",
        "parameter_range",
        "offset",
        "roles"
      ]
    },
    {
      "description": "A parameter sub-range of a parent curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "subset"
        },
        "source": {
          "description": "Parent curve being restricted.",
          "$ref": "#/$defs/CurveId"
        },
        "parameter_range": {
          "description": "Native parameter interval retained from the parent.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "sense": {
          "description": "Whether the subset follows increasing parent parameters.",
          "type": "boolean"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "source",
        "parameter_range",
        "sense"
      ]
    },
    {
      "description": "Affine replica of a curve carrier, retaining the parent curve's\nparameter range and parameterization.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "replica"
        },
        "source": {
          "description": "Curve being replicated.",
          "$ref": "#/$defs/CurveId"
        },
        "transform": {
          "description": "Affine map from the parent curve coordinates to this curve.",
          "$ref": "#/$defs/Transform"
        }
      },
      "required": [
        "kind",
        "source",
        "transform"
      ]
    },
    {
      "description": "Spine or center curve of a blend surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "blend_spine"
        },
        "blend_surface": {
          "description": "The blend surface this curve is the spine of, when known.",
          "$ref": "#/$defs/SurfaceId"
        }
      },
      "required": [
        "kind"
      ]
    },
    {
      "description": "Preserved construction without a neutral interpretation.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "unknown"
        },
        "native_kind": {
          "description": "Source construction-family discriminator, when known.",
          "type": "string"
        },
        "record": {
          "description": "Reference to the preserved raw source record, when retained.",
          "$ref": "#/$defs/UnknownId"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "required": [
        "kind"
      ]
    }
  ]
}
```

### `ProceduralSurfaceDefinition`

```json
{
  "description": "Neutral semantics for a procedural surface.",
  "oneOf": [
    {
      "description": "Exact native NURBS surface with retained parameter fields.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "exact"
        },
        "parameter_ranges": {
          "description": "Active U and V parameter rectangle of the spline, each an ordered\n`[lo, hi]` pair. Absent where `asm` is a revision record, which states\nits own intervals; required elsewhere.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            },
            "minItems": 2,
            "maxItems": 2
          },
          "minItems": 2,
          "maxItems": 2
        },
        "cache": {
          "description": "Solved-cache fit contract stated apart from an ASM record.",
          "$ref": "#/$defs/LegacyCache"
        },
        "asm": {
          "description": "ASM exact-spline record, when a reader took one.",
          "$ref": "#/$defs/ExactSpline"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Ordered native compound of a solved surface and component surfaces.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "compound"
        },
        "components": {
          "description": "Component surfaces in construction order.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/CompoundComponent_SurfaceId"
          }
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "components"
      ]
    },
    {
      "description": "Exact rectangular restriction of an embedded support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "sub_surface"
        },
        "support": {
          "description": "Embedded support surface whose parameterization is retained.",
          "$ref": "#/$defs/SurfaceId"
        },
        "parameter_ranges": {
          "description": "Finite U and V parameter intervals, each with its endpoints in stored order.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            },
            "minItems": 2,
            "maxItems": 2
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "support",
        "parameter_ranges"
      ]
    },
    {
      "description": "Taper of a support surface around a reference curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "taper"
        },
        "support": {
          "description": "Base surface being tapered.",
          "$ref": "#/$defs/SurfaceId"
        },
        "reference": {
          "description": "Reference curve on the support.",
          "$ref": "#/$defs/CurveId"
        },
        "pcurve": {
          "description": "UV curve on the support, absent for `nullbs`.",
          "$ref": "#/$defs/PcurveGeometry"
        },
        "parameter": {
          "description": "Native taper parameter or draft magnitude.",
          "type": "number",
          "format": "double"
        },
        "taper": {
          "description": "Subtype-specific taper tail.",
          "$ref": "#/$defs/TaperSurfaceKind"
        },
        "cache": {
          "description": "Cache contract: the revision-gated form, or the legacy\nsolved-cache tolerance this construction states instead. Absent: it\nstates neither.",
          "$ref": "#/$defs/CacheContract_RevisionSurfaceForm_VariableFlags_Real"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "support",
        "reference",
        "parameter",
        "taper"
      ]
    },
    {
      "description": "Native loft defined by two section graphs and an ASM loft record.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "loft"
        },
        "sections": {
          "description": "The two loft sections.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/LoftSection"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "layout": {
          "description": "ASM loft record.",
          "$ref": "#/$defs/LoftLayout"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "sections",
        "layout"
      ]
    },
    {
      "description": "Native compound-loft construction.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "compound_loft"
        },
        "construction": {
          "description": "Compound loft construction.",
          "$ref": "#/$defs/CompoundLoftConstruction"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Revision-gated compound-loft construction.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "revision_compound_loft"
        },
        "construction": {
          "description": "Complete native revision-gated compound-loft graph.",
          "$ref": "#/$defs/RevisionCompoundLoftConstruction"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Native scaled compound-loft construction.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "scaled_compound_loft"
        },
        "construction": {
          "description": "Scaled compound loft construction.",
          "$ref": "#/$defs/ScaledCompoundLoftConstruction"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Native skinned spline surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "skin"
        },
        "construction": {
          "description": "Skin surface construction.",
          "$ref": "#/$defs/SkinSurfaceConstruction"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Revision-integer skinned spline surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "revision_skin"
        },
        "construction": {
          "description": "Complete native revision-integer skin graph.",
          "$ref": "#/$defs/RevisionSkinConstruction"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Native surface defined by recursive law formulas.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "law"
        },
        "construction": {
          "description": "Law surface construction.",
          "$ref": "#/$defs/LawSurfaceConstruction"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Native curve-network spline surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "net"
        },
        "construction": {
          "description": "Net surface construction.",
          "$ref": "#/$defs/NetSurfaceConstruction"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Native curvature-continuous two-sided blend.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "g2_blend"
        },
        "construction": {
          "description": "G2 blend construction.",
          "$ref": "#/$defs/G2BlendConstruction"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Revision-gated curvature-continuous blend in the variable-blend side\nlayout.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "revision_g2_blend"
        },
        "construction": {
          "description": "Complete native revision-gated G2 construction graph.",
          "$ref": "#/$defs/RevisionG2BlendConstruction"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Native variable-radius two-sided blend.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "variable_blend"
        },
        "construction": {
          "description": "Variable blend construction.",
          "$ref": "#/$defs/VariableBlendConstruction"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Native vertex-blend patch.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "vertex_blend"
        },
        "construction": {
          "description": "Vertex blend construction.",
          "$ref": "#/$defs/VertexBlendConstruction"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Translation of a directrix along a direction.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "extrusion"
        },
        "directrix": {
          "description": "Curve swept along `direction` to form the surface.",
          "$ref": "#/$defs/CurveId"
        },
        "parameter_interval": {
          "description": "Native source directrix parameter interval, when carried by the\nsource. The neutral surface-carrier interval is in\n`ProceduralSurface::record_bounds`.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "direction": {
          "description": "Length-bearing sweep direction, in document length units.",
          "$ref": "#/$defs/Vector3"
        },
        "native_position": {
          "description": "Native model-space position following the sweep direction, when carried.",
          "$ref": "#/$defs/Point3"
        },
        "cache": {
          "description": "Cache contract: the revision-gated form, or the legacy\nsolved-cache tolerance this construction states instead. Absent: it\nstates neither.\nThe directrix parameter interval is `parameter_interval`.",
          "$ref": "#/$defs/CacheContract_RevisionSurfaceForm_VariableFlags_Real"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "directrix",
        "direction"
      ]
    },
    {
      "description": "Unbounded linear sweep of a directrix.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "linear_sweep"
        },
        "directrix": {
          "description": "Curve swept along `direction`.",
          "$ref": "#/$defs/CurveId"
        },
        "direction": {
          "description": "Length-bearing sweep vector.",
          "$ref": "#/$defs/Vector3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "directrix",
        "direction"
      ]
    },
    {
      "description": "Revolution of a directrix about an axis.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "revolution"
        },
        "directrix": {
          "description": "Curve revolved about the axis to form the surface.",
          "$ref": "#/$defs/CurveId"
        },
        "axis_origin": {
          "description": "A point on the revolution axis, with finite coordinates.",
          "$ref": "#/$defs/Point3"
        },
        "axis_direction": {
          "description": "Direction of the revolution axis, with norm within `1e-9` of one.",
          "$ref": "#/$defs/Vector3"
        },
        "angular_interval": {
          "description": "Angular start and end parameters, in radians.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "angular_parameter_interval": {
          "description": "Surface-parameter interval that maps affinely to\n`angular_interval`. Absence means the surface parameter is already\nthe revolution angle in radians.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "parameter_interval": {
          "description": "Native source directrix parameter start and end values, when\ncarried by the source representation. The neutral surface-carrier\ninterval is in `ProceduralSurface::record_bounds`.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "transposed": {
          "description": "Whether the first surface parameter turns about the axis and the second\nruns along the directrix. When false, the first runs along the\ndirectrix.",
          "type": "boolean"
        },
        "cache": {
          "description": "Cache contract: the revision-gated form, or the legacy\nsolved-cache tolerance this construction states instead. Absent: it\nstates neither.\nThe profile curve's optional endpoints are `reference_endpoints`.",
          "$ref": "#/$defs/CacheContract_RevisionSurfaceForm_VariableFlags_Real"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "directrix",
        "axis_origin",
        "axis_direction",
        "angular_interval",
        "transposed"
      ]
    },
    {
      "description": "Full revolution of a directrix about an axis.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "axis_revolution"
        },
        "directrix": {
          "description": "Curve revolved about the axis.",
          "$ref": "#/$defs/CurveId"
        },
        "axis_origin": {
          "description": "Point on the revolution axis.",
          "$ref": "#/$defs/Point3"
        },
        "axis_direction": {
          "description": "Unit revolution-axis direction.",
          "$ref": "#/$defs/Vector3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "directrix",
        "axis_origin",
        "axis_direction"
      ]
    },
    {
      "description": "Sum of two ordered curves from a base point.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "sum"
        },
        "first": {
          "description": "First curve, varying in the first surface parameter.",
          "$ref": "#/$defs/CurveId"
        },
        "second": {
          "description": "Second curve, varying in the second surface parameter.",
          "$ref": "#/$defs/CurveId"
        },
        "basepoint": {
          "description": "Surface base point.",
          "$ref": "#/$defs/Vector3"
        },
        "cache": {
          "description": "Cache contract: the revision-gated form, or the legacy\nsolved-cache tolerance this construction states instead. Absent: it\nstates neither.",
          "$ref": "#/$defs/CacheContract_RevisionSurfaceForm_VariableFlags_Real"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "first",
        "second",
        "basepoint"
      ]
    },
    {
      "description": "Sweep of a profile along a spine.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "sweep"
        },
        "profile": {
          "description": "Curve swept along the spine.",
          "$ref": "#/$defs/CurveId"
        },
        "spine": {
          "description": "Curve the profile follows.",
          "$ref": "#/$defs/CurveId"
        },
        "native": {
          "description": "Native sweep construction, when the source carries one.",
          "$ref": "#/$defs/SweepSurfaceConstruction"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "profile",
        "spine"
      ]
    },
    {
      "description": "T-spline face with its shared subtransform program.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "t_spline"
        },
        "construction": {
          "description": "Complete native T-spline wrapper construction.",
          "$ref": "#/$defs/TSplineSurfaceConstruction"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Surface generated along an inline circular or linear helix path.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "helix"
        },
        "construction": {
          "description": "Complete native helix-surface construction.",
          "$ref": "#/$defs/HelixSurfaceConstruction"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Native deformable spline surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "deformable"
        },
        "construction": {
          "description": "Deformable surface construction.",
          "$ref": "#/$defs/DeformableSurfaceConstruction"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "construction"
      ]
    },
    {
      "description": "Offset from a support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "offset"
        },
        "support": {
          "description": "Surface this surface is offset from.",
          "$ref": "#/$defs/SurfaceId"
        },
        "distance": {
          "description": "Signed offset distance, in document length units.",
          "type": "number",
          "format": "double"
        },
        "linear_support_extension": {
          "description": "Whether a B-spline support continues outside its active knot rectangle\nin its boundary tangent planes. `true`: each parameter outside the\nrectangle is clamped to the nearest boundary value, and the support is\n`S(u, v) = S(uc, vc) + (u - uc) Su(uc, vc) + (v - vc) Sv(uc, vc)` with\nthe normal of `(uc, vc)`. `false`: the source states that the support\ndoes not continue. Absent: the source states neither.",
          "type": "boolean"
        },
        "cache": {
          "description": "Solved-cache fit contract stated apart from an ASM offset record.",
          "$ref": "#/$defs/LegacyCache"
        },
        "asm": {
          "description": "ASM offset record, when a reader took one.",
          "$ref": "#/$defs/OffsetAsm"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "support",
        "distance"
      ]
    },
    {
      "description": "Rectangular parameter sub-range of a support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "subset"
        },
        "support": {
          "description": "Surface being restricted.",
          "$ref": "#/$defs/SurfaceId"
        },
        "parameter_ranges": {
          "description": "U and V parameter endpoints in the support parameterization.\n\nThe endpoint order is significant for cyclic and reversed\ntrims. A producer that does not carry direction metadata may\nleave the sense fields absent and use increasing endpoints.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            },
            "minItems": 2,
            "maxItems": 2
          },
          "minItems": 2,
          "maxItems": 2
        },
        "u_sense": {
          "description": "Whether the trimmed surface U direction agrees with the support.",
          "type": "boolean"
        },
        "v_sense": {
          "description": "Whether the trimmed surface V direction agrees with the support.",
          "type": "boolean"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "default": null,
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "support",
        "parameter_ranges"
      ]
    },
    {
      "description": "Affine replica of a surface carrier, retaining the parent surface\nconstruction and its parameter domain.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "replica"
        },
        "source": {
          "description": "Surface being replicated.",
          "$ref": "#/$defs/SurfaceId"
        },
        "transform": {
          "description": "Affine map from the parent surface coordinates to this surface.",
          "$ref": "#/$defs/Transform"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "source",
        "transform"
      ]
    },
    {
      "description": "Parallel offset from a support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "parallel_offset"
        },
        "support": {
          "description": "Surface being offset.",
          "$ref": "#/$defs/SurfaceId"
        },
        "distance": {
          "description": "Signed offset distance.",
          "type": "number",
          "format": "double"
        },
        "self_intersect": {
          "description": "Whether the source classifies the result as self-intersecting.",
          "type": "boolean",
          "default": null
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "support",
        "distance"
      ]
    },
    {
      "description": "Self-intersecting torus with an explicitly selected outer or inner sheet.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "degenerate_torus"
        },
        "select_outer": {
          "description": "Whether the outer sheet is selected at the self-intersection.",
          "type": "boolean"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "select_outer"
      ]
    },
    {
      "description": "Surface domain bounded by ordered curves on a supporting surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "curve_bounded"
        },
        "support": {
          "description": "Supporting surface whose parameterization defines the domain.",
          "$ref": "#/$defs/SurfaceId"
        },
        "boundaries": {
          "description": "Boundary curves on the support.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/CurveId"
          }
        },
        "boundary_pcurves": {
          "description": "Parameter-space carriers used by surface-curve boundary segments.\n\nThese are separate from `boundaries`: one STEP surface curve can\ncarry both a model-space curve and pcurves on the support surface.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/PcurveId"
          }
        },
        "implicit_outer": {
          "description": "Whether the support's natural outer boundary is implicit.",
          "type": "boolean"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "support",
        "boundaries",
        "boundary_pcurves",
        "implicit_outer"
      ]
    },
    {
      "description": "Ruled surface joining two directrices.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "ruled"
        },
        "first": {
          "description": "First bounding curve of the ruled surface.",
          "$ref": "#/$defs/CurveId"
        },
        "second": {
          "description": "Second bounding curve of the ruled surface.",
          "$ref": "#/$defs/CurveId"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "first",
        "second"
      ]
    },
    {
      "description": "Rolling-ball or law-driven blend between two support surfaces.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "blend"
        },
        "supports": {
          "description": "Blend support sides.",
          "type": "array",
          "items": {
            "anyOf": [
              {
                "$ref": "#/$defs/BlendSupport"
              },
              {
                "type": "null"
              }
            ]
          },
          "minItems": 2,
          "maxItems": 2
        },
        "spine": {
          "description": "Spine curve, when the source resolves one.",
          "$ref": "#/$defs/CurveId"
        },
        "radius": {
          "description": "Blend radius law.",
          "$ref": "#/$defs/BlendRadiusLaw"
        },
        "cross_section": {
          "description": "Blend cross-section form.",
          "$ref": "#/$defs/BlendCrossSection"
        },
        "cache": {
          "description": "Cache contract: the native rolling-ball construction, which states its\nown cache form, or the legacy solved-cache tolerance stated instead.\nAbsent: it states neither.",
          "$ref": "#/$defs/CacheContract_RollingBallConstruction"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "supports",
        "radius",
        "cross_section"
      ]
    },
    {
      "description": "Rolling-ball surface defined by aligned quintic value/derivative jets.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "rolling_ball_jet"
        },
        "degree": {
          "description": "Polynomial degree of each scalar channel.",
          "type": "integer",
          "format": "uint32",
          "minimum": 0
        },
        "stations": {
          "description": "Ordered station data.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/RollingBallJetStation"
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "degree",
        "stations"
      ]
    },
    {
      "description": "Preserved construction without a neutral interpretation.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "unknown"
        },
        "record": {
          "description": "Reference to the preserved raw source record, when retained.",
          "$ref": "#/$defs/UnknownId"
        },
        "cache": {
          "description": "Solved-cache fit contract this construction states itself.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    }
  ]
}
```

### `ProjectionRole`

```json
{
  "description": "Support selected by a ranged projection tail.",
  "oneOf": [
    {
      "description": "First support surface.",
      "type": "string",
      "const": "surf1"
    },
    {
      "description": "Second support surface.",
      "type": "string",
      "const": "surf2"
    }
  ]
}
```

### `ProjectionTail`

```json
{
  "description": "Mutually exclusive tail forms of a native projected intcurve.",
  "oneOf": [
    {
      "description": "The ASM flag is followed immediately by the subtype close.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "early_close"
        },
        "flag": {
          "description": "Native ASM projection flag.",
          "type": "boolean"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "flag"
      ]
    },
    {
      "description": "The ASM flag is followed by a retained source interval and role text.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "ranged"
        },
        "flag": {
          "description": "Native ASM projection flag.",
          "type": "boolean"
        },
        "parameter_range": {
          "description": "Native parameter interval on the projected source curve.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "role": {
          "description": "Projection support role.",
          "$ref": "#/$defs/ProjectionRole"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "flag",
        "parameter_range",
        "role"
      ]
    }
  ]
}
```

### `RevisionCacheForm_CacheFirstCurveParameterization`

```json
{
  "description": "Mutually exclusive payloads of a revision-gated approximation cache.",
  "oneOf": [
    {
      "description": "A solved cache followed by its carrier-specific cache contract.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "solved_cache"
        },
        "fit_tolerance": {
          "description": "Carrier-specific solved-cache contract.",
          "$ref": "#/$defs/FitTolerance"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "fit_tolerance"
      ]
    },
    {
      "description": "Parameterization stored in place of a solved cache.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "parameterization"
        },
        "interval": {
          "description": "Curve interval, an ordered `[lo, hi]` pair of optional bounds. `None` is\na false bound-presence flag.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "closed_form": {
          "description": "Closed-form enum following the interval.",
          "type": "integer",
          "format": "int64"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "interval",
        "closed_form"
      ]
    }
  ]
}
```

### `RevisionCacheForm_RevisionSurfaceParameterization`

```json
{
  "description": "Mutually exclusive payloads of a revision-gated approximation cache.",
  "oneOf": [
    {
      "description": "A solved cache followed by its carrier-specific cache contract.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "solved_cache"
        },
        "fit_tolerance": {
          "description": "Carrier-specific solved-cache contract.",
          "$ref": "#/$defs/FitTolerance"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "fit_tolerance"
      ]
    },
    {
      "description": "Parameterization stored in place of a solved cache.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "parameterization"
        },
        "u_interval": {
          "description": "U parameter interval, an ordered `[lo, hi]` pair of optional bounds.\n`None` is a false bound-presence flag.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "v_interval": {
          "description": "V parameter interval, an ordered `[lo, hi]` pair of optional bounds.\n`None` is a false bound-presence flag.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "u_closure": {
          "description": "U closure enum.",
          "type": "integer",
          "format": "int64"
        },
        "v_closure": {
          "description": "V closure enum.",
          "type": "integer",
          "format": "int64"
        },
        "u_singularity": {
          "description": "U singularity enum.",
          "type": "integer",
          "format": "int64"
        },
        "v_singularity": {
          "description": "V singularity enum.",
          "type": "integer",
          "format": "int64"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "u_interval",
        "v_interval",
        "u_closure",
        "v_closure",
        "u_singularity",
        "v_singularity"
      ]
    }
  ]
}
```

### `RevisionCompoundLoftConstruction`

```json
{
  "description": "Complete native revision-gated `cl_loft_spl_sur` construction. The\nrevision layout is cache-first: the revision integer and shared\nrevision-gated surface tail precede the construction fields.",
  "type": "object",
  "properties": {
    "revision": {
      "description": "Positive serializer-revision integer following the subtype name.",
      "$ref": "#/$defs/PositiveI64"
    },
    "cache": {
      "description": "Approximation-cache form selected by the shared tail enum.",
      "$ref": "#/$defs/RevisionCacheForm_RevisionSurfaceParameterization"
    },
    "discontinuities": {
      "description": "Six ordered discontinuity arrays following the fit tolerance.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "tail_flag": {
      "description": "Boolean terminating the shared tail.",
      "type": "boolean"
    },
    "base_profile": {
      "description": "Leading unparameterized scale block: ordered profile members and path.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/LoftProfileMember"
      }
    },
    "base_path": {
      "description": "Path data of the leading scale block.",
      "$ref": "#/$defs/LoftPath"
    },
    "entries": {
      "description": "Counted parameterized entries; the native parameter trails each\nentry's fields.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/LoftSectionEntry"
      }
    },
    "flags": {
      "description": "Two flags following the entries.",
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "kind_flags": {
      "description": "Two flags opening the kind-zero payload.",
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "direction": {
      "description": "Direction carrier selected by the kind-zero direction tag.",
      "$ref": "#/$defs/CompoundLoftDirection"
    },
    "tail": {
      "description": "Trailing bounds and their dependent BS3 curve.",
      "$ref": "#/$defs/RevisionCompoundLoftTail"
    }
  },
  "additionalProperties": false,
  "required": [
    "revision",
    "cache",
    "discontinuities",
    "tail_flag",
    "base_profile",
    "base_path",
    "entries",
    "flags",
    "kind_flags",
    "direction",
    "tail"
  ]
}
```

### `RevisionCompoundLoftTail`

```json
{
  "description": "Trailing parameter bounds of a revision compound loft.\nBoth bounds select a trailing curve; all other forms contain no curve.",
  "oneOf": [
    {
      "description": "Neither parameter bound is present.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "unbounded"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Only the lower parameter bound is present.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "lower_bound"
        },
        "lower": {
          "description": "Lower parameter bound.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "lower"
      ]
    },
    {
      "description": "Only the upper parameter bound is present.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "upper_bound"
        },
        "upper": {
          "description": "Upper parameter bound.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "upper"
      ]
    },
    {
      "description": "Both parameter bounds and their selected curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "curve"
        },
        "interval": {
          "description": "Ordered lower and upper parameter bounds.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "curve": {
          "description": "Curve selected by the complete parameter pair.",
          "$ref": "#/$defs/CurveId"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "interval",
        "curve"
      ]
    }
  ]
}
```

### `RevisionG2BlendConstruction`

```json
{
  "description": "Complete native revision-gated `g2_blend_spl_sur` construction. The\nrevision layout stores the two support sides in the variable-blend side\nlayout and ends with the shared revision-gated surface tail.",
  "type": "object",
  "properties": {
    "revision": {
      "description": "Positive serializer-revision integer following the subtype name.",
      "$ref": "#/$defs/PositiveI64"
    },
    "leading_parameters": {
      "description": "Two native scalars following the revision integer.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "sides": {
      "description": "Two ordered support-side graphs in the variable-blend side layout.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/RollingBallSide"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "center": {
      "description": "Stored center curve.",
      "$ref": "#/$defs/CurveId"
    },
    "center_range": {
      "description": "Optional native center-curve parameter endpoints.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "radii": {
      "description": "Two signed blend radii in document length units.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "radius_selector": {
      "description": "Integer-valued optional-radius selector following the radii.",
      "$ref": "#/$defs/RollingBallRadiusSelector_PositiveInteger"
    },
    "u_range": {
      "description": "Native optional U interval endpoints.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "v_range": {
      "description": "Native optional V interval endpoints.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "shape_prefix": {
      "description": "Native integer before the solved shape.",
      "type": "integer",
      "format": "int64"
    },
    "shape_parameter": {
      "description": "Native scalar before the solved shape.",
      "type": "number",
      "format": "double"
    },
    "shape_length": {
      "description": "Native length before the solved shape, in document units.",
      "type": "number",
      "format": "double"
    },
    "shape_tail": {
      "description": "Native integer immediately before the shared tail.",
      "type": "integer",
      "format": "int64"
    },
    "cache": {
      "description": "Approximation-cache form selected by the shared tail enum.",
      "$ref": "#/$defs/RevisionCacheForm_RevisionSurfaceParameterization"
    },
    "discontinuities": {
      "description": "Six ordered discontinuity arrays following the fit tolerance.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "tail_flag": {
      "description": "Boolean terminating the shared tail.",
      "type": "boolean"
    },
    "tail_extensions": {
      "description": "Three ASM integers following the shared tail.",
      "type": "array",
      "items": {
        "type": "integer",
        "format": "int64"
      },
      "minItems": 3,
      "maxItems": 3
    }
  },
  "additionalProperties": false,
  "required": [
    "revision",
    "leading_parameters",
    "sides",
    "center",
    "center_range",
    "radii",
    "radius_selector",
    "u_range",
    "v_range",
    "shape_prefix",
    "shape_parameter",
    "shape_length",
    "shape_tail",
    "cache",
    "discontinuities",
    "tail_flag",
    "tail_extensions"
  ]
}
```

### `RevisionSkinConstruction`

```json
{
  "description": "Revision-integer `skin_spl_sur` construction.\n\nWhen a member curve is an ellipse and both endpoints are present, the\nendpoints are that ellipse's radian interval: parameter 0 is the major-axis\nend, and the positive sense is the cross product of the ellipse normal and\nthe major axis. The interval selects an arc of the ellipse. It is not the\nparameter of the member NURBS curve. Two such arcs, in section order, are\nthe ruled blend of those arcs. At blend parameter `v` in `[0, 1]`, the\npoint is `(1-v)` times the point at the same fraction of the first arc\nplus `v` times the point at that fraction of the second arc. The solved\nNURBS cache approximates that blend within the cache fit tolerance. The\nface carrier is the cache.\n\nThe three booleans are not the pre-revision surface enums. The five\nsection doubles, the section vector, the section double, and the optional\nmember vector are retained as stored. They are not lengths, not the arc\nendpoints, and not inputs of the blend.",
  "type": "object",
  "properties": {
    "revision": {
      "description": "Serializer revision integer.",
      "type": "integer",
      "format": "int64"
    },
    "flags": {
      "description": "Three booleans following the revision integer.",
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "minItems": 3,
      "maxItems": 3
    },
    "entries": {
      "description": "Sections, in stream order.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/RevisionSkinEntry"
      }
    },
    "closing": {
      "description": "Integer serialized after the sections.",
      "type": "integer",
      "format": "int64"
    },
    "cache": {
      "description": "Shared revision-gated surface tail, solved-cache form.",
      "$ref": "#/$defs/RevisionCacheForm_RevisionSurfaceParameterization"
    },
    "discontinuities": {
      "description": "Six discontinuity arrays from the shared tail.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "tail_flag": {
      "description": "Boolean terminating the shared tail.",
      "type": "boolean"
    }
  },
  "additionalProperties": false,
  "required": [
    "revision",
    "flags",
    "entries",
    "closing",
    "cache",
    "discontinuities",
    "tail_flag"
  ]
}
```

### `RevisionSkinEntry`

```json
{
  "description": "One section of a revision-integer `skin_spl_sur` record.",
  "type": "object",
  "properties": {
    "scalars": {
      "description": "Five raw doubles at the start of the section. Retained as stored.\nNot arc endpoints and not inputs of the ruled blend.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 5,
      "maxItems": 5
    },
    "members": {
      "description": "Profile members, in stream order.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/RevisionSkinMember"
      }
    },
    "path": {
      "description": "Path curve, absent for `null_curve`.",
      "$ref": "#/$defs/CurveId"
    },
    "path_endpoints": {
      "description": "Optional endpoints of `path`. Both absent when the path is null.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "auxiliaries": {
      "description": "Auxiliary curves after the path.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/CurveId"
      }
    },
    "flag": {
      "description": "Integer serialized after the auxiliary curves.",
      "type": "integer",
      "format": "int64"
    },
    "vector": {
      "description": "Vector serialized after the flag. Retained as stored. Not a length and\nnot an input of the ruled blend.",
      "$ref": "#/$defs/Vector3"
    },
    "scalar": {
      "description": "Double serialized after the vector. Retained as stored. Not a length\nand not an input of the ruled blend.",
      "type": "number",
      "format": "double"
    }
  },
  "additionalProperties": false,
  "required": [
    "scalars",
    "members",
    "path_endpoints",
    "auxiliaries",
    "flag",
    "vector",
    "scalar"
  ]
}
```

### `RevisionSkinMember`

```json
{
  "description": "One profile member of a revision-integer `skin_spl_sur` section.",
  "type": "object",
  "properties": {
    "type_code": {
      "description": "Native member type integer.",
      "type": "integer",
      "format": "int64"
    },
    "curve": {
      "description": "Profile curve.",
      "$ref": "#/$defs/CurveId"
    },
    "endpoints": {
      "description": "Radian interval of an elliptical profile when both values are present.\nParameter 0 is the major-axis end. The positive sense is the cross\nproduct of the ellipse normal and the major axis. The interval is not\nthe parameter of the member NURBS curve.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "first_flag": {
      "description": "Boolean serialized after the null pcurve sentinel.",
      "type": "boolean"
    },
    "asm_extension": {
      "description": "ASM integer, present only when the stream save format carries it.",
      "type": "integer",
      "format": "int64"
    },
    "subdata": {
      "description": "Revision constraint subdata.",
      "$ref": "#/$defs/LoftSubdata"
    },
    "vector": {
      "description": "Optional vector selected by a boolean. Retained as stored. Not an\ninput of the ruled blend.",
      "$ref": "#/$defs/Vector3"
    }
  },
  "additionalProperties": false,
  "required": [
    "type_code",
    "curve",
    "endpoints",
    "first_flag",
    "subdata"
  ]
}
```

### `RevisionSurfaceForm_FourFlags_Real`

```json
{
  "description": "Shared fields of a revision-gated spline-surface form: the revision\ninteger, optional support bounds and reference-curve endpoints, a\ncarrier-specific boolean run, and the shared tail enum, discontinuity\narrays, tail boolean, and post-tail boolean run.",
  "type": "object",
  "properties": {
    "revision": {
      "description": "Positive serializer-revision integer following the subtype name.",
      "$ref": "#/$defs/PositiveI64"
    },
    "support_bounds": {
      "description": "Optional U/V bound fields following the support surface.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 4,
      "maxItems": 4
    },
    "reference_endpoints": {
      "description": "Optional parameter endpoints following the embedded reference curve.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "second_endpoints": {
      "description": "Optional parameter endpoints following a second embedded curve, used\nby two-curve carriers such as `sum_spl_sur`.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "flags": {
      "description": "Carrier-specific boolean run preceding the shared tail.",
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "minItems": 4,
      "maxItems": 4
    },
    "cache": {
      "description": "Approximation-cache form selected by the shared tail enum.",
      "$ref": "#/$defs/RevisionCacheForm_RevisionSurfaceParameterization"
    },
    "discontinuities": {
      "description": "Six ordered discontinuity arrays following the fit tolerance.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "tail_flag": {
      "description": "Boolean terminating the shared tail.",
      "type": "boolean"
    },
    "trailing_flags": {
      "description": "Boolean run following the shared tail.",
      "type": "array",
      "items": {
        "type": "boolean"
      }
    }
  },
  "additionalProperties": false,
  "required": [
    "revision",
    "support_bounds",
    "reference_endpoints",
    "second_endpoints",
    "flags",
    "cache",
    "discontinuities",
    "tail_flag",
    "trailing_flags"
  ]
}
```

### `RevisionSurfaceForm_VariableFlags_Real`

```json
{
  "description": "Shared fields of a revision-gated spline-surface form: the revision\ninteger, optional support bounds and reference-curve endpoints, a\ncarrier-specific boolean run, and the shared tail enum, discontinuity\narrays, tail boolean, and post-tail boolean run.",
  "type": "object",
  "properties": {
    "revision": {
      "description": "Positive serializer-revision integer following the subtype name.",
      "$ref": "#/$defs/PositiveI64"
    },
    "support_bounds": {
      "description": "Optional U/V bound fields following the support surface.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 4,
      "maxItems": 4
    },
    "reference_endpoints": {
      "description": "Optional parameter endpoints following the embedded reference curve.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "second_endpoints": {
      "description": "Optional parameter endpoints following a second embedded curve, used\nby two-curve carriers such as `sum_spl_sur`.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "flags": {
      "description": "Carrier-specific boolean run preceding the shared tail.",
      "type": "array",
      "items": {
        "type": "boolean"
      }
    },
    "cache": {
      "description": "Approximation-cache form selected by the shared tail enum.",
      "$ref": "#/$defs/RevisionCacheForm_RevisionSurfaceParameterization"
    },
    "discontinuities": {
      "description": "Six ordered discontinuity arrays following the fit tolerance.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "tail_flag": {
      "description": "Boolean terminating the shared tail.",
      "type": "boolean"
    },
    "trailing_flags": {
      "description": "Boolean run following the shared tail.",
      "type": "array",
      "items": {
        "type": "boolean"
      }
    }
  },
  "additionalProperties": false,
  "required": [
    "revision",
    "support_bounds",
    "reference_endpoints",
    "second_endpoints",
    "flags",
    "cache",
    "discontinuities",
    "tail_flag",
    "trailing_flags"
  ]
}
```

### `RevisionSurfaceParameterization`

```json
{
  "description": "Parameterization carried by tail-enum form `2` of the shared revision-gated\nspline-surface tail. This form stores no approximation cache and no fit\ntolerance; it stores the two parameter intervals followed by four enums, in\nthe order the fields appear below.",
  "type": "object",
  "properties": {
    "u_interval": {
      "description": "U parameter interval, an ordered `[lo, hi]` pair of optional bounds.\n`None` is a false bound-presence flag.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "v_interval": {
      "description": "V parameter interval, an ordered `[lo, hi]` pair of optional bounds.\n`None` is a false bound-presence flag.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "u_closure": {
      "description": "U closure enum.",
      "type": "integer",
      "format": "int64"
    },
    "v_closure": {
      "description": "V closure enum.",
      "type": "integer",
      "format": "int64"
    },
    "u_singularity": {
      "description": "U singularity enum.",
      "type": "integer",
      "format": "int64"
    },
    "v_singularity": {
      "description": "V singularity enum.",
      "type": "integer",
      "format": "int64"
    }
  },
  "additionalProperties": false,
  "required": [
    "u_interval",
    "v_interval",
    "u_closure",
    "v_closure",
    "u_singularity",
    "v_singularity"
  ]
}
```

### `RollingBallConstruction`

```json
{
  "description": "Complete byte-backed rolling-ball or three-surface blend context.",
  "type": "object",
  "properties": {
    "revision": {
      "description": "Positive serializer-revision integer following the subtype name.",
      "$ref": "#/$defs/PositiveI64"
    },
    "sides": {
      "description": "Two ordered primary support sides.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/RollingBallSide"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "slice": {
      "description": "Stored slice or center curve.",
      "$ref": "#/$defs/CurveId"
    },
    "slice_range": {
      "description": "Optional parameter endpoints of the slice curve.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "offsets": {
      "description": "Two signed support offsets in document length units.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "radius_selector": {
      "description": "Optional-radius selector field.",
      "$ref": "#/$defs/RollingBallRadiusSelector_Real"
    },
    "u_range": {
      "description": "Native optional U interval endpoints.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "v_range": {
      "description": "Native optional V interval endpoints.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "shape_prefix": {
      "description": "Native integer preceding the trailing scalars.",
      "type": "integer",
      "format": "int64"
    },
    "parameters": {
      "description": "Two ordered trailing scalars.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "tail": {
      "description": "Native long following the trailing scalars.",
      "type": "integer",
      "format": "int64"
    },
    "cache": {
      "description": "Approximation-cache form selected by the shared tail enum.",
      "$ref": "#/$defs/RevisionCacheForm_RevisionSurfaceParameterization"
    },
    "discontinuities": {
      "description": "Six ordered ASM discontinuity arrays closing the shared tail.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "tail_flag": {
      "description": "Native Boolean closing the shared tail.",
      "type": "boolean"
    },
    "third": {
      "description": "Third side present only for `sss_blend_spl_sur`.",
      "$ref": "#/$defs/RollingBallThirdSide"
    },
    "tail_extensions": {
      "description": "Three ASM integers preceding the subtype close.",
      "type": "array",
      "items": {
        "type": "integer",
        "format": "int64"
      },
      "minItems": 3,
      "maxItems": 3
    }
  },
  "additionalProperties": false,
  "required": [
    "revision",
    "sides",
    "slice",
    "slice_range",
    "offsets",
    "radius_selector",
    "u_range",
    "v_range",
    "shape_prefix",
    "parameters",
    "tail",
    "cache",
    "discontinuities",
    "tail_flag",
    "tail_extensions"
  ]
}
```

### `RollingBallJetDerivative`

```json
{
  "description": "One derivative row for the four channels of a rolling-ball jet.",
  "type": "object",
  "properties": {
    "first_limit": {
      "description": "Derivative of the first limiting point.",
      "$ref": "#/$defs/Vector3"
    },
    "second_limit": {
      "description": "Derivative of the second limiting point.",
      "$ref": "#/$defs/Vector3"
    },
    "center": {
      "description": "Derivative of the rolling-ball center.",
      "$ref": "#/$defs/Vector3"
    },
    "angle": {
      "description": "Derivative of the signed opening angle.",
      "type": "number",
      "format": "double"
    }
  },
  "additionalProperties": false,
  "required": [
    "first_limit",
    "second_limit",
    "center",
    "angle"
  ]
}
```

### `RollingBallJetSite`

```json
{
  "description": "One aligned knot site of an exact rolling-ball surface jet.",
  "type": "object",
  "properties": {
    "first_limit": {
      "description": "First limiting point at the knot.",
      "$ref": "#/$defs/Point3"
    },
    "second_limit": {
      "description": "Second limiting point at the knot.",
      "$ref": "#/$defs/Point3"
    },
    "center": {
      "description": "Rolling-ball center at the knot.",
      "$ref": "#/$defs/Point3"
    },
    "angle": {
      "description": "Signed opening angle at the knot, in radians.",
      "type": "number",
      "format": "double"
    },
    "first_derivative": {
      "description": "First parameter derivative of all four value channels.",
      "$ref": "#/$defs/RollingBallJetDerivative"
    },
    "second_derivative": {
      "description": "Second parameter derivative of all four value channels.",
      "$ref": "#/$defs/RollingBallJetDerivative"
    }
  },
  "additionalProperties": false,
  "required": [
    "first_limit",
    "second_limit",
    "center",
    "angle",
    "first_derivative",
    "second_derivative"
  ]
}
```

### `RollingBallJetStation`

```json
{
  "description": "One parameter station of a rolling-ball jet, with its complete value rows.",
  "type": "object",
  "properties": {
    "knot": {
      "description": "Native spine parameter.",
      "type": "number",
      "format": "double"
    },
    "multiplicity": {
      "description": "Multiplicity of this parameter in the native knot vector.",
      "type": "integer",
      "format": "uint32",
      "minimum": 0
    },
    "site": {
      "description": "Values and derivatives at this parameter.",
      "$ref": "#/$defs/RollingBallJetSite"
    }
  },
  "additionalProperties": false,
  "required": [
    "knot",
    "multiplicity",
    "site"
  ]
}
```

### `RollingBallRadiusSelector_PositiveInteger`

```json
{
  "description": "Native optional-radius selector in a rolling-ball construction.",
  "oneOf": [
    {
      "description": "The construction states no radius.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "none"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Explicit native selector scalar.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "value"
        },
        "value": {
          "description": "Stored scalar value.",
          "$ref": "#/$defs/PositiveI64"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "value"
      ]
    }
  ]
}
```

### `RollingBallRadiusSelector_Real`

```json
{
  "description": "Native optional-radius selector in a rolling-ball construction.",
  "oneOf": [
    {
      "description": "The construction states no radius.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "none"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Explicit native selector scalar.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "value"
        },
        "value": {
          "description": "Stored scalar value.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "value"
      ]
    }
  ]
}
```

### `RollingBallSide`

```json
{
  "description": "One complete native rolling-ball support side.",
  "type": "object",
  "properties": {
    "support_kind": {
      "description": "Geometry role selected by the support-side discriminator.",
      "$ref": "#/$defs/VariableBlendSupportKind"
    },
    "surface": {
      "description": "Primary support surface and bounds, absent for `null_surface`.",
      "$ref": "#/$defs/RollingBallSupportSurface"
    },
    "curve": {
      "description": "Side curve and bounds, absent for `null_curve`.",
      "$ref": "#/$defs/RollingBallSupportCurve"
    },
    "pcurve": {
      "description": "Primary BS2 pcurve, absent for `nullbs`.",
      "$ref": "#/$defs/PcurveGeometry"
    },
    "location": {
      "description": "Native model-space side location.",
      "$ref": "#/$defs/Point3"
    },
    "secondary_pcurve": {
      "description": "ASM secondary BS2 pcurve, absent for `nullbs`.",
      "$ref": "#/$defs/PcurveGeometry"
    },
    "extension": {
      "description": "Native extension integer and nullable tertiary pcurve.",
      "$ref": "#/$defs/RollingBallSideExtension"
    }
  },
  "additionalProperties": false,
  "required": [
    "support_kind",
    "location"
  ]
}
```

### `RollingBallSideExtension`

```json
{
  "description": "The optional rolling-ball extension clause.",
  "type": "object",
  "properties": {
    "value": {
      "description": "Native integer introducing the clause.",
      "type": "integer",
      "format": "int64"
    },
    "pcurve": {
      "description": "Tertiary BS2 pcurve, absent for `nullbs`.",
      "$ref": "#/$defs/PcurveGeometry"
    }
  },
  "additionalProperties": false,
  "required": [
    "value"
  ]
}
```

### `RollingBallSupportCurve`

```json
{
  "description": "A present rolling-ball side curve and its native parameter bounds.",
  "type": "object",
  "properties": {
    "curve": {
      "description": "Side curve or embedded geometry.",
      "$ref": "#/$defs/CurveId"
    },
    "parameter_range": {
      "description": "Optional endpoints in the parameter of `curve`. On a line, they are\ndistances in millimetres from its origin.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    }
  },
  "additionalProperties": false,
  "required": [
    "curve",
    "parameter_range"
  ]
}
```

### `RollingBallSupportSurface`

```json
{
  "description": "A present rolling-ball support surface and its native UV bounds.",
  "type": "object",
  "properties": {
    "surface": {
      "description": "Support surface or embedded geometry.",
      "$ref": "#/$defs/SurfaceId"
    },
    "parameter_ranges": {
      "description": "Optional native U and V endpoints.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": [
            "number",
            "null"
          ],
          "format": "double"
        },
        "minItems": 2,
        "maxItems": 2
      },
      "minItems": 2,
      "maxItems": 2
    }
  },
  "additionalProperties": false,
  "required": [
    "surface",
    "parameter_ranges"
  ]
}
```

### `RollingBallThirdSide`

```json
{
  "description": "Third support graph appended by `sss_blend_spl_sur`.",
  "type": "object",
  "properties": {
    "label": {
      "description": "Native side label.",
      "type": "string"
    },
    "surface": {
      "description": "Third support surface.",
      "$ref": "#/$defs/SurfaceId"
    },
    "curve": {
      "description": "Third side curve.",
      "$ref": "#/$defs/CurveId"
    },
    "pcurve": {
      "description": "Primary BS2 pcurve, absent for `nullbs`.",
      "$ref": "#/$defs/PcurveGeometry"
    },
    "direction": {
      "description": "Native side vector.",
      "$ref": "#/$defs/Vector3"
    },
    "secondary_pcurve": {
      "description": "ASM secondary BS2 pcurve, absent for `nullbs`.",
      "$ref": "#/$defs/PcurveGeometry"
    },
    "extension": {
      "description": "Native ASM integer following the secondary pcurve.",
      "type": "integer",
      "format": "int64"
    },
    "tertiary_pcurve": {
      "description": "ASM tertiary BS2 pcurve, absent for `nullbs`.",
      "$ref": "#/$defs/PcurveGeometry"
    },
    "flag": {
      "description": "Final ASM flag.",
      "type": "boolean"
    }
  },
  "additionalProperties": false,
  "required": [
    "label",
    "surface",
    "curve",
    "direction",
    "extension",
    "flag"
  ]
}
```

### `ScaledCompoundLoftBranch`

```json
{
  "description": "Structurally selected middle branch of a scaled compound loft.",
  "oneOf": [
    {
      "description": "Extended branch ending in a direction vector.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "extended_vector"
        },
        "first_scale": {
          "description": "Optional first scale block.",
          "$ref": "#/$defs/CompoundLoftScale"
        },
        "second_scale": {
          "description": "Required second scale block.",
          "$ref": "#/$defs/CompoundLoftScale"
        },
        "selector": {
          "description": "Native selector integer.",
          "type": "integer",
          "format": "int64"
        },
        "direction": {
          "description": "Stored direction vector.",
          "$ref": "#/$defs/Vector3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "second_scale",
        "selector",
        "direction"
      ]
    },
    {
      "description": "Extended branch ending in a singularity and curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "extended_curve"
        },
        "scale": {
          "description": "Optional scale block.",
          "$ref": "#/$defs/CompoundLoftScale"
        },
        "flag": {
          "description": "Native branch flag.",
          "type": "boolean"
        },
        "singularity": {
          "description": "Native singularity enum.",
          "type": "integer",
          "format": "int64"
        },
        "curve": {
          "description": "Stored BS3 curve.",
          "$ref": "#/$defs/CurveId"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "flag",
        "singularity",
        "curve"
      ]
    },
    {
      "description": "Direct vector-or-curve branch.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "direct"
        },
        "flag": {
          "description": "Native branch flag.",
          "type": "boolean"
        },
        "direction": {
          "description": "Vector or BS3 curve with its derived native selector.",
          "$ref": "#/$defs/CompoundLoftDirection"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "flag",
        "direction"
      ]
    }
  ]
}
```

### `ScaledCompoundLoftConstruction`

```json
{
  "description": "Complete native scaled compound-loft construction graph.",
  "type": "object",
  "properties": {
    "singularity": {
      "description": "Native leading singularity enum.",
      "type": "integer",
      "format": "int64"
    },
    "shape": {
      "description": "Singularity-selected solved-shape payload.",
      "$ref": "#/$defs/ScaledCompoundLoftShape"
    },
    "discontinuities": {
      "description": "Six ordered discontinuity arrays.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "discontinuity_flag": {
      "description": "Native discontinuity tail flag.",
      "type": "boolean"
    },
    "scales": {
      "description": "Present leading scales within the three native slots.",
      "$ref": "#/$defs/CompoundLoftScales_3"
    },
    "flags": {
      "description": "Two native flags preceding the selector.",
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "selector": {
      "description": "Native integer preceding the middle branch.",
      "type": "integer",
      "format": "int64"
    },
    "branch": {
      "description": "Structurally selected middle branch.",
      "$ref": "#/$defs/ScaledCompoundLoftBranch"
    },
    "trailing_flags": {
      "description": "Two trailing branch flags.",
      "type": "array",
      "items": {
        "type": "boolean"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "tail_kind": {
      "description": "Native trailing kind integer.",
      "type": "integer",
      "format": "int64"
    },
    "tail_directions": {
      "description": "Two native trailing vectors.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/Vector3"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "tail_singularity": {
      "description": "Native trailing singularity enum.",
      "type": "integer",
      "format": "int64"
    },
    "tail_curve": {
      "description": "Native trailing BS3 curve.",
      "$ref": "#/$defs/CurveId"
    }
  },
  "additionalProperties": false,
  "required": [
    "singularity",
    "shape",
    "discontinuities",
    "discontinuity_flag",
    "scales",
    "flags",
    "selector",
    "branch",
    "trailing_flags",
    "tail_kind",
    "tail_directions",
    "tail_singularity",
    "tail_curve"
  ]
}
```

### `ScaledCompoundLoftShape`

```json
{
  "description": "Initial solved-shape branch of a scaled compound loft.",
  "oneOf": [
    {
      "description": "A solved NURBS cache follows the singularity enum.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "full"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "The cache is replaced by two intervals and two scalar arrays.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "none"
        },
        "parameter_ranges": {
          "description": "Two ordered native intervals.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            },
            "minItems": 2,
            "maxItems": 2
          },
          "minItems": 2,
          "maxItems": 2
        },
        "parameters": {
          "description": "Two ordered native scalar arrays.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            }
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "parameter_ranges",
        "parameters"
      ]
    }
  ]
}
```

### `SilhouetteKind`

```json
{
  "description": "Native silhouette construction family and its exclusive tail fields.",
  "oneOf": [
    {
      "description": "Standard implicit silhouette.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "standard"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Parametric silhouette.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "parametric"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Draft/taper silhouette with an explicit factor.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "taper"
        },
        "draft_factor": {
          "description": "Native unscaled draft factor.",
          "$ref": "#/$defs/FiniteReal"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "draft_factor"
      ]
    }
  ]
}
```

### `SkinSurfaceConstruction`

```json
{
  "description": "Complete native `skin_spl_sur` construction graph.",
  "type": "object",
  "properties": {
    "surface_boolean": {
      "description": "Native `SURF_BOOL` enum.",
      "type": "integer",
      "format": "int64"
    },
    "surface_normal": {
      "description": "Native `SURF_NORM` enum.",
      "type": "integer",
      "format": "int64"
    },
    "surface_direction": {
      "description": "Native `SURF_DIR` enum.",
      "type": "integer",
      "format": "int64"
    },
    "count": {
      "description": "Native leading count.",
      "type": "integer",
      "format": "int64"
    },
    "parameter": {
      "description": "Native leading scalar.",
      "type": "number",
      "format": "double"
    },
    "layout": {
      "description": "Structurally selected skin payload.",
      "$ref": "#/$defs/SkinSurfaceLayout"
    },
    "direction": {
      "description": "Stored direction vector.",
      "$ref": "#/$defs/Vector3"
    },
    "trailing_parameter": {
      "description": "Native scalar before the formula.",
      "type": "number",
      "format": "double"
    },
    "formula": {
      "description": "Recursive parametric law.",
      "$ref": "#/$defs/LawFormula"
    },
    "parameter_curve": {
      "description": "Trailing curve after the formula.",
      "$ref": "#/$defs/CurveId"
    },
    "discontinuities": {
      "description": "Six ordered solved-surface discontinuity arrays.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "discontinuity_flag": {
      "description": "Native discontinuity tail flag.",
      "type": "boolean"
    }
  },
  "additionalProperties": false,
  "required": [
    "surface_boolean",
    "surface_normal",
    "surface_direction",
    "count",
    "parameter",
    "layout",
    "direction",
    "trailing_parameter",
    "formula",
    "parameter_curve",
    "discontinuities",
    "discontinuity_flag"
  ]
}
```

### `SkinSurfaceLayout`

```json
{
  "description": "Structurally selected native skin payload.",
  "oneOf": [
    {
      "description": "Expanded sequence of profile curves and loft constraints.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "profiles"
        },
        "profiles": {
          "description": "Ordered profile entries.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/SkinSurfaceProfile"
          }
        },
        "path": {
          "description": "Trailing path curve.",
          "$ref": "#/$defs/CurveId"
        },
        "tail": {
          "description": "Two native trailing integers.",
          "type": "array",
          "items": {
            "type": "integer",
            "format": "int64"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "profiles",
        "path",
        "tail"
      ]
    },
    {
      "description": "Compact curve/subdata form.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "compact"
        },
        "inner_count": {
          "description": "Native compact-layout inner integer.",
          "type": "integer",
          "format": "int64"
        },
        "curve": {
          "description": "Primary curve.",
          "$ref": "#/$defs/CurveId"
        },
        "subdata": {
          "description": "Native loft subdata.",
          "$ref": "#/$defs/LoftSubdata"
        },
        "first_tail": {
          "description": "Integer after the subdata.",
          "type": "integer",
          "format": "int64"
        },
        "secondary_curve": {
          "description": "Secondary curve.",
          "$ref": "#/$defs/CurveId"
        },
        "second_tail": {
          "description": "Final compact-layout integer.",
          "type": "integer",
          "format": "int64"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "inner_count",
        "curve",
        "subdata",
        "first_tail",
        "secondary_curve",
        "second_tail"
      ]
    }
  ]
}
```

### `SkinSurfaceProfile`

```json
{
  "description": "One profile entry in the expanded skin layout.",
  "type": "object",
  "properties": {
    "type_code": {
      "description": "Native profile type integer.",
      "type": "integer",
      "format": "int64"
    },
    "curve": {
      "description": "Profile curve.",
      "$ref": "#/$defs/CurveId"
    },
    "data": {
      "description": "Native loft constraint data.",
      "$ref": "#/$defs/LoftProfileData"
    }
  },
  "additionalProperties": false,
  "required": [
    "type_code",
    "curve",
    "data"
  ]
}
```

### `SolvedCurveGeometry`

```json
{
  "description": "The analytic or free-form shape of a 3D curve carrier established without a\nconstruction.",
  "oneOf": [
    {
      "description": "Infinite line.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "line"
        },
        "origin": {
          "description": "Line origin.",
          "$ref": "#/$defs/Point3"
        },
        "direction": {
          "description": "Line direction.",
          "$ref": "#/$defs/Vector3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "origin",
        "direction"
      ]
    },
    {
      "description": "Full circle.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "circle"
        },
        "center": {
          "description": "Circle center.",
          "$ref": "#/$defs/Point3"
        },
        "axis": {
          "description": "Frame axis direction.",
          "$ref": "#/$defs/Vector3"
        },
        "ref_direction": {
          "description": "Frame reference direction, perpendicular to `axis`.",
          "$ref": "#/$defs/Vector3"
        },
        "radius": {
          "description": "Circle radius.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "center",
        "axis",
        "ref_direction",
        "radius"
      ]
    },
    {
      "description": "Ellipse.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "ellipse"
        },
        "center": {
          "description": "Ellipse center.",
          "$ref": "#/$defs/Point3"
        },
        "axis": {
          "description": "Frame axis direction.",
          "$ref": "#/$defs/Vector3"
        },
        "major_direction": {
          "description": "Major-axis direction, perpendicular to `axis`.",
          "$ref": "#/$defs/Vector3"
        },
        "major_radius": {
          "description": "Major semiaxis radius.",
          "type": "number",
          "format": "double"
        },
        "minor_radius": {
          "description": "Minor semiaxis radius.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "center",
        "axis",
        "major_direction",
        "major_radius",
        "minor_radius"
      ]
    },
    {
      "description": "Parabola in STEP conic form.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "parabola"
        },
        "vertex": {
          "description": "Parabola vertex.",
          "$ref": "#/$defs/Point3"
        },
        "axis": {
          "description": "Frame axis direction.",
          "$ref": "#/$defs/Vector3"
        },
        "major_direction": {
          "description": "Major-axis direction, perpendicular to `axis`.",
          "$ref": "#/$defs/Vector3"
        },
        "focal_distance": {
          "description": "Distance from the vertex to the focus.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "vertex",
        "axis",
        "major_direction",
        "focal_distance"
      ]
    },
    {
      "description": "Hyperbola in STEP conic form.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "hyperbola"
        },
        "center": {
          "description": "Hyperbola center.",
          "$ref": "#/$defs/Point3"
        },
        "axis": {
          "description": "Frame axis direction.",
          "$ref": "#/$defs/Vector3"
        },
        "major_direction": {
          "description": "Major-axis direction, perpendicular to `axis`.",
          "$ref": "#/$defs/Vector3"
        },
        "major_radius": {
          "description": "Transverse semiaxis radius.",
          "type": "number",
          "format": "double"
        },
        "minor_radius": {
          "description": "Conjugate semiaxis radius.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "center",
        "axis",
        "major_direction",
        "major_radius",
        "minor_radius"
      ]
    },
    {
      "description": "A curve collapsed to one model-space point at a topological singularity.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "degenerate"
        },
        "point": {
          "description": "Point the curve degenerates to.",
          "$ref": "#/$defs/Point3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "point"
      ]
    },
    {
      "description": "Ordered child curves joined into one bounded carrier.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "composite"
        },
        "segments": {
          "description": "Ordered curve uses and their continuity contracts.",
          "$ref": "#/$defs/CompositeCurveSegments"
        },
        "self_intersect": {
          "description": "Whether the source classifies the complete curve as self-intersecting.",
          "type": "boolean"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "segments"
      ]
    },
    {
      "description": "Free-form NURBS curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "nurbs"
        }
      },
      "$ref": "#/$defs/NurbsCurve",
      "required": [
        "kind"
      ]
    },
    {
      "description": "Source-native polyline with an explicit chordal error bound.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "polyline"
        },
        "samples": {
          "description": "The polyline's sample rows.",
          "$ref": "#/$defs/PolylineSamples"
        },
        "chordal_deflection": {
          "description": "Maximum chordal deviation recorded by the source. Absent when the\nsource states none.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "samples"
      ]
    },
    {
      "description": "Exact affine placement of an inline basis curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "transformed"
        },
        "basis": {
          "description": "Unplaced basis geometry with unchanged parameterization.",
          "$ref": "#/$defs/SolvedCurveGeometry"
        },
        "transform": {
          "description": "Affine map from basis coordinates to model coordinates.",
          "$ref": "#/$defs/Transform"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "basis",
        "transform"
      ]
    },
    {
      "description": "Native curve carrier whose shape is not decoded.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "unknown"
        },
        "record": {
          "description": "Retained native record containing the curve carrier.",
          "$ref": "#/$defs/UnknownId"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    }
  ]
}
```

### `SolvedSurfaceGeometry`

```json
{
  "description": "Analytic, NURBS, or opaque surface geometry established without a\nconstruction.",
  "oneOf": [
    {
      "description": "Infinite plane through `origin` with the given `normal`.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "plane"
        },
        "origin": {
          "description": "Plane origin.",
          "$ref": "#/$defs/Point3"
        },
        "normal": {
          "description": "Plane normal.",
          "$ref": "#/$defs/Vector3"
        },
        "u_axis": {
          "description": "First in-plane axis, perpendicular to `normal`.",
          "$ref": "#/$defs/Vector3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "origin",
        "normal",
        "u_axis"
      ]
    },
    {
      "description": "Right circular cylinder of the given `radius` about the axis line.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "cylinder"
        },
        "origin": {
          "description": "Cylinder frame origin.",
          "$ref": "#/$defs/Point3"
        },
        "axis": {
          "description": "Frame axis direction.",
          "$ref": "#/$defs/Vector3"
        },
        "ref_direction": {
          "description": "Frame reference direction, perpendicular to `axis`.",
          "$ref": "#/$defs/Vector3"
        },
        "radius": {
          "description": "Cylinder radius.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "origin",
        "axis",
        "ref_direction",
        "radius"
      ]
    },
    {
      "description": "Right elliptical cone. `radius` is the major radius at `origin`;\n`ratio` is the minor-to-major radius ratio; `half_angle` is the major\nhalf-angle between the axis and the cone surface, in radians.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "cone"
        },
        "origin": {
          "description": "Cone frame origin.",
          "$ref": "#/$defs/Point3"
        },
        "axis": {
          "description": "Frame axis direction.",
          "$ref": "#/$defs/Vector3"
        },
        "ref_direction": {
          "description": "Frame reference direction, perpendicular to `axis`.",
          "$ref": "#/$defs/Vector3"
        },
        "radius": {
          "description": "Cross-section radius at the origin.",
          "type": "number",
          "format": "double"
        },
        "ratio": {
          "description": "Ratio of the minor to the major cross-section radius.",
          "type": "number",
          "format": "double"
        },
        "half_angle": {
          "description": "Half angle of the cone, in radians.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "origin",
        "axis",
        "ref_direction",
        "radius",
        "ratio",
        "half_angle"
      ]
    },
    {
      "description": "Sphere.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "sphere"
        },
        "center": {
          "description": "Sphere center.",
          "$ref": "#/$defs/Point3"
        },
        "axis": {
          "description": "Frame axis direction.",
          "$ref": "#/$defs/Vector3"
        },
        "ref_direction": {
          "description": "Frame reference direction, perpendicular to `axis`.",
          "$ref": "#/$defs/Vector3"
        },
        "radius": {
          "description": "Signed sphere radius.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "center",
        "axis",
        "ref_direction",
        "radius"
      ]
    },
    {
      "description": "Torus. `major_radius` is the distance from `center` to the tube center;\n`minor_radius` is the tube radius.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "torus"
        },
        "center": {
          "description": "Torus center.",
          "$ref": "#/$defs/Point3"
        },
        "axis": {
          "description": "Frame axis direction.",
          "$ref": "#/$defs/Vector3"
        },
        "ref_direction": {
          "description": "Frame reference direction, perpendicular to `axis`.",
          "$ref": "#/$defs/Vector3"
        },
        "major_radius": {
          "description": "Distance from the center to the tube center.",
          "type": "number",
          "format": "double"
        },
        "minor_radius": {
          "description": "Signed tube radius.",
          "type": "number",
          "format": "double"
        },
        "parameter_frame": {
          "description": "The parameter frame, absent for the standard frame.",
          "$ref": "#/$defs/TorusParameterFrame"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "center",
        "axis",
        "ref_direction",
        "major_radius",
        "minor_radius"
      ]
    },
    {
      "description": "Free-form NURBS surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "nurbs"
        }
      },
      "$ref": "#/$defs/NurbsSurface",
      "required": [
        "kind"
      ]
    },
    {
      "description": "Source-native polygonal surface with an explicit chordal error bound.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "polygonal"
        }
      },
      "$ref": "#/$defs/PolygonalSurface",
      "required": [
        "kind"
      ]
    },
    {
      "description": "Exact affine placement of an inline basis surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "transformed"
        },
        "basis": {
          "description": "Unplaced basis geometry with unchanged parameterization.",
          "$ref": "#/$defs/SolvedSurfaceGeometry"
        },
        "transform": {
          "description": "Affine map from basis coordinates to model coordinates.",
          "$ref": "#/$defs/Transform"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "basis",
        "transform"
      ]
    },
    {
      "description": "Surface geometry that has no typed neutral representation.\n\n`record` links to retained source bytes when available.\n\nA [`Surface`] carrying this variant should have entity exactness\n[`Exactness::Unknown`](crate::provenance::Exactness::Unknown) in the\ndocument's [`Annotations`](crate::annotations::Annotations): the shape was\nnot established, so nothing about it is byte-exact or derived.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "unknown"
        },
        "record": {
          "description": "Link to the preserved raw record, when the decoder kept the bytes.",
          "$ref": "#/$defs/UnknownId"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    }
  ]
}
```

### `SpringLayout`

```json
{
  "description": "Mutually exclusive spring construction layouts.",
  "oneOf": [
    {
      "description": "Support-first layout with inline null-carrier replacement ranges.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "context_first"
        },
        "supports": {
          "description": "Two ordered support slots.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/SpringSupport"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "first_pcurve": {
          "description": "First pcurve or its null replacement range.",
          "$ref": "#/$defs/SpringPcurve"
        },
        "second_pcurve": {
          "description": "Nullable second pcurve slot.",
          "$ref": "#/$defs/PcurveGeometry"
        },
        "parameter_range": {
          "description": "Native solved-curve parameter interval.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "discontinuities": {
          "description": "Three ordered discontinuity arrays.",
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            }
          },
          "minItems": 3,
          "maxItems": 3
        },
        "discontinuity_flag": {
          "description": "Native boolean following the discontinuity arrays.",
          "type": "boolean"
        },
        "cache": {
          "description": "Solved-cache fit contract this layout states itself.",
          "$ref": "#/$defs/LegacyCache"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "supports",
        "first_pcurve",
        "parameter_range",
        "discontinuities",
        "discontinuity_flag"
      ]
    },
    {
      "description": "Cache-first layout, which carries no inline replacement ranges or\ncontext-first discontinuity flag.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "cache_first"
        },
        "context": {
          "description": "Shared support context following the solved cache.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "form": {
          "description": "Cache-first serializer fields.",
          "$ref": "#/$defs/CacheFirstCurveForm"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "context",
        "form"
      ]
    }
  ]
}
```

### `SpringPcurve`

```json
{
  "description": "First pcurve slot in a context-first spring construction.",
  "oneOf": [
    {
      "description": "Resolved parameter-space curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "pcurve"
        },
        "value": {
          "$ref": "#/$defs/PcurveGeometry"
        }
      },
      "required": [
        "kind",
        "value"
      ],
      "additionalProperties": false
    },
    {
      "description": "Native interval stored in place of `nullbs`.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "range"
        },
        "value": {
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "required": [
        "kind",
        "value"
      ],
      "additionalProperties": false
    }
  ]
}
```

### `SpringSupport`

```json
{
  "description": "One support slot in a context-first spring construction.",
  "oneOf": [
    {
      "description": "Resolved support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "surface"
        },
        "value": {
          "$ref": "#/$defs/SurfaceId"
        }
      },
      "required": [
        "kind",
        "value"
      ],
      "additionalProperties": false
    },
    {
      "description": "Native U/V ranges stored in place of `null_surface`.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "ranges"
        },
        "value": {
          "type": "array",
          "items": {
            "type": "array",
            "items": {
              "type": "number",
              "format": "double"
            },
            "minItems": 2,
            "maxItems": 2
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "required": [
        "kind",
        "value"
      ],
      "additionalProperties": false
    }
  ]
}
```

### `SubtypeTableIndex`

```json
{
  "description": "A non-negative native subtype-table index.",
  "type": "integer",
  "format": "int64"
}
```

### `SupportPcurve`

```json
{
  "description": "A parameter-space support curve and its optional affine parameter map.",
  "type": "object",
  "properties": {
    "geometry": {
      "description": "UV curve carried by the support side.",
      "$ref": "#/$defs/PcurveGeometry"
    },
    "parameter_range": {
      "description": "Directed pcurve interval corresponding to the solved interval.",
      "$ref": "#/$defs/DirectedParameterRange"
    }
  },
  "additionalProperties": false,
  "required": [
    "geometry"
  ]
}
```

### `SurfaceCurveCacheFirst_ParametricFlags`

```json
{
  "description": "Cache-first surface-curve tail paired with its family-specific flags.",
  "type": "object",
  "properties": {
    "form": {
      "description": "Family-independent cache-first fields.",
      "$ref": "#/$defs/SurfaceCurveTail"
    },
    "flags": {
      "description": "Flags admitted by the selected surface-curve family.",
      "$ref": "#/$defs/ParametricSurfaceCurveFlags"
    }
  },
  "additionalProperties": false,
  "required": [
    "form",
    "flags"
  ]
}
```

### `SurfaceCurveCacheFirst_SingleFlag`

```json
{
  "description": "Cache-first surface-curve tail paired with its family-specific flags.",
  "type": "object",
  "properties": {
    "form": {
      "description": "Family-independent cache-first fields.",
      "$ref": "#/$defs/SurfaceCurveTail"
    },
    "flags": {
      "description": "Flags admitted by the selected surface-curve family.",
      "type": "boolean"
    }
  },
  "additionalProperties": false,
  "required": [
    "form",
    "flags"
  ]
}
```

### `SurfaceCurveFamily`

```json
{
  "description": "Native surface-curve family with its support context and optional\ncache-first form.",
  "oneOf": [
    {
      "description": "Blend edge curve whose construction details live on its blend support.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "blend"
        },
        "context": {
          "description": "Shared support context.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "tail": {
          "description": "Cache-first fields, when this is not the prefix-first layout.",
          "$ref": "#/$defs/SurfaceCurveCacheFirst_SingleFlag"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "context"
      ]
    },
    {
      "description": "Curve constrained to a support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "surface_constrained"
        },
        "context": {
          "description": "Shared support context.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "tail": {
          "description": "Cache-first fields, when this is not the prefix-first layout.",
          "$ref": "#/$defs/SurfaceCurveCacheFirst_SingleFlag"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "context"
      ]
    },
    {
      "description": "Parametric curve on a support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "parametric"
        },
        "context": {
          "description": "Shared support context.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "tail": {
          "description": "Cache-first fields with the parametric-only second flag.",
          "$ref": "#/$defs/SurfaceCurveCacheFirst_ParametricFlags"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "context"
      ]
    },
    {
      "description": "Skin curve on a support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "skin"
        },
        "context": {
          "description": "Shared support context.",
          "$ref": "#/$defs/IntcurveSupportContext"
        },
        "tail": {
          "description": "Cache-first fields, when this is not the prefix-first layout.",
          "$ref": "#/$defs/SurfaceCurveCacheFirst_SingleFlag"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "context"
      ]
    }
  ]
}
```

### `SurfaceCurveTail`

```json
{
  "description": "Family-independent tail fields carried by a cache-first surface curve.",
  "type": "object",
  "properties": {
    "extension": {
      "description": "Native integer following the discontinuity arrays.",
      "type": "integer",
      "format": "int64"
    },
    "revision": {
      "description": "Positive serializer-revision integer opening the cache-first layout.",
      "$ref": "#/$defs/PositiveI64"
    },
    "cache": {
      "description": "Approximation-cache form selected by the shared context enum.",
      "$ref": "#/$defs/RevisionCacheForm_CacheFirstCurveParameterization"
    },
    "support_bounds": {
      "description": "Optional U/V bound fields following each ordered support surface.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": [
            "number",
            "null"
          ],
          "format": "double"
        },
        "minItems": 4,
        "maxItems": 4
      },
      "minItems": 2,
      "maxItems": 2
    },
    "solved_range": {
      "description": "Optional solved-curve interval endpoints; absent endpoints inherit the\nsolved NURBS domain.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    }
  },
  "additionalProperties": false,
  "required": [
    "extension",
    "revision",
    "cache",
    "support_bounds",
    "solved_range"
  ]
}
```

### `SweepRevisionForm`

```json
{
  "description": "Revision-gated `sweep_sur` form fields.",
  "type": "object",
  "properties": {
    "revision": {
      "description": "Positive serializer-revision integer following the subtype name.",
      "$ref": "#/$defs/PositiveI64"
    },
    "primary_flag": {
      "description": "Boolean replacing the pre-revision primary enum.",
      "type": "boolean"
    },
    "profile_endpoints": {
      "description": "Optional parameter endpoints following the embedded profile curve.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "path_endpoints": {
      "description": "Optional parameter endpoints following the embedded path curve.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "cache": {
      "description": "Approximation-cache form selected by the shared tail enum.",
      "$ref": "#/$defs/RevisionCacheForm_RevisionSurfaceParameterization"
    }
  },
  "additionalProperties": false,
  "required": [
    "revision",
    "primary_flag",
    "profile_endpoints",
    "path_endpoints",
    "cache"
  ]
}
```

### `SweepSurfaceConstruction`

```json
{
  "description": "Complete native `sweep_spl_sur` construction graph.",
  "type": "object",
  "properties": {
    "primary_kind": {
      "description": "Leading native sweep enum.",
      "type": "integer",
      "format": "int64"
    },
    "cache": {
      "description": "Cache contract: the revision-gated form, or the legacy solved-cache\ntolerance this construction states instead. Absent: it states neither.",
      "$ref": "#/$defs/CacheContract_SweepRevisionForm"
    },
    "layout": {
      "description": "Structurally selected sweep layout.",
      "$ref": "#/$defs/SweepSurfaceLayout"
    },
    "discontinuities": {
      "description": "Six ordered solved-surface discontinuity arrays.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "discontinuity_flag": {
      "description": "Native discontinuity tail flag.",
      "type": "boolean"
    }
  },
  "additionalProperties": false,
  "required": [
    "primary_kind",
    "layout",
    "discontinuities",
    "discontinuity_flag"
  ]
}
```

### `SweepSurfaceLayout`

```json
{
  "description": "Structurally selected native sweep payload.",
  "oneOf": [
    {
      "description": "Profile-first modern ASM sweep layout.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "profile_first"
        },
        "secondary_kind": {
          "description": "Second native sweep enum.",
          "type": "integer",
          "format": "int64"
        },
        "directions": {
          "description": "Five ordered frame directions.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 5,
          "maxItems": 5
        },
        "origin": {
          "description": "Native model-space frame origin.",
          "$ref": "#/$defs/Point3"
        },
        "parameters": {
          "description": "Four ordered native frame scalars.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 4,
          "maxItems": 4
        },
        "formulas": {
          "description": "Three ordered parametric laws.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/LawFormula"
          },
          "minItems": 3,
          "maxItems": 3
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "secondary_kind",
        "directions",
        "origin",
        "parameters",
        "formulas"
      ]
    },
    {
      "description": "Explicit sweep layout whose trajectory is controlled by a formula.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "explicit_formula"
        },
        "mode": {
          "description": "Native explicit-layout integer.",
          "type": "integer",
          "format": "int64"
        },
        "profile_range": {
          "description": "Profile parameter interval.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "profile_frame": {
          "description": "Optional explicit profile frame.",
          "type": "array",
          "prefixItems": [
            {
              "$ref": "#/$defs/Point3"
            },
            {
              "$ref": "#/$defs/Vector3"
            }
          ],
          "minItems": 2,
          "maxItems": 2
        },
        "origin": {
          "description": "Sweep frame origin.",
          "$ref": "#/$defs/Point3"
        },
        "directions": {
          "description": "Three ordered sweep frame directions.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 3,
          "maxItems": 3
        },
        "trajectory_flag": {
          "description": "Native trajectory boolean.",
          "type": "boolean"
        },
        "path_range": {
          "description": "Path parameter interval in model length units.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "path_parameter": {
          "description": "Native trajectory scalar.",
          "type": "number",
          "format": "double"
        },
        "formula_flag": {
          "description": "Native formula-side boolean.",
          "type": "boolean"
        },
        "formula": {
          "description": "Parametric trajectory formula.",
          "$ref": "#/$defs/LawFormula"
        },
        "trailing_flag": {
          "description": "Native trailing boolean.",
          "type": "boolean"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "mode",
        "profile_range",
        "origin",
        "directions",
        "trajectory_flag",
        "path_range",
        "path_parameter",
        "formula_flag",
        "formula",
        "trailing_flag"
      ]
    },
    {
      "description": "Explicit sweep layout controlled by an auxiliary guide curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "explicit_guide"
        },
        "mode": {
          "description": "Native explicit-layout integer.",
          "type": "integer",
          "format": "int64"
        },
        "profile_range": {
          "description": "Profile parameter interval.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "profile_frame": {
          "description": "Optional explicit profile frame.",
          "type": "array",
          "prefixItems": [
            {
              "$ref": "#/$defs/Point3"
            },
            {
              "$ref": "#/$defs/Vector3"
            }
          ],
          "minItems": 2,
          "maxItems": 2
        },
        "origin": {
          "description": "Sweep frame origin.",
          "$ref": "#/$defs/Point3"
        },
        "directions": {
          "description": "Three ordered sweep frame directions.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 3,
          "maxItems": 3
        },
        "trajectory_flag": {
          "description": "Native trajectory boolean.",
          "type": "boolean"
        },
        "path_range": {
          "description": "Path parameter interval in model length units.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "path_parameter": {
          "description": "Native trajectory scalar.",
          "type": "number",
          "format": "double"
        },
        "guide_flags": {
          "description": "Two guide-side booleans.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "guide_curve": {
          "description": "Auxiliary guide curve.",
          "$ref": "#/$defs/CurveId"
        },
        "guide_range": {
          "description": "Guide parameter interval.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "guide_modes": {
          "description": "Two native guide integers.",
          "type": "array",
          "items": {
            "type": "integer",
            "format": "int64"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "guide_parameters": {
          "description": "Six ordered guide scalars.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 6,
          "maxItems": 6
        },
        "trailing_flags": {
          "description": "Three trailing guide booleans.",
          "type": "array",
          "items": {
            "type": "boolean"
          },
          "minItems": 3,
          "maxItems": 3
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "mode",
        "profile_range",
        "origin",
        "directions",
        "trajectory_flag",
        "path_range",
        "path_parameter",
        "guide_flags",
        "guide_curve",
        "guide_range",
        "guide_modes",
        "guide_parameters",
        "trailing_flags"
      ]
    },
    {
      "description": "Explicit sweep layout controlled by a support surface.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "explicit_surface"
        },
        "mode": {
          "description": "Native explicit-layout integer.",
          "type": "integer",
          "format": "int64"
        },
        "profile_range": {
          "description": "Profile parameter interval.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "profile_frame": {
          "description": "Optional explicit profile frame.",
          "type": "array",
          "prefixItems": [
            {
              "$ref": "#/$defs/Point3"
            },
            {
              "$ref": "#/$defs/Vector3"
            }
          ],
          "minItems": 2,
          "maxItems": 2
        },
        "origin": {
          "description": "Sweep frame origin.",
          "$ref": "#/$defs/Point3"
        },
        "directions": {
          "description": "Three ordered sweep frame directions.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 3,
          "maxItems": 3
        },
        "trajectory_flag": {
          "description": "Native trajectory boolean.",
          "type": "boolean"
        },
        "path_range": {
          "description": "Path parameter interval in model length units.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "path_parameter": {
          "description": "Native trajectory scalar.",
          "type": "number",
          "format": "double"
        },
        "singularity": {
          "description": "Native singularity enum.",
          "type": "integer",
          "format": "int64"
        },
        "support_surface": {
          "description": "Support surface controlling the sweep.",
          "$ref": "#/$defs/SurfaceId"
        },
        "auxiliary_curve": {
          "description": "Optional auxiliary curve.",
          "$ref": "#/$defs/CurveId"
        },
        "support_flag": {
          "description": "Native support-side boolean.",
          "type": "boolean"
        },
        "legacy_flag": {
          "description": "Legacy pre-219 trailing boolean when present.",
          "type": "boolean"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "mode",
        "profile_range",
        "origin",
        "directions",
        "trajectory_flag",
        "path_range",
        "path_parameter",
        "singularity",
        "support_surface",
        "support_flag"
      ]
    },
    {
      "description": "Explicit-prefix sweep layout controlled by recursive laws.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "law_driven"
        },
        "mode": {
          "description": "Native explicit-layout integer.",
          "type": "integer",
          "format": "int64"
        },
        "profile_range": {
          "description": "Profile parameter interval.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "profile_frame": {
          "description": "Optional explicit profile frame.",
          "type": "array",
          "prefixItems": [
            {
              "$ref": "#/$defs/Point3"
            },
            {
              "$ref": "#/$defs/Vector3"
            }
          ],
          "minItems": 2,
          "maxItems": 2
        },
        "origin": {
          "description": "Sweep frame origin.",
          "$ref": "#/$defs/Point3"
        },
        "directions": {
          "description": "Three ordered sweep frame directions.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 3,
          "maxItems": 3
        },
        "first_law": {
          "description": "Leading recursive sweep law.",
          "$ref": "#/$defs/LawExpression"
        },
        "first_mode": {
          "description": "Native integer after the leading law.",
          "type": "integer",
          "format": "int64"
        },
        "first_range": {
          "description": "First law parameter interval.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "law_direction": {
          "description": "Native law direction.",
          "$ref": "#/$defs/Vector3"
        },
        "path_mode": {
          "description": "Native path integer.",
          "type": "integer",
          "format": "int64"
        },
        "path_flag": {
          "description": "Native path boolean.",
          "type": "boolean"
        },
        "path_range": {
          "description": "Path parameter interval.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "path_parameter": {
          "description": "Native path scalar.",
          "type": "number",
          "format": "double"
        },
        "second_law_flag": {
          "description": "Native second-law boolean.",
          "type": "boolean"
        },
        "second_law": {
          "description": "Trailing recursive sweep law.",
          "$ref": "#/$defs/LawExpression"
        },
        "formula_mode": {
          "description": "Native integer before the formula.",
          "type": "integer",
          "format": "int64"
        },
        "formula": {
          "description": "Parametric trajectory formula.",
          "$ref": "#/$defs/LawFormula"
        },
        "trailing_flag": {
          "description": "Native trailing boolean.",
          "type": "boolean"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "mode",
        "profile_range",
        "origin",
        "directions",
        "first_law",
        "first_mode",
        "first_range",
        "law_direction",
        "path_mode",
        "path_flag",
        "path_range",
        "path_parameter",
        "second_law_flag",
        "second_law",
        "formula_mode",
        "formula",
        "trailing_flag"
      ]
    }
  ]
}
```

### `TSplineSubtransform`

```json
{
  "description": "Native T-spline subtransform storage form.",
  "oneOf": [
    {
      "description": "Inline line-oriented T-spline program and companion values.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "inline"
        },
        "program": {
          "description": "Line-oriented topology and geometry program.",
          "type": "string"
        },
        "separator": {
          "description": "Optional native separator boolean.",
          "type": "boolean",
          "default": null
        },
        "values": {
          "description": "Companion values program.",
          "type": "string"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "program",
        "values"
      ]
    },
    {
      "description": "Resolved reference to an earlier subtype-table entry.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "reference"
        },
        "index": {
          "description": "Native subtype-table index.",
          "$ref": "#/$defs/SubtypeTableIndex"
        },
        "resolved": {
          "description": "Resolved shared program.",
          "$ref": "#/$defs/InlineTSplineSubtransform"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "index",
        "resolved"
      ]
    }
  ]
}
```

### `TSplineSurfaceConstruction`

```json
{
  "description": "Complete native `t_spl_sur` wrapper.",
  "type": "object",
  "properties": {
    "parameter_ranges": {
      "description": "U and V native parameter intervals, `None` in a direction where the\nsource records none.",
      "type": "array",
      "items": {
        "type": [
          "array",
          "null"
        ],
        "items": {
          "type": "number",
          "format": "double"
        },
        "minItems": 2,
        "maxItems": 2
      },
      "minItems": 2,
      "maxItems": 2
    },
    "type_code": {
      "description": "Native T-spline type integer.",
      "type": "integer",
      "format": "int64"
    },
    "subtransform": {
      "description": "Inline or referenced shared subtransform object.",
      "$ref": "#/$defs/TSplineSubtransform"
    },
    "trailing_value": {
      "description": "Native trailing integer.",
      "type": "integer",
      "format": "int64"
    },
    "discontinuities": {
      "description": "Six ordered solved-surface discontinuity arrays.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "discontinuity_flag": {
      "description": "Native discontinuity tail flag.",
      "type": "boolean"
    },
    "cache": {
      "description": "Cache contract: the revision-gated form, or the legacy solved-cache\ntolerance this construction states instead. Absent: it states\nneither. The revision layout stores the shared tail first, then four\noptional parameter values (`support_bounds`), the type code as an enum,\nthe nested subtransform scope, and the trailing integer.",
      "$ref": "#/$defs/CacheContract_RevisionSurfaceForm_VariableFlags_Real"
    }
  },
  "additionalProperties": false,
  "required": [
    "parameter_ranges",
    "type_code",
    "subtransform",
    "trailing_value",
    "discontinuities",
    "discontinuity_flag"
  ]
}
```

### `TaperSurfaceKind`

```json
{
  "description": "Subtype-specific tail of a native taper spline surface.",
  "oneOf": [
    {
      "description": "Standard taper without a subtype-specific tail.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "standard"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Orthogonal taper with a native sense flag.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "orthogonal"
        },
        "sense": {
          "description": "Native orientation sense.",
          "type": "boolean"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "sense"
      ]
    },
    {
      "description": "Edge taper with a model-space draft vector.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "edge"
        },
        "draft": {
          "description": "Native draft vector.",
          "$ref": "#/$defs/Vector3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "draft"
      ]
    },
    {
      "description": "Shadow taper with a pre-factored draft angle.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "shadow"
        },
        "draft": {
          "description": "Native draft vector.",
          "$ref": "#/$defs/Vector3"
        },
        "sine": {
          "description": "Stored draft-angle sine.",
          "type": "number",
          "format": "double"
        },
        "cosine": {
          "description": "Stored draft-angle cosine.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "draft",
        "sine",
        "cosine"
      ]
    },
    {
      "description": "Ruled taper with a pre-factored angle and factor.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "ruled"
        },
        "draft": {
          "description": "Native draft vector.",
          "$ref": "#/$defs/Vector3"
        },
        "sine": {
          "description": "Stored draft-angle sine.",
          "type": "number",
          "format": "double"
        },
        "cosine": {
          "description": "Stored draft-angle cosine.",
          "type": "number",
          "format": "double"
        },
        "factor": {
          "description": "Native ruled-taper factor.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "draft",
        "sine",
        "cosine",
        "factor"
      ]
    },
    {
      "description": "Swept taper with a pre-factored draft angle.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "swept"
        },
        "draft": {
          "description": "Native draft vector.",
          "$ref": "#/$defs/Vector3"
        },
        "sine": {
          "description": "Stored draft-angle sine.",
          "type": "number",
          "format": "double"
        },
        "cosine": {
          "description": "Stored draft-angle cosine.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "draft",
        "sine",
        "cosine"
      ]
    }
  ]
}
```

### `TolerantIntersectionConstruction`

```json
{
  "description": "Finite endpoint witnesses and distinct supports of a tolerant intersection.",
  "type": "object",
  "properties": {
    "supports": {
      "description": "Distinct support surfaces of the intersection.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/SurfaceId"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "endpoints": {
      "description": "Model-space endpoint witnesses.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/Point3"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "tolerance": {
      "description": "Finite non-negative intersection tolerance.",
      "type": "number",
      "format": "double"
    }
  },
  "additionalProperties": false,
  "required": [
    "supports",
    "endpoints",
    "tolerance"
  ]
}
```

### `TolerantIntersectionParameterization`

```json
{
  "description": "Complete neutral parameterization of one topology-bounded intersection.",
  "type": "object",
  "properties": {
    "pcurves": {
      "description": "Coincident support charts in support order.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/PcurveGeometry"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "parameter_range": {
      "description": "Common finite solved-curve interval.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    }
  },
  "additionalProperties": false,
  "required": [
    "pcurves",
    "parameter_range"
  ]
}
```

### `TorusParameterFrame`

```json
{
  "description": "A torus parameter frame other than the standard one.",
  "oneOf": [
    {
      "description": "The source parameters run in the opposite handedness.",
      "type": "string",
      "const": "reversed"
    }
  ]
}
```

### `UnitVector3`

```json
{
  "description": "A direction with unit length within the analytic frame tolerance.",
  "type": "object",
  "properties": {
    "x": {
      "description": "X component.",
      "type": "number",
      "format": "double"
    },
    "y": {
      "description": "Y component.",
      "type": "number",
      "format": "double"
    },
    "z": {
      "description": "Z component.",
      "type": "number",
      "format": "double"
    }
  },
  "additionalProperties": false,
  "required": [
    "x",
    "y",
    "z"
  ]
}
```

### `VariableBlendBareCrossSection`

```json
{
  "description": "Native zero-width variable-blend cross-section selectors whose framing is\nestablished while their geometric laws remain unclassified.",
  "oneOf": [
    {
      "description": "Native selector `2`.",
      "type": "string",
      "const": "selector2"
    },
    {
      "description": "Native selector `4`.",
      "type": "string",
      "const": "selector4"
    },
    {
      "description": "Native selector `5`.",
      "type": "string",
      "const": "selector5"
    },
    {
      "description": "Native selector `6`.",
      "type": "string",
      "const": "selector6"
    }
  ]
}
```

### `VariableBlendCache`

```json
{
  "description": "Approximation state and its dependent fit contract for a variable blend.",
  "oneOf": [
    {
      "description": "A nonzero approximation-current flag with an active fit contract.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "current"
        },
        "shape_prefix": {
          "description": "Native approximation-current flag.",
          "type": "integer",
          "format": "int64",
          "not": {
            "const": 0
          }
        },
        "fit_tolerance": {
          "description": "Fit tolerance in document length units.",
          "$ref": "#/$defs/FitTolerance"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "shape_prefix",
        "fit_tolerance"
      ]
    },
    {
      "description": "A zero approximation-current flag without an active fit contract.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "stale"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Parameterization in place of a solved cache.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "parameterization"
        },
        "shape_prefix": {
          "description": "Native approximation-current flag, independent of the parameterization.",
          "type": "integer",
          "format": "int64"
        },
        "parameterization": {
          "description": "Surface parameterization.",
          "$ref": "#/$defs/RevisionSurfaceParameterization"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "shape_prefix",
        "parameterization"
      ]
    }
  ]
}
```

### `VariableBlendConstruction`

```json
{
  "description": "Complete native variable-radius blend construction graph.",
  "type": "object",
  "properties": {
    "subtype": {
      "description": "Native surface subtype selecting the variable-blend behavior class.",
      "$ref": "#/$defs/VariableBlendSurfaceSubtype"
    },
    "revision": {
      "description": "Positive serializer-revision integer following the subtype name.",
      "$ref": "#/$defs/PositiveI64"
    },
    "sides": {
      "description": "Two ordered support-side graphs in the rolling-ball side layout.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/RollingBallSide"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "slice": {
      "description": "Stored slice curve.",
      "$ref": "#/$defs/CurveId"
    },
    "slice_range": {
      "description": "Optional parameter endpoints of the slice curve.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "offsets": {
      "description": "Two signed support offsets in document length units.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "radii": {
      "description": "Structurally selected radius-control payloads.",
      "$ref": "#/$defs/VariableBlendRadii"
    },
    "cross_section": {
      "description": "Cross-section clause following the complete radius-law sequence.\nAbsence denotes an elided default circular section; an explicit\ncircular clause remains distinct.",
      "$ref": "#/$defs/VariableBlendCrossSection"
    },
    "u_range": {
      "description": "Support-side parameter interval `(T0, T1)`; both bounds present in\nevery instance.",
      "type": "array",
      "items": {
        "type": "number",
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "v_lower": {
      "description": "Second interval: a lower bound with an unbounded-above marker,\nencoded as `(T lo, F)` and decoding to `[Some(lo), None]`. The `F`\nupper-bound marker is an interval bound, not a standalone Boolean.",
      "type": "number",
      "format": "double"
    },
    "shape_parameter": {
      "description": "Requested fit tolerance for the surface cache.",
      "type": "number",
      "format": "double"
    },
    "shape_length": {
      "description": "Achieved fit tolerance for the surface cache, in document units.",
      "type": "number",
      "format": "double"
    },
    "shape_tail": {
      "description": "Native integer immediately before the shared tail's enum.",
      "type": "integer",
      "format": "int64"
    },
    "cache": {
      "description": "Approximation-cache form selected by the shared tail enum.",
      "$ref": "#/$defs/VariableBlendCache"
    },
    "discontinuities": {
      "description": "Six ordered ASM discontinuity arrays closing the shared tail.",
      "type": "array",
      "items": {
        "type": "array",
        "items": {
          "type": "number",
          "format": "double"
        }
      },
      "minItems": 6,
      "maxItems": 6
    },
    "tail_flag": {
      "description": "Native Boolean following the discontinuity arrays.",
      "type": "boolean"
    },
    "tail_extensions": {
      "description": "Three ASM integers following the tail Boolean.",
      "type": "array",
      "items": {
        "type": "integer",
        "format": "int64"
      },
      "minItems": 3,
      "maxItems": 3
    },
    "secondary_curve": {
      "description": "Secondary curve and its bounds, absent for `null_curve`.",
      "$ref": "#/$defs/RollingBallSupportCurve"
    },
    "convexity": {
      "description": "Blend convexity.",
      "$ref": "#/$defs/VariableBlendConvexity"
    },
    "render_mode": {
      "description": "Solved-surface representation.",
      "$ref": "#/$defs/VariableBlendRenderMode"
    },
    "post_range": {
      "description": "Native optional post-shape interval endpoints.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "post_curve": {
      "description": "Native post-shape BS3 curve, absent for `nullbs`.",
      "$ref": "#/$defs/CurveId"
    },
    "post_pcurve": {
      "description": "Native post-shape BS2 pcurve, absent for `nullbs`.",
      "$ref": "#/$defs/PcurveGeometry"
    }
  },
  "additionalProperties": false,
  "required": [
    "subtype",
    "revision",
    "sides",
    "slice",
    "slice_range",
    "offsets",
    "radii",
    "u_range",
    "shape_parameter",
    "shape_length",
    "shape_tail",
    "cache",
    "discontinuities",
    "tail_flag",
    "tail_extensions",
    "convexity",
    "render_mode",
    "post_range"
  ]
}
```

### `VariableBlendConvexity`

```json
{
  "description": "Convexity selected for a variable-radius blend surface.",
  "oneOf": [
    {
      "description": "The blend bends toward the support intersection.",
      "type": "string",
      "const": "convex"
    },
    {
      "description": "The blend bends away from the support intersection.",
      "type": "string",
      "const": "concave"
    }
  ]
}
```

### `VariableBlendCrossSection`

```json
{
  "description": "Cross-section clause following the variable-radius laws.",
  "oneOf": [
    {
      "description": "Circular section with no additional parameters.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "circular"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Thumbweight-controlled section with two ordered shape parameters.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "thumbweights"
        },
        "parameters": {
          "description": "Ordered native shape parameters.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "parameters"
      ]
    },
    {
      "description": "Rounded chamfer with an optional independent rounding-radius law.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "rounded_chamfer"
        },
        "radius": {
          "description": "Rounding-radius law; absent when the clause stores `no_radius`.",
          "$ref": "#/$defs/VariableBlendValue"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Curvature-continuous round with two ordered shape parameters.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "g2_round"
        },
        "parameters": {
          "description": "Ordered native shape parameters.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "parameters"
      ]
    },
    {
      "description": "A zero-width native selector whose record framing is known but whose\ngeometric cross-section law is not classified.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "unclassified_bare"
        },
        "selector": {
          "description": "Exact numeric selector retained from the native record.",
          "$ref": "#/$defs/VariableBlendBareCrossSection"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "selector"
      ]
    }
  ]
}
```

### `VariableBlendInterpolationPoint`

```json
{
  "description": "One interpolation control point in a variable blend-value law.",
  "type": "object",
  "properties": {
    "parameter": {
      "description": "Law parameter.",
      "type": "number",
      "format": "double"
    },
    "radius": {
      "description": "Radius in document length units.",
      "type": "number",
      "format": "double"
    },
    "tangents": {
      "description": "Optional first and second derivative scalars.",
      "type": "array",
      "items": {
        "type": [
          "number",
          "null"
        ],
        "format": "double"
      },
      "minItems": 2,
      "maxItems": 2
    },
    "location": {
      "description": "Model-space control location.",
      "$ref": "#/$defs/Point3"
    },
    "normal": {
      "description": "Control normal.",
      "$ref": "#/$defs/Vector3"
    }
  },
  "additionalProperties": false,
  "required": [
    "parameter",
    "radius",
    "tangents",
    "location",
    "normal"
  ]
}
```

### `VariableBlendRadii`

```json
{
  "description": "Radius-law payloads of a variable blend.",
  "oneOf": [
    {
      "description": "One radius law controls both support sides.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "single"
        },
        "value": {
          "description": "Shared radius law.",
          "$ref": "#/$defs/VariableBlendValue"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "value"
      ]
    },
    {
      "description": "Each support side has an independent radius law.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "two"
        },
        "first": {
          "description": "First support-side radius law.",
          "$ref": "#/$defs/VariableBlendValue"
        },
        "second": {
          "description": "Second support-side radius law.",
          "$ref": "#/$defs/VariableBlendValue"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "first",
        "second"
      ]
    }
  ]
}
```

### `VariableBlendRenderMode`

```json
{
  "description": "Solved-surface representation selected for a variable-radius blend.",
  "oneOf": [
    {
      "description": "The solved surface is the rolling-ball envelope.",
      "type": "string",
      "const": "rolling_ball_envelope"
    },
    {
      "description": "The solved surface is a rolling-ball snapshot.",
      "type": "string",
      "const": "rolling_ball_snapshot"
    }
  ]
}
```

### `VariableBlendSupportKind`

```json
{
  "description": "Geometry role selected by a variable-blend support-side discriminator.",
  "oneOf": [
    {
      "description": "Support defined by a cosine curve.",
      "type": "string",
      "const": "cosine_curve"
    },
    {
      "description": "Support defined by a general curve.",
      "type": "string",
      "const": "curve"
    },
    {
      "description": "Support defined by a point curve.",
      "type": "string",
      "const": "point_curve"
    },
    {
      "description": "Support defined by a surface.",
      "type": "string",
      "const": "surface"
    },
    {
      "description": "Support defined by a zero curve.",
      "type": "string",
      "const": "zero_curve"
    }
  ]
}
```

### `VariableBlendSurfaceSubtype`

```json
{
  "description": "Native variable-radius blend surface subtype.",
  "oneOf": [
    {
      "description": "General variable-blend surface.",
      "type": "string",
      "const": "variable_blend"
    },
    {
      "description": "Surface-to-surface variable blend.",
      "type": "string",
      "const": "surface_surface"
    },
    {
      "description": "Curve-to-curve variable blend.",
      "type": "string",
      "const": "curve_curve"
    },
    {
      "description": "Curve-to-surface variable blend.",
      "type": "string",
      "const": "curve_surface"
    },
    {
      "description": "Free surface-curve variable blend.",
      "type": "string",
      "const": "surface_curve_free"
    }
  ]
}
```

### `VariableBlendTerminal`

```json
{
  "description": "Numeric or symbolic terminal of a functional blend-value law.",
  "oneOf": [
    {
      "description": "Native double token.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "double"
        },
        "value": {
          "type": "number",
          "format": "double"
        }
      },
      "required": [
        "kind",
        "value"
      ],
      "additionalProperties": false
    },
    {
      "description": "Native string token.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "text"
        },
        "value": {
          "type": "string"
        }
      },
      "required": [
        "kind",
        "value"
      ],
      "additionalProperties": false
    }
  ]
}
```

### `VariableBlendValue`

```json
{
  "description": "Complete recursive native `getBlendValues` payload.",
  "type": "object",
  "properties": {
    "modern_flag": {
      "description": "Native Boolean following the calibrated enum.",
      "type": "boolean"
    },
    "calibrated": {
      "description": "Native calibrated enum.",
      "type": "integer",
      "format": "int64"
    },
    "payload": {
      "description": "Type-specific payload with its native sub-discriminator.",
      "$ref": "#/$defs/VariableBlendValuePayload"
    }
  },
  "additionalProperties": false,
  "required": [
    "modern_flag",
    "calibrated",
    "payload"
  ]
}
```

### `VariableBlendValuePayload`

```json
{
  "description": "Type-specific payload of a variable blend value.\n\nEach arm carries the native sub-discriminator it admits: the edge-offset\narm is one of two codes, so an edge-offset value with any other\nsub-discriminator has no spelling.",
  "oneOf": [
    {
      "description": "Law-domain parameter range and two endpoint radii.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "two_ends"
        },
        "discriminator": {
          "description": "Native sub-discriminator preceding the calibrated enum.",
          "type": "integer",
          "format": "int64"
        },
        "parameters": {
          "description": "Law-domain parameter range (lower, upper).",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "radii": {
          "description": "Endpoint radii in document length units.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "discriminator",
        "parameters",
        "radii"
      ]
    },
    {
      "description": "Fixed-width branch: the parameter-range bounds and the chamfer width\nscalar, stored unscaled.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "fixed_width"
        },
        "discriminator": {
          "description": "Native sub-discriminator preceding the calibrated enum.",
          "type": "integer",
          "format": "int64"
        },
        "parameters": {
          "description": "Parameter-range lower and upper bounds.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "width": {
          "description": "Chamfer width.",
          "type": "number",
          "format": "double"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "discriminator",
        "parameters",
        "width"
      ]
    },
    {
      "description": "Edge-offset branch.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "edge_offset"
        },
        "discriminator": {
          "description": "Native sub-discriminator preceding the calibrated enum.",
          "$ref": "#/$defs/EdgeOffsetDiscriminator"
        },
        "scalars": {
          "description": "Ordered native scalar payload.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "lengths": {
          "description": "Ordered length payload in document units.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 1,
          "maxItems": 1
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "discriminator",
        "scalars",
        "lengths"
      ]
    },
    {
      "description": "Functional radius law carried by a BS2 pcurve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "functional"
        },
        "discriminator": {
          "description": "Native sub-discriminator preceding the calibrated enum.",
          "type": "integer",
          "format": "int64"
        },
        "parameter": {
          "description": "Leading scalar.",
          "type": "number",
          "format": "double"
        },
        "radius": {
          "description": "Leading length in document units.",
          "type": "number",
          "format": "double"
        },
        "function": {
          "description": "Scalar function whose first coordinate is radius in document units.",
          "$ref": "#/$defs/PcurveGeometry"
        },
        "terminal": {
          "description": "Numeric or symbolic terminal value. Absent when the payload ends\nat its function and the next token is the enclosing record's\ncross-section selector.",
          "$ref": "#/$defs/VariableBlendTerminal"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "discriminator",
        "parameter",
        "radius",
        "function"
      ]
    },
    {
      "description": "Constant law followed by a recursive chamfer value.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "constant"
        },
        "discriminator": {
          "description": "Native sub-discriminator preceding the calibrated enum.",
          "type": "integer",
          "format": "int64"
        },
        "parameters": {
          "description": "Ordered native scalars.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "radius": {
          "description": "Radius in document length units.",
          "type": "number",
          "format": "double"
        },
        "variable_chamfer": {
          "description": "Native variable-chamfer enum.",
          "type": "integer",
          "format": "int64"
        },
        "chamfer_type": {
          "description": "Native chamfer-type enum.",
          "type": "integer",
          "format": "int64"
        },
        "nested": {
          "description": "Recursively nested blend value.",
          "$ref": "#/$defs/VariableBlendValue"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "discriminator",
        "parameters",
        "radius",
        "variable_chamfer",
        "chamfer_type",
        "nested"
      ]
    },
    {
      "description": "Interpolated radius law.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "interpolated"
        },
        "discriminator": {
          "description": "Native sub-discriminator preceding the calibrated enum.",
          "type": "integer",
          "format": "int64"
        },
        "parameter": {
          "description": "Leading scalar.",
          "type": "number",
          "format": "double"
        },
        "radius": {
          "description": "Leading radius in document length units.",
          "type": "number",
          "format": "double"
        },
        "function": {
          "description": "Scalar function whose first coordinate is radius in document units.",
          "$ref": "#/$defs/PcurveGeometry"
        },
        "enum_count": {
          "description": "Native extension enum, stored ahead of the radius-point count. It\ngates nothing; the payload ends at the last radius point.",
          "type": "integer",
          "format": "int64"
        },
        "enum_tagged": {
          "description": "Whether the extension enum is stored as a `0x15` enum token\n(revision-gated streams) rather than a `0x04` integer.",
          "type": "boolean"
        },
        "points": {
          "description": "Counted radius-point array: each control carries a parameter,\nradius, two derivative scalars, a position, and a vector.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/VariableBlendInterpolationPoint"
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "discriminator",
        "parameter",
        "radius",
        "function",
        "enum_count",
        "enum_tagged",
        "points"
      ]
    }
  ]
}
```

### `Vector3`

```json
{
  "description": "A 3D vector. Depending on context this may be a direction (often but not\nalways unit length) or a length-bearing displacement.",
  "type": "object",
  "properties": {
    "x": {
      "description": "X component.",
      "type": "number",
      "format": "double"
    },
    "y": {
      "description": "Y component.",
      "type": "number",
      "format": "double"
    },
    "z": {
      "description": "Z component.",
      "type": "number",
      "format": "double"
    }
  },
  "additionalProperties": false,
  "required": [
    "x",
    "y",
    "z"
  ]
}
```

### `VectorOffsetRoles`

```json
{
  "description": "Codes attached to the two native vector-offset roles.",
  "type": "object",
  "properties": {
    "source": {
      "description": "Code of the source role.",
      "type": "integer",
      "format": "int64"
    },
    "offset": {
      "description": "Code of the offset role.",
      "type": "integer",
      "format": "int64"
    }
  },
  "additionalProperties": false,
  "required": [
    "source",
    "offset"
  ]
}
```

### `VertexBlendBoundary`

```json
{
  "description": "One boundary record in a native vertex-blend patch.",
  "type": "object",
  "properties": {
    "boundary_type": {
      "description": "Native cross flag. The wire form is a logical, so the value is the\ntag itself and no payload follows.",
      "type": "boolean"
    },
    "magic": {
      "description": "Native magic direction with finite components, stored as read. It is a\ndirection, never a length, so it carries no unit scale.",
      "$ref": "#/$defs/Vector3"
    },
    "u_smoothing": {
      "description": "Native U-smoothing flag, a logical on the wire.",
      "type": "boolean"
    },
    "v_smoothing": {
      "description": "Native V-smoothing flag, a logical on the wire.",
      "type": "boolean"
    },
    "fullness": {
      "description": "Native fullness scalar.",
      "type": "number",
      "format": "double"
    },
    "geometry": {
      "description": "Structurally selected boundary geometry.",
      "$ref": "#/$defs/VertexBlendBoundaryGeometry"
    }
  },
  "additionalProperties": false,
  "required": [
    "boundary_type",
    "magic",
    "u_smoothing",
    "v_smoothing",
    "fullness",
    "geometry"
  ]
}
```

### `VertexBlendBoundaryGeometry`

```json
{
  "description": "Type-specific geometry of a vertex-blend boundary.",
  "oneOf": [
    {
      "description": "Curve boundary with a circle/ellipse/unknown twist form.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "circle"
        },
        "curve": {
          "description": "Boundary curve.",
          "$ref": "#/$defs/CurveId"
        },
        "curve_endpoints": {
          "description": "Optional native curve parameter endpoints stored by the\nrevision-gated layout.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "twists": {
          "description": "Twist payload. Pre-revision layouts store model-space locations;\nthe revision-gated layout stores unscaled twist vectors.",
          "$ref": "#/$defs/VertexBlendTwists"
        },
        "parameters": {
          "description": "Two ordered curve parameters.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "sense": {
          "description": "Native sense flag, a logical on the wire.",
          "type": "boolean"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "curve",
        "curve_endpoints",
        "twists",
        "parameters",
        "sense"
      ]
    },
    {
      "description": "Degenerate boundary at a model-space location.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "degenerate"
        },
        "location": {
          "description": "Degenerate location.",
          "$ref": "#/$defs/Point3"
        },
        "normals": {
          "description": "Two ordered boundary normals.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Vector3"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "location",
        "normals"
      ]
    },
    {
      "description": "Surface pcurve boundary.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "pcurve"
        },
        "surface": {
          "description": "Support surface.",
          "$ref": "#/$defs/SurfaceId"
        },
        "support_bounds": {
          "description": "Optional U/V bound fields stored after the support by the\nrevision-gated layout.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 4,
          "maxItems": 4
        },
        "pcurve": {
          "description": "Native BS2 pcurve, absent for `nullbs`.",
          "$ref": "#/$defs/PcurveGeometry"
        },
        "sense": {
          "description": "Native sense flag, a logical on the wire.",
          "type": "boolean"
        },
        "fit_tolerance": {
          "description": "Parameter-space fit tolerance.",
          "$ref": "#/$defs/FitTolerance"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "surface",
        "support_bounds",
        "sense",
        "fit_tolerance"
      ]
    },
    {
      "description": "Planar boundary described by a normal and curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "plane"
        },
        "normal": {
          "description": "Plane normal.",
          "$ref": "#/$defs/Vector3"
        },
        "parameters": {
          "description": "Two ordered plane parameters.",
          "type": "array",
          "items": {
            "type": "number",
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "curve": {
          "description": "Boundary curve.",
          "$ref": "#/$defs/CurveId"
        },
        "curve_endpoints": {
          "description": "Optional native curve parameter endpoints stored by the\nrevision-gated layout.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "normal",
        "parameters",
        "curve",
        "curve_endpoints"
      ]
    },
    {
      "description": "Exact 3D boundary curve paired with its unit-offset normal curve.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "exact"
        },
        "curve": {
          "description": "Boundary curve.",
          "$ref": "#/$defs/CurveId"
        },
        "curve_endpoints": {
          "description": "Optional native curve parameter endpoints stored by the\nrevision-gated layout.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        },
        "offset_curve": {
          "description": "Offset curve displaced along the adjacent surface normal\n(`curve + normal`).",
          "$ref": "#/$defs/CurveId"
        },
        "offset_curve_endpoints": {
          "description": "Optional native offset-curve parameter endpoints stored by the\nrevision-gated layout.",
          "type": "array",
          "items": {
            "type": [
              "number",
              "null"
            ],
            "format": "double"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "curve",
        "curve_endpoints",
        "offset_curve",
        "offset_curve_endpoints"
      ]
    }
  ]
}
```

### `VertexBlendConstruction`

```json
{
  "description": "Complete native vertex-blend surface construction.",
  "type": "object",
  "properties": {
    "revision": {
      "description": "Positive serializer-revision integer selecting the revision-gated\nlayout; absent from the pre-revision layout.",
      "$ref": "#/$defs/PositiveI64"
    },
    "boundaries": {
      "description": "Ordered boundary records.",
      "type": "array",
      "items": {
        "$ref": "#/$defs/VertexBlendBoundary"
      }
    },
    "grid_size": {
      "description": "Native grid-size integer.",
      "type": "integer",
      "format": "int64"
    },
    "fit_tolerance": {
      "description": "Native model-space fit tolerance.",
      "$ref": "#/$defs/FitTolerance"
    }
  },
  "additionalProperties": false,
  "required": [
    "boundaries",
    "grid_size",
    "fit_tolerance"
  ]
}
```

### `VertexBlendTwists`

```json
{
  "description": "Twist payload selected by a vertex-blend circle form.",
  "oneOf": [
    {
      "description": "Native form zero: no twist entries.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "none"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind"
      ]
    },
    {
      "description": "Native form one: one twist entry.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "one"
        },
        "twist": {
          "description": "The one twist entry.",
          "$ref": "#/$defs/Point3"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "twist"
      ]
    },
    {
      "description": "Native form three: two ordered twist entries.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "two"
        },
        "twists": {
          "description": "The two ordered twist entries.",
          "type": "array",
          "items": {
            "$ref": "#/$defs/Point3"
          },
          "minItems": 2,
          "maxItems": 2
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "twists"
      ]
    }
  ]
}
```

### `WeightedPolarNurbsPole`

```json
{
  "description": "One rational polar pole: its radial and axial halves and its weight.",
  "type": "object",
  "properties": {
    "radial": {
      "description": "Euclidean radial-plane pole.",
      "$ref": "#/$defs/Point2"
    },
    "axial": {
      "description": "Axial pole value.",
      "type": "number",
      "format": "double"
    },
    "weight": {
      "description": "Rational weight at this pole.",
      "$ref": "#/$defs/NonZeroReal"
    }
  },
  "additionalProperties": false,
  "required": [
    "radial",
    "axial",
    "weight"
  ]
}
```

### `WeightedPole2`

```json
{
  "description": "One rational pole in parameter space: its position and its weight.",
  "type": "object",
  "properties": {
    "point": {
      "description": "Pole position in parameter space.",
      "$ref": "#/$defs/Point2"
    },
    "weight": {
      "description": "Rational weight at this pole.",
      "$ref": "#/$defs/NonZeroReal"
    }
  },
  "additionalProperties": false,
  "required": [
    "point",
    "weight"
  ]
}
```

### `WeightedPole3`

```json
{
  "description": "One rational pole in model space: its position and its weight.",
  "type": "object",
  "properties": {
    "point": {
      "description": "Pole position in model space.",
      "$ref": "#/$defs/Point3"
    },
    "weight": {
      "description": "Rational weight at this pole.",
      "$ref": "#/$defs/NonZeroReal"
    }
  },
  "additionalProperties": false,
  "required": [
    "point",
    "weight"
  ]
}
```
