// SPDX-License-Identifier: Apache-2.0
//! Parsed data structures for `looks`-owned `AutoCAD` `.dwg` objects.

use crate::bits::DwgColor;

/// Material color channel (`flag`: 0 current, 1 override RGB).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct MaterialColor {
    pub(crate) flag: u8,
    pub(crate) factor: f64,
    pub(crate) rgb: u32,
}

/// Material texture mapper and image/procedural source.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct MaterialMap {
    pub(crate) blend_factor: f64,
    pub(crate) projection: u8,
    pub(crate) tiling: u8,
    pub(crate) auto_transform: u8,
    pub(crate) transform: [f64; 16],
    pub(crate) source: u8,
    pub(crate) filename: Option<String>,
    pub(crate) procedural_mode: Option<u16>,
}

/// `MATERIAL` (`AcDbMaterial`) object.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct MaterialObject {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) ambient: MaterialColor,
    pub(crate) diffuse: MaterialColor,
    pub(crate) diffuse_map: MaterialMap,
    pub(crate) specular: MaterialColor,
    pub(crate) specular_map: MaterialMap,
    pub(crate) specular_gloss_factor: f64,
    pub(crate) reflection_map: MaterialMap,
    pub(crate) opacity_percent: f64,
    pub(crate) opacity_map: MaterialMap,
    pub(crate) bump_map: MaterialMap,
    pub(crate) refraction_index: f64,
    pub(crate) refraction_map: MaterialMap,
    pub(crate) translucence: Option<f64>,
    pub(crate) self_illumination: Option<f64>,
    pub(crate) reflectivity: Option<f64>,
    pub(crate) illumination_model: Option<u32>,
    pub(crate) channel_flags: Option<u32>,
    pub(crate) mode: Option<u32>,
}

/// `VISUALSTYLE` (`AcDbVisualStyle`) object.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct VisualStyleObject {
    pub(crate) description: String,
    pub(crate) style_type: u32,
    pub(crate) face_lighting_model: u32,
    pub(crate) face_lighting_quality: u32,
    pub(crate) face_color_mode: u32,
    pub(crate) face_modifier: u32,
    pub(crate) face_opacity: f64,
    pub(crate) face_specular: f64,
    pub(crate) face_mono_color: DwgColor,
    pub(crate) edge_model: u32,
    pub(crate) edge_style: u32,
    pub(crate) edge_color: DwgColor,
    pub(crate) edge_opacity: f64,
    pub(crate) edge_width: u32,
    pub(crate) edge_overhang: u32,
    pub(crate) edge_jitter: u32,
    pub(crate) edge_silhouette_width: u32,
    pub(crate) edge_isolines: u32,
    pub(crate) display_settings: u32,
    pub(crate) display_brightness: f64,
    pub(crate) display_shadow_type: u32,
    pub(crate) internal_only: bool,
    pub(crate) strokes: Option<String>,
}

/// `LightObject::flags` bit: light is enabled.
pub(crate) const LIGHT_FLAG_STATUS: u8 = 0x01;
/// `LightObject::flags` bit: plot light glyph.
pub(crate) const LIGHT_FLAG_PLOT_GLYPH: u8 = 0x02;
/// `LightObject::flags` bit: use attenuation limits.
pub(crate) const LIGHT_FLAG_USE_ATTENUATION_LIMITS: u8 = 0x04;
/// `LightObject::flags` bit: cast shadows.
pub(crate) const LIGHT_FLAG_CAST_SHADOWS: u8 = 0x08;

/// `LIGHT` (`AcDbLight`) entity.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct LightObject {
    pub(crate) class_version: u32,
    pub(crate) name: String,
    pub(crate) light_type: u32,
    pub(crate) flags: u8,
    pub(crate) color: DwgColor,
    pub(crate) intensity: f64,
    pub(crate) position: [f64; 3],
    pub(crate) target: [f64; 3],
    pub(crate) attenuation_type: u32,
    pub(crate) attenuation_start: f64,
    pub(crate) attenuation_end: f64,
    pub(crate) hotspot_angle: f64,
    pub(crate) falloff_angle: f64,
    pub(crate) shadow_type: u32,
    pub(crate) shadow_map_size: u16,
    pub(crate) shadow_map_softness: u8,
    pub(crate) web_file: Option<String>,
    pub(crate) physical_intensity: Option<f64>,
    pub(crate) lamp_color_temp: Option<f64>,
}

/// `LIGHTLIST` (`AcDbLightList`) object.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct LightListObject {
    pub(crate) class_version: u32,
    pub(crate) lights: Vec<(u64, String)>,
}

/// `SUN` (`AcDbSun`) object.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct SunObject {
    pub(crate) class_version: u32,
    pub(crate) is_on: bool,
    pub(crate) color: DwgColor,
    pub(crate) intensity: f64,
    pub(crate) has_shadow: bool,
    pub(crate) julian_day: u32,
    pub(crate) msecs: u32,
    pub(crate) is_dst: bool,
    pub(crate) shadow_type: u32,
    pub(crate) shadow_map_size: u16,
    pub(crate) shadow_softness: u8,
}

/// `CAMERA` (`AcDbCamera`) entity referencing a `VIEW` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct CameraObject {
    pub(crate) view_handle: Option<u64>,
}

/// `DBCOLOR` (`AcDbColor`) object.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct DbColorObject {
    pub(crate) color: DwgColor,
}

/// `IMAGE` or `WIPEOUT` entity (shared layout).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct RasterImageObject {
    pub(crate) is_wipeout: bool,
    pub(crate) class_version: u32,
    pub(crate) origin: [f64; 3],
    pub(crate) uvec: [f64; 3],
    pub(crate) vvec: [f64; 3],
    pub(crate) image_size: [f64; 2],
    pub(crate) imagedef_handle: Option<u64>,
    pub(crate) display_props: u16,
    pub(crate) clipping: bool,
    pub(crate) brightness: u8,
    pub(crate) contrast: u8,
    pub(crate) fade: u8,
    pub(crate) reactor_handle: Option<u64>,
    pub(crate) clip_mode: bool,
    pub(crate) clip_boundary_type: u16,
    pub(crate) clip_verts: Vec<[f64; 2]>,
}

/// `IMAGEDEF` (`AcDbRasterImageDef`) object.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ImageDefObject {
    pub(crate) class_version: u32,
    pub(crate) image_size: [f64; 2],
    pub(crate) file_path: String,
    pub(crate) is_loaded: bool,
    pub(crate) res_units: u8,
    pub(crate) pixel_size: [f64; 2],
}

/// `IMAGEDEF_REACTOR` object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ImageDefReactorObject {
    pub(crate) class_version: u32,
}

/// `RASTERVARIABLES` object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct RasterVariablesObject {
    pub(crate) class_version: u32,
    pub(crate) display_frame: u16,
    pub(crate) display_quality: u16,
    pub(crate) units: u16,
}

/// `WIPEOUTVARIABLES` object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct WipeoutVariablesObject {
    pub(crate) display_frame: u16,
}

/// Underlay source format family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnderlayKind {
    Pdf,
    Dwf,
    Dgn,
}

impl UnderlayKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Dwf => "dwf",
            Self::Dgn => "dgn",
        }
    }

    pub(crate) const fn media_type(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            Self::Dwf => "model/vnd.dwf",
            Self::Dgn => "application/x-dgn",
        }
    }
}

/// `PDFDEFINITION`, `DWFDEFINITION`, or `DGNDEFINITION` object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnderlayDefObject {
    pub(crate) kind: UnderlayKind,
    pub(crate) filename: String,
    pub(crate) name: String,
}

/// `PDFUNDERLAY`, `DWFUNDERLAY`, or `DGNUNDERLAY` entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UnderlayObject {
    pub(crate) kind: UnderlayKind,
    pub(crate) definition_handle: Option<u64>,
    pub(crate) extrusion: [f64; 3],
    pub(crate) ins_pt: [f64; 3],
    pub(crate) angle: f64,
    pub(crate) scale: [f64; 3],
    pub(crate) flag: u8,
    pub(crate) contrast: u8,
    pub(crate) fade: u8,
    pub(crate) clip_verts: Vec<[f64; 2]>,
    pub(crate) clip_inverts: Vec<[f64; 2]>,
}

/// `OLEFRAME` or `OLE2FRAME` entity.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct OleObject {
    pub(crate) is_ole2: bool,
    pub(crate) ole_type: u16,
    pub(crate) mode: u16,
    pub(crate) lock_aspect: u8,
    pub(crate) corners: Option<[[f64; 3]; 4]>,
    pub(crate) data_size: usize,
    pub(crate) payload: Vec<u8>,
}

/// `SHAPE` entity.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ShapeObject {
    pub(crate) ins_pt: [f64; 3],
    pub(crate) scale: f64,
    pub(crate) rotation: f64,
    pub(crate) width_factor: f64,
    pub(crate) oblique_angle: f64,
    pub(crate) thickness: f64,
    pub(crate) style_id: u16,
    pub(crate) extrusion: [f64; 3],
    pub(crate) style_handle: Option<u64>,
}

/// `POINTCLOUD` or `POINTCLOUDEX` entity metadata.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct PointCloudObject {
    pub(crate) is_ex: bool,
    pub(crate) class_version: u16,
    pub(crate) name: Option<String>,
    pub(crate) saved_filename: Option<String>,
    pub(crate) origin: [f64; 3],
    pub(crate) extents_min: [f64; 3],
    pub(crate) extents_max: [f64; 3],
    pub(crate) num_points: u64,
    pub(crate) def_handle: Option<u64>,
}

/// `POINTCLOUDDEF` or `POINTCLOUDDEFEX` object.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct PointCloudDefObject {
    pub(crate) is_ex: bool,
    pub(crate) class_version: u32,
    pub(crate) source_filename: String,
    pub(crate) is_loaded: bool,
    pub(crate) num_points: u64,
    pub(crate) extents_min: [f64; 3],
    pub(crate) extents_max: [f64; 3],
}

/// `RenderSettingsCommon::flags` bit: materials enabled.
pub(crate) const RS_FLAG_MATERIALS_ENABLED: u8 = 0x01;
/// `RenderSettingsCommon::flags` bit: texture sampling enabled.
pub(crate) const RS_FLAG_TEXTURE_SAMPLING: u8 = 0x02;
/// `RenderSettingsCommon::flags` bit: backfaces enabled.
pub(crate) const RS_FLAG_BACKFACES_ENABLED: u8 = 0x04;
/// `RenderSettingsCommon::flags` bit: shadows enabled.
pub(crate) const RS_FLAG_SHADOWS_ENABLED: u8 = 0x08;

/// Common fields shared by `RENDERSETTINGS`, `MENTALRAYRENDERSETTINGS`, and
/// `RAPIDRTRENDERSETTINGS`.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct RenderSettingsCommon {
    pub(crate) class_version: u32,
    pub(crate) name: String,
    pub(crate) flags: u8,
    pub(crate) preview_image_file_name: String,
    pub(crate) description: String,
    pub(crate) display_index: u32,
}

/// Render settings variants.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RenderSettingsObject {
    Basic {
        common: RenderSettingsCommon,
        is_predefined: Option<bool>,
    },
    MentalRay {
        common: RenderSettingsCommon,
        mr_version: u32,
        sampling_min: u32,
        sampling_max: u32,
        tile_size: u32,
        memory_limit: u32,
        energy_multiplier: f64,
    },
    RapidRt {
        common: RenderSettingsCommon,
        rapidrt_version: u32,
        render_target: u32,
        render_level: u32,
        render_time: u32,
        lighting_model: u32,
        filter_type: u32,
        filter_width: f64,
        filter_height: f64,
        is_predefined: bool,
    },
}

/// `RENDERENVIRONMENT` object.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct RenderEnvironmentObject {
    pub(crate) class_version: u32,
    pub(crate) fog_enabled: bool,
    pub(crate) fog_background_enabled: bool,
    pub(crate) fog_color_rgb: [u8; 3],
    pub(crate) fog_density_near: f64,
    pub(crate) fog_density_far: f64,
    pub(crate) fog_distance_near: f64,
    pub(crate) fog_distance_far: f64,
    pub(crate) environ_image_enabled: bool,
    pub(crate) environ_image_filename: String,
}

/// `RENDERGLOBAL` object.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct RenderGlobalObject {
    pub(crate) class_version: u32,
    pub(crate) procedure: u32,
    pub(crate) destination: u32,
    pub(crate) save_enabled: bool,
    pub(crate) save_filename: String,
    pub(crate) image_width: u32,
    pub(crate) image_height: u32,
    pub(crate) predef_presets_first: bool,
    pub(crate) highlevel_info: bool,
}

/// `RENDERENTRY` object.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct RenderEntryObject {
    pub(crate) class_version: u32,
    pub(crate) image_file_name: String,
    pub(crate) preset_name: String,
    pub(crate) view_name: String,
    pub(crate) dimension_x: u32,
    pub(crate) dimension_y: u32,
    pub(crate) render_time: f64,
    pub(crate) material_count: u32,
    pub(crate) light_count: u32,
    pub(crate) triangle_count: u32,
    pub(crate) display_index: u32,
}

/// Scene background object variants.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BackgroundObject {
    Solid {
        class_version: u32,
        color: u32,
    },
    Gradient {
        class_version: u32,
        color_top: u32,
        color_middle: u32,
        color_bottom: u32,
        horizon: f64,
        height: f64,
        rotation: f64,
    },
    Image {
        class_version: u32,
        filename: String,
        fit_to_screen: bool,
        maintain_aspect_ratio: bool,
        use_tiling: bool,
        offset: [f64; 2],
        scale: [f64; 2],
    },
    GroundPlane {
        class_version: u32,
        colors: [u32; 6],
    },
    Skylight {
        class_version: u32,
        sun_handle: Option<u64>,
    },
    Ibl {
        class_version: u32,
        enable: bool,
        name: String,
        rotation: f64,
        display_image: bool,
        secondary_background: Option<u64>,
    },
}

/// Extended fields attached to `LTYPE` dashes (text and style handle) stored
/// alongside `LtypeEntry` when `ObjectPayload::Slice` is not used.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct LtypeExtras {
    pub(crate) dash_styles: Vec<Option<u64>>,
    pub(crate) dash_texts: Vec<Option<String>>,
}
