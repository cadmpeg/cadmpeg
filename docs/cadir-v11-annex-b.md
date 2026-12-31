<!-- SPDX-License-Identifier: CC-BY-4.0 -->

## Annex B. Sidecar types stated by schema

Each type below is given by the JSON Schema of its wire form in the decode sidecar (§3.1, The sidecar file): `SourceFidelity` and each type it holds that this document does not state elsewhere. The types are generated from the reference implementation when this document was released and frozen with it, under the opening paragraph of Annex A; a change to one is a change of wire (§3.6). Annex B is part of this document.

### `AnnotationProvenance`

```json
{
  "description": "The source location of an annotated record.",
  "type": "object",
  "properties": {
    "stream": {
      "description": "Container stream that holds the record.",
      "$ref": "#/$defs/StreamName"
    },
    "offset": {
      "description": "Byte offset of the record within its source stream, when known.",
      "type": "integer",
      "format": "uint64",
      "minimum": 0
    },
    "tag": {
      "description": "Source record or class name, when the decoder can attribute one.",
      "type": "string"
    }
  },
  "additionalProperties": false,
  "required": [
    "stream"
  ]
}
```

### `Annotations`

```json
{
  "description": "Document-wide provenance and exactness tables keyed by annotation key.\n\nThe key of a top-level entity is its globally unique entity id. The key\nof a record inside the delta of an evaluation or a process state is the\nid of that evaluation or process state, one space, and the record's id.\nValidation reports a key whose qualifier names no evaluation or process\nstate with a delta, or whose record that delta does not hold, as it\nreports a key that names no entity.\n\nAn entity absent from `exactness` is byte-exact.",
  "type": "object",
  "properties": {
    "provenance": {
      "description": "Source location for each annotated entity.",
      "type": "object",
      "additionalProperties": {
        "$ref": "#/$defs/AnnotationProvenance"
      }
    },
    "exactness": {
      "description": "Non-byte-exact entity or field annotations.",
      "type": "object",
      "additionalProperties": {
        "$ref": "#/$defs/ExactnessNote"
      }
    }
  },
  "additionalProperties": false,
  "required": [
    "provenance",
    "exactness"
  ]
}
```

### `ArenaClass`

```json
{
  "description": "The class of a neutral arena.",
  "oneOf": [
    {
      "description": "The current geometry, product structure, presentation, physics,\nassets, drawings, and PMI.",
      "type": "string",
      "const": "model"
    },
    {
      "description": "The design that built the model: features, sketches, parameters,\nconfigurations, spreadsheets, and their topology bindings.",
      "type": "string",
      "const": "design"
    },
    {
      "description": "The manufacturing process that makes the model.",
      "type": "string",
      "const": "process"
    }
  ]
}
```

### `Exactness`

```json
{
  "description": "How an entity or field value was established from its source.",
  "oneOf": [
    {
      "description": "Stated by the source. A change of only the unit, the number format, or\nthe stored convention for the same quantity keeps a value byte-exact.",
      "type": "string",
      "const": "byte_exact"
    },
    {
      "description": "Computed deterministically from other values.",
      "type": "string",
      "const": "derived"
    },
    {
      "description": "Supplied from context or convention where the source states no value.",
      "type": "string",
      "const": "inferred"
    },
    {
      "description": "Origin or trustworthiness could not be established.",
      "type": "string",
      "const": "unknown"
    }
  ]
}
```

### `ExactnessNote`

```json
{
  "description": "Exactness for an entity and sparse overrides for its serialized fields.",
  "oneOf": [
    {
      "description": "The entity itself is not byte-exact; listed fields override it.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "entity"
        },
        "entity": {
          "description": "Exactness of the entity except where overridden by `fields`.",
          "$ref": "#/$defs/Inexactness"
        },
        "fields": {
          "description": "Exactness overrides keyed by serde field path.",
          "type": "object",
          "additionalProperties": false,
          "patternProperties": {
            "[\\s\\S]": {
              "$ref": "#/$defs/Exactness"
            }
          }
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "entity",
        "fields"
      ]
    },
    {
      "description": "The entity is byte-exact apart from the listed fields.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "fields"
        },
        "fields": {
          "description": "Exactness overrides keyed by serde field path.",
          "$ref": "#/$defs/NonEmptyMap"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "fields"
      ]
    }
  ]
}
```

### `Inexactness`

```json
{
  "description": "Exactness of an entity that is not byte-exact.",
  "oneOf": [
    {
      "description": "Computed deterministically from other values.",
      "type": "string",
      "const": "derived"
    },
    {
      "description": "Filled in from context or convention rather than an explicit source field.",
      "type": "string",
      "const": "inferred"
    },
    {
      "description": "Origin or trustworthiness could not be established.",
      "type": "string",
      "const": "unknown"
    }
  ]
}
```

### `NonEmptyMap`

```json
{
  "description": "Field exactness overrides, at least one.",
  "type": "object",
  "additionalProperties": false,
  "patternProperties": {
    "[\\s\\S]": {
      "$ref": "#/$defs/Exactness"
    }
  },
  "minProperties": 1
}
```

### `RetainedBytes`

```json
{
  "description": "The retained image of a source record: its bytes, or the length and digest\nof bytes that are not retained.",
  "oneOf": [
    {
      "description": "The source bytes themselves. Their length and digest are functions of\nthem, so neither is stored.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "inline"
        },
        "data": {
          "description": "Retained source bytes.",
          "type": "string"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "data"
      ]
    },
    {
      "description": "Unavailable source bytes, described by their length and digest.",
      "type": "object",
      "properties": {
        "kind": {
          "type": "string",
          "const": "digest"
        },
        "byte_len": {
          "description": "Number of source bytes.",
          "type": "integer",
          "format": "uint64",
          "minimum": 0
        },
        "sha256": {
          "description": "Lowercase hexadecimal SHA-256 of the source bytes.",
          "$ref": "#/$defs/Sha256Digest"
        }
      },
      "additionalProperties": false,
      "required": [
        "kind",
        "byte_len",
        "sha256"
      ]
    }
  ]
}
```

### `RetainedSourceRecord`

```json
{
  "description": "Source bytes retained for native recovery or replay.\n\nThe record is addressed by its id in\n[`SourceFidelity::retained_records`], so it carries no id of its own.",
  "type": "object",
  "properties": {
    "stream": {
      "description": "Source stream containing the record.",
      "type": "string"
    },
    "offset": {
      "description": "First byte offset in the source stream.",
      "type": "integer",
      "format": "uint64",
      "minimum": 0
    },
    "bytes": {
      "description": "Retained image of the source bytes.",
      "$ref": "#/$defs/RetainedBytes"
    },
    "untyped": {
      "description": "Content classes the bytes can hold where the decoder keeps the record\nwithout decoding it.",
      "type": "array",
      "uniqueItems": true,
      "items": {
        "$ref": "#/$defs/ArenaClass"
      }
    }
  },
  "additionalProperties": false,
  "required": [
    "stream",
    "offset",
    "bytes",
    "untyped"
  ]
}
```

### `SourceFidelity`

```json
{
  "description": "Decode-time source digests, annotations, and retained native records.\n\nRetained identities are admitted only through checked insertion.\n\n```compile_fail\nuse cadmpeg_ir::hash::digest::Sha256Digest;\nlet mut fidelity = cadmpeg_ir::SourceFidelity::new(Sha256Digest::digest(b\"source\"));\nfidelity.retained_records().clear();\n```",
  "type": "object",
  "properties": {
    "decode_digest": {
      "description": "SHA-256 of the decode's root file.",
      "$ref": "#/$defs/Sha256Digest"
    },
    "file_digests": {
      "description": "SHA-256 of each component file, keyed by its `File` definition.",
      "type": "object",
      "additionalProperties": false,
      "patternProperties": {
        "^[a-z0-9]+:[^:#\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]+:[^:#\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]+#[^#\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]+(?![\\s\\S])": {
          "$ref": "#/$defs/Sha256Digest"
        }
      }
    },
    "content_digest": {
      "description": "SHA-256 of the canonical JSON of the document the decode returned,\nabsent where that document has no canonical JSON.",
      "default": null,
      "$ref": "#/$defs/Sha256Digest"
    },
    "codec_digests": {
      "description": "The decoding codec's narrower digests, keyed as its format\nspecification lists.",
      "type": "object",
      "additionalProperties": false,
      "patternProperties": {
        "[^\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]": {
          "$ref": "#/$defs/Sha256Digest"
        }
      }
    },
    "unrepresented": {
      "description": "Union of the retained records' untyped classes.",
      "type": "array",
      "uniqueItems": true,
      "items": {
        "$ref": "#/$defs/ArenaClass"
      }
    },
    "annotations": {
      "description": "Sparse source locations and conversion exactness.",
      "$ref": "#/$defs/Annotations"
    },
    "retained_records": {
      "description": "Native records retained for recovery or replay, keyed by record id.",
      "type": "object",
      "additionalProperties": false,
      "patternProperties": {
        "^[a-z0-9]+:[^:#\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]+:[^:#\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]+#[^#\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000]+(?![\\s\\S])": {
          "$ref": "#/$defs/RetainedSourceRecord"
        }
      }
    }
  },
  "additionalProperties": false,
  "required": [
    "decode_digest",
    "file_digests",
    "codec_digests",
    "unrepresented",
    "annotations",
    "retained_records"
  ]
}
```

### `StreamName`

```json
{
  "description": "Name of a container stream inside a source format.",
  "type": "string",
  "minLength": 1
}
```
