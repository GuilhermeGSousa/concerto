//! The offline importer of `.gltf` and `.glb` sources.
//!
//! A single source is split into independently imported `mesh/*`,
//! `material/*`, `texture/*`, `skeleton/*`, `animation/*` and `scene`
//! sub-assets, cross-referenced by stable `AssetId`.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::Path;

use base64::Engine;
use concerto_animation::clip::{
    AdditiveSetting, AnimationChanelOutput, AnimationChannel, AnimationClip,
};
use concerto_asset_import::{ImportContext, ImportError, Importer, NoSettings, clip_names};
use concerto_color::Color;
use concerto_director::{Lens, VirtualCamera};
use concerto_ecs::component::scene::SceneEntityRef;
use concerto_foundation::assets::{AssetId, handle::AssetHandle};
use concerto_foundation::transform::Transform;
use concerto_mesh::mesh::{Mesh, MeshComponent};
use concerto_mesh::skeleton::{JointPose, Skeleton, SkeletonComponent};
use concerto_mesh::vertex::Vertex;
use concerto_mesh_processing::{DEFAULT_CREASE_ANGLE, MeshCleanup, MeshLodsBuilder};
use concerto_name::Name;
use concerto_reflect::{Reflect, ReflectDefault};
use concerto_render::assets::material::{AlphaMode, StandardMaterial};
use concerto_render::assets::texture::{Texture, TextureRole};
use concerto_render::components::light::{Light, LightType};
use concerto_render::components::material::MaterialComponent;
use concerto_render::importers::image_importer::ImportedTexture;
use concerto_scene::node_id::NodeId;
use concerto_scene::scene::{Scene, SceneNode};
use glam::{Mat4, Quat, Vec3};
use gltf::mesh::{Mode, Semantic};
use gltf::{Node, Primitive, buffer::Data};
use log::{info, warn};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// glTF (KHR_lights_punctual) stores light intensity in photometric units: lux
// (lm/m^2) for directional lights and candela (lm/sr) for point/spot lights.
// Blender produces these by scaling the artist's watt-based energy by the
// luminous efficacy of an ideal source, 683 lm/W. This engine has no camera
// exposure stage and lights at the radiometric (watt) scale, so we divide the
// imported intensity by this factor to undo that conversion.
const LUMINOUS_EFFICACY: f32 = 683.0;

/// The [`Importer`] of `.gltf` and `.glb` sources, registered under the name `gltf`.
#[derive(Default)]
pub struct GltfImporter;

fn default_crease_angle() -> f32 {
    DEFAULT_CREASE_ANGLE
}

fn default_lods() -> bool {
    true
}

/// Importer settings read from the `[settings]` table of a glTF source's sidecar.
#[derive(Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[reflect(Default)]
pub struct GltfSettings {
    /// Which sides of the source's materials are drawn.
    #[serde(default, skip_serializing_if = "MaterialSides::is_from_file")]
    pub sides: MaterialSides,
    /// The angle in degrees between two faces above which their shared edge is hard, for
    /// primitives without normals.
    #[serde(default = "default_crease_angle")]
    pub crease_angle: f32,
    /// Whether each primitive's mesh gets levels of detail; on by default.
    #[serde(default = "default_lods")]
    pub lods: bool,
    /// Per emitted clip name, the clip times in seconds of each named event.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[reflect(skip)]
    pub events: BTreeMap<String, BTreeMap<String, Vec<f32>>>,
    /// Per emitted clip name, the base the clip is additive against.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    #[reflect(skip)]
    pub additive: BTreeMap<String, AdditiveSetting>,
}

impl Default for GltfSettings {
    fn default() -> Self {
        Self {
            sides: MaterialSides::default(),
            crease_angle: DEFAULT_CREASE_ANGLE,
            events: BTreeMap::new(),
            additive: BTreeMap::new(),
            lods: true,
        }
    }
}

/// Which sides of a glTF source's materials are drawn.
#[derive(Reflect, Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaterialSides {
    /// What each material's `doubleSided` says.
    #[default]
    FromFile,
    /// Both sides, for every material.
    Double,
    /// The front only, for every material.
    Single,
}

impl MaterialSides {
    fn is_from_file(&self) -> bool {
        *self == Self::FromFile
    }

    fn apply(self, material: StandardMaterial, in_file: bool) -> StandardMaterial {
        let both = match self {
            Self::FromFile => in_file,
            Self::Double => true,
            Self::Single => false,
        };
        if both {
            material.with_cull_mode(None).with_double_sided(true)
        } else {
            material
        }
    }
}

/// One emitted primitive of a glTF mesh: the sub-asset indices of its imported
/// `mesh/*` geometry and the `material/*` it draws with.
struct PrimRef {
    mesh_sub_asset: usize,
    material_sub_asset: usize,
}

/// Dedup key for the textures a source file needs: one imported `texture/*`
/// sub-asset per (source image, colour space) pair. `srgb` orders
/// `false < true`, keeping import-output iteration order stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct TextureKey {
    image_index: usize,
    srgb: bool,
}

/// One glTF skin resolved to what a `SkeletonComponent` needs: which emitted
/// `skeleton/N` sub-asset holds its inverse bind matrices, and the joint nodes as
/// `SceneEntityRef`s.
struct SkinInfo {
    skeleton_index: usize,
    bones: Vec<SceneEntityRef>,
}

/// The name path from a scene root down to a node, used to derive that node's
/// stable bone id via [`paths_to_uuid`].
struct NodePathInfo {
    node_path: Vec<Cow<'static, str>>,
}

impl Importer for GltfImporter {
    type Settings = GltfSettings;
    type AssetSettings = NoSettings;

    fn name(&self) -> &'static str {
        "gltf"
    }

    fn supported_extensions(&self) -> &'static [&'static str] {
        &["gltf", "glb"]
    }

    fn import(
        &self,
        source_path: &Path,
        settings: &GltfSettings,
        _asset_settings: Option<&NoSettings>,
        ctx: &mut ImportContext,
    ) -> Result<(), ImportError> {
        let malformed = |message: String| ImportError::MalformedSource {
            source_path: source_path.to_path_buf(),
            message,
        };
        let cleanup =
            MeshCleanup::new(settings.crease_angle).map_err(|e| malformed(e.to_string()))?;
        let gltf::Gltf { document, blob } =
            gltf::Gltf::open(source_path).map_err(|e| malformed(e.to_string()))?;
        let source_dir = source_path.parent().unwrap_or_else(|| Path::new(""));
        let buffers = gltf::import_buffers(&document, Some(source_dir), blob)
            .map_err(|e| malformed(e.to_string()))?;
        let source = GltfSource {
            path: source_path,
            dir: source_dir,
            document: &document,
            buffers: &buffers,
        };

        source.track_externals(ctx);

        let SourceMaterials {
            needed_textures,
            materials,
        } = SourceMaterials::read(&document, settings.sides, ctx);
        source.emit_textures(&needed_textures, ctx)?;

        for (index, material) in materials.iter().enumerate() {
            ctx.emit(&format!("material/{index}"), material)?;
        }

        let mesh_prims = source.emit_meshes(
            materials.len(),
            settings.lods.then(|| MeshLodsBuilder::default()),
            settings.sides,
            cleanup,
            ctx,
        )?;

        let hierarchy = NodeHierarchy::of(&document);
        let EmittedSkins { skins, roots } = source.emit_skeletons(&hierarchy, ctx)?;
        source.emit_animations(settings, &hierarchy.paths, roots, ctx)?;

        let mut scene = SceneBuild {
            nodes: Vec::new(),
            referenced_assets: Vec::new(),
        };
        build_scene_nodes(&document, &skins, ctx, &mut scene)?;
        attach_meshes(&document, &mesh_prims, &skins, ctx, &mut scene)?;

        let SceneBuild {
            mut nodes,
            referenced_assets,
        } = scene;
        SceneNode::derive_ids(&mut nodes);
        ctx.emit(
            "scene",
            &Scene {
                nodes,
                referenced_assets,
            },
        )?;

        Ok(())
    }
}

struct GltfSource<'a> {
    path: &'a Path,
    dir: &'a Path,
    document: &'a gltf::Document,
    buffers: &'a [Data],
}

impl GltfSource<'_> {
    fn malformed(&self, message: String) -> ImportError {
        ImportError::MalformedSource {
            source_path: self.path.to_path_buf(),
            message,
        }
    }

    fn track_externals(&self, ctx: &mut ImportContext) {
        // Track every external `.bin`/image `uri` the document pulls in, so
        // editing one and re-running `import` regenerates instead of shipping
        // stale imported output. Embedded `data:` URIs need no tracking — a
        // change there changes the `.gltf`'s own hash.
        for buffer in self.document.buffers() {
            if let gltf::buffer::Source::Uri(uri) = buffer.source() {
                track_external(ctx, self.dir, uri);
            }
        }
        for image in self.document.images() {
            if let gltf::image::Source::Uri { uri, .. } = image.source() {
                track_external(ctx, self.dir, uri);
            }
        }
    }

    fn emit_textures(
        &self,
        needed_textures: &BTreeMap<TextureKey, TextureRole>,
        ctx: &mut ImportContext,
    ) -> Result<(), ImportError> {
        let images: Vec<gltf::Image<'_>> = self.document.images().collect();
        for (key, role) in needed_textures {
            let unkept = |message: String| {
                self.malformed(format!(
                    "failed to keep GLTF image {}: {message}",
                    key.image_index
                ))
            };
            let bytes =
                image_bytes(&images[key.image_index], self.buffers, self.dir).map_err(unkept)?;
            let name = texture_name(key.image_index, key.srgb);
            let ImportedTexture {
                texture,
                source: texture_source,
            } = ImportedTexture::from_bytes(ctx, &name, *role, bytes, None).map_err(unkept)?;
            ctx.emit_with(&name, &texture, &texture_source)?;
        }
        Ok(())
    }

    fn emit_meshes(
        &self,
        default_material_index: usize,
        lods_builder: Option<MeshLodsBuilder>,
        sides: MaterialSides,
        cleanup: MeshCleanup,
        ctx: &mut ImportContext,
    ) -> Result<Vec<Vec<PrimRef>>, ImportError> {
        // Primitives with no material index share one default `StandardMaterial`
        // emitted after the real ones (index == document.materials().count()).
        let mut default_material_used = false;

        let mut mesh_counter: usize = 0;
        let mut mesh_prims: Vec<Vec<PrimRef>> = Vec::new();
        for mesh in self.document.meshes() {
            let mut prims = Vec::new();
            for gltf_primitive in mesh.primitives() {
                let mesh_sub_asset = mesh_counter;
                mesh_counter += 1;
                let Some(mut cleaned) = self.clean_primitive(&mesh, &gltf_primitive, cleanup)?
                else {
                    continue;
                };

                if let Some(builder) = &lods_builder {
                    builder
                        .run(&mut cleaned)
                        .map_err(|_| ImportError::FailedToGenerateLODs {
                            source_path: self.path.to_path_buf(),
                        })?;
                }

                ctx.emit(&format!("mesh/{mesh_sub_asset}"), &cleaned)?;

                let material_sub_asset = match gltf_primitive.material().index() {
                    Some(material_index) => material_index,
                    None => {
                        default_material_used = true;
                        default_material_index
                    }
                };
                prims.push(PrimRef {
                    mesh_sub_asset,
                    material_sub_asset,
                });
            }
            mesh_prims.push(prims);
        }

        if default_material_used {
            ctx.emit(
                &format!("material/{default_material_index}"),
                &sides.apply(StandardMaterial::default(), false),
            )?;
        }
        Ok(mesh_prims)
    }

    fn clean_primitive(
        &self,
        mesh: &gltf::Mesh<'_>,
        gltf_primitive: &Primitive,
        cleanup: MeshCleanup,
    ) -> Result<Option<Mesh>, ImportError> {
        let name = format!(
            "{}: primitive {} of mesh '{}'",
            self.path.display(),
            gltf_primitive.index(),
            mesh.name().unwrap_or("<unnamed>")
        );
        if matches!(
            gltf_primitive.mode(),
            Mode::Points | Mode::Lines | Mode::LineLoop | Mode::LineStrip
        ) {
            warn!("skipped {name}, which draws points or lines");
            return Ok(None);
        }
        let mut primitive = load_primitive(self.path, mesh.name(), self.buffers, gltf_primitive)?;
        let report = cleanup
            .with_normals(gltf_primitive.get(&Semantic::Normals).is_some())
            .with_tangents(gltf_primitive.get(&Semantic::Tangents).is_some())
            .with_triangle_order_kept(
                gltf_primitive.material().alpha_mode() == gltf::material::AlphaMode::Blend,
            )
            .run(&mut primitive);
        if primitive.indices.is_empty() {
            warn!("skipped {name}, which has no usable triangle");
            return Ok(None);
        }
        info!("{name}: {report}");
        Ok(Some(primitive))
    }

    fn emit_skeletons(
        &self,
        hierarchy: &NodeHierarchy,
        ctx: &mut ImportContext,
    ) -> Result<EmittedSkins, ImportError> {
        // Skins -> `skeleton/N` sub-assets. A skin with no inverse bind
        // matrices is unusable, so it is skipped and its node gets no
        // `SkeletonComponent`. `SkinInfo` is looked up by `skeleton_index`, not
        // vector position, so a skipped skin cannot misalign the rest.
        let mut skins: Vec<SkinInfo> = Vec::new();
        let mut roots: BTreeSet<Uuid> = BTreeSet::new();
        for (skin_index, skin) in self.document.skins().enumerate() {
            let Some(skeleton) = self.skeleton_of(hierarchy, skin_index, &skin)? else {
                continue;
            };
            ctx.emit(&format!("skeleton/{skin_index}"), &skeleton)?;
            roots.extend(
                skeleton
                    .parents
                    .iter()
                    .zip(skeleton.bone_ids.iter())
                    .filter(|(parent, _)| parent.is_none())
                    .map(|(_, id)| *id),
            );

            skins.push(SkinInfo {
                skeleton_index: skin_index,
                bones: skin
                    .joints()
                    .map(|joint| SceneEntityRef::Index(joint.index()))
                    .collect(),
            });
        }
        Ok(EmittedSkins { skins, roots })
    }

    fn skeleton_of(
        &self,
        hierarchy: &NodeHierarchy,
        skin_index: usize,
        skin: &gltf::Skin<'_>,
    ) -> Result<Option<Skeleton>, ImportError> {
        let buffers = self.buffers;
        let Some(inverse_bind_matrices) = skin
            .reader(|buffer| Some(&buffers[buffer.index()]))
            .read_inverse_bind_matrices()
            .map(|iter| {
                iter.map(|pose| Mat4::from_cols_array_2d(&pose))
                    .collect::<Vec<_>>()
            })
        else {
            return Ok(None);
        };

        let Some(bone_ids) = joint_bone_ids(skin, &hierarchy.paths) else {
            return Ok(None);
        };

        let JointLayout {
            parents,
            names,
            rest_pose,
        } = self.joint_layout(&hierarchy.parents, skin_index, skin)?;

        let skeleton = Skeleton::new(inverse_bind_matrices, parents, names, rest_pose, bone_ids)
            .map_err(|err| ImportError::MalformedSource {
                source_path: self.path.to_path_buf(),
                message: format!("skin {skin_index}: {err}"),
            })?;
        Ok(Some(skeleton))
    }

    fn joint_layout(
        &self,
        node_parents: &HashMap<usize, usize>,
        skin_index: usize,
        skin: &gltf::Skin<'_>,
    ) -> Result<JointLayout, ImportError> {
        let source_path = self.path;
        let bone_count = skin.joints().count();
        let mut joint_positions: HashMap<usize, usize> = HashMap::new();
        for (position, joint) in skin.joints().enumerate() {
            joint_positions.entry(joint.index()).or_insert(position);
        }
        let mut parents: Vec<Option<u16>> = Vec::with_capacity(bone_count);
        let mut names: Vec<Name> = Vec::with_capacity(bone_count);
        let mut rest_pose: Vec<JointPose> = Vec::with_capacity(bone_count);
        for (position, joint) in skin.joints().enumerate() {
            let parent_position = node_parents
                .get(&joint.index())
                .and_then(|parent| joint_positions.get(parent).map(|at| (*parent, *at)));
            if let Some((parent_node, parent_position)) = parent_position
                && parent_position >= position
            {
                return Err(ImportError::MalformedSource {
                    source_path: source_path.to_path_buf(),
                    message: format!(
                        "skin {skin_index}: joint {} is listed before its parent joint {parent_node}; joints must be ordered parents first",
                        joint.index()
                    ),
                });
            }
            let parent = parent_position
                .map(|(_, at)| {
                    u16::try_from(at).map_err(|_| ImportError::MalformedSource {
                        source_path: source_path.to_path_buf(),
                        message: format!(
                            "skin {skin_index}: joint {} has a parent at position {at}, past the {} bones a skeleton can address",
                            joint.index(),
                            u16::MAX as usize + 1
                        ),
                    })
                })
                .transpose()?;
            parents.push(parent);
            names.push(
                joint
                    .name()
                    .map(Name::new)
                    .unwrap_or_else(|| Name::new(&format!("joint_{}", joint.index()))),
            );
            let (translation, rotation, scale) = joint.transform().decomposed();
            rest_pose.push(JointPose {
                translation: Vec3::from_array(translation),
                rotation: Quat::from_array(rotation),
                scale: Vec3::from_array(scale),
            });
        }
        Ok(JointLayout {
            parents,
            names,
            rest_pose,
        })
    }

    fn check_clip_settings(
        &self,
        settings: &GltfSettings,
        animation_names: &[String],
    ) -> Result<(), ImportError> {
        if let Some(name) = settings
            .events
            .keys()
            .find(|name| !animation_names.contains(name))
        {
            return Err(self.malformed(format!(
                "events are set for clip `{name}`, which this file does not emit; its clips are {animation_names:?}"
            )));
        }
        if let Some(name) = settings
            .additive
            .keys()
            .find(|name| !animation_names.contains(name))
        {
            return Err(self.malformed(format!(
                "additive is set for clip `{name}`, which this file does not emit; its clips are {animation_names:?}"
            )));
        }
        Ok(())
    }

    fn emit_animations(
        &self,
        settings: &GltfSettings,
        node_paths: &HashMap<usize, NodePathInfo>,
        roots: BTreeSet<Uuid>,
        ctx: &mut ImportContext,
    ) -> Result<(), ImportError> {
        // Animations -> `animation/{name}` sub-assets. Channel targets are keyed by
        // the same path hash as the skeleton bones, so clips and skeletons
        // agree on identity. Clip ids are not recorded in `referenced_assets`:
        // nothing in the imported scene points at a clip yet (a later task wires
        // that), and the import's reference-integrity pass only checks that
        // recorded references resolve, not that every sub-asset is referenced.
        let document = self.document;
        let requested_clip_names: Vec<Option<&str>> =
            document.animations().map(|a| a.name()).collect();
        let animation_names = clip_names(&requested_clip_names);
        self.check_clip_settings(settings, &animation_names)?;
        let roots: Vec<Uuid> = roots.into_iter().collect();
        for (animation_index, (animation, animation_name)) in
            document.animations().zip(&animation_names).enumerate()
        {
            let mut animation_clip = AnimationClip::default();

            for channel in animation.channels() {
                add_channel(&mut animation_clip, &channel, self.buffers, node_paths);
            }

            if let Some(events) = settings.events.get(animation_name) {
                animation_clip
                    .add_animation_events(events)
                    .map_err(|message| {
                        self.malformed(format!("clip `{animation_name}`: {message}"))
                    })?;
            }

            if let Some(additive) = settings.additive.get(animation_name) {
                let additive = additive
                    .additive(animation_clip.duration(), roots.clone())
                    .map_err(|message| {
                        self.malformed(format!("clip `{animation_name}`: {message}"))
                    })?;
                animation_clip.set_additive(additive);
            }

            let index_name = animation_index.to_string();
            if !animation_names.contains(&index_name) {
                ctx.renamed_from(
                    &format!("animation/{animation_name}"),
                    &format!("animation/{index_name}"),
                );
            }
            ctx.emit(&format!("animation/{animation_name}"), &animation_clip)?;
        }
        Ok(())
    }
}

struct SourceMaterials {
    needed_textures: BTreeMap<TextureKey, TextureRole>,
    materials: Vec<StandardMaterial>,
}

impl SourceMaterials {
    fn read(document: &gltf::Document, sides: MaterialSides, ctx: &ImportContext) -> Self {
        // Color textures (base color, emissive) are sRGB-encoded while data
        // textures (normal, metallic-roughness, occlusion) are linear. An
        // image can be referenced in both roles, so texture sub-assets are
        // keyed per (image, color space) pair.
        let mut needed_textures: BTreeMap<TextureKey, TextureRole> = BTreeMap::new();
        let mut materials: Vec<StandardMaterial> = Vec::new();
        {
            let mut texture_ref =
                |texture: gltf::Texture<'_>, role: TextureRole| -> AssetHandle<Texture> {
                    let image_index = texture.source().index();
                    let srgb = role == TextureRole::Color;
                    let kept = needed_textures
                        .entry(TextureKey { image_index, srgb })
                        .or_insert(role);
                    if role == TextureRole::Data {
                        *kept = role;
                    }
                    AssetHandle::weak(ctx.sub_asset_id(&texture_name(image_index, srgb)))
                };

            for gltf_material in document.materials() {
                materials.push(sides.apply(
                    standard_material(&gltf_material, &mut texture_ref),
                    gltf_material.double_sided(),
                ));
            }
        }
        Self {
            needed_textures,
            materials,
        }
    }
}

struct NodeHierarchy {
    paths: HashMap<usize, NodePathInfo>,
    parents: HashMap<usize, usize>,
}

struct EmittedSkins {
    skins: Vec<SkinInfo>,
    roots: BTreeSet<Uuid>,
}

struct JointLayout {
    parents: Vec<Option<u16>>,
    names: Vec<Name>,
    rest_pose: Vec<JointPose>,
}

struct SkinBinding {
    skeleton_id: AssetId,
    bones: Vec<SceneEntityRef>,
}

struct SceneBuild {
    nodes: Vec<SceneNode>,
    referenced_assets: Vec<AssetId>,
}

fn standard_material(
    gltf_material: &gltf::Material<'_>,
    texture_ref: &mut impl FnMut(gltf::Texture<'_>, TextureRole) -> AssetHandle<Texture>,
) -> StandardMaterial {
    let pbr = gltf_material.pbr_metallic_roughness();
    let mut material = StandardMaterial::new(
        pbr.base_color_texture()
            .map(|info| texture_ref(info.texture(), TextureRole::Color)),
        gltf_material
            .normal_texture()
            .map(|info| texture_ref(info.texture(), TextureRole::Normal)),
    );

    material.set_base_color_factor(Color::from(pbr.base_color_factor()));
    material.set_metallic_factor(pbr.metallic_factor());
    material.set_roughness_factor(pbr.roughness_factor());
    material.set_emissive_factor(Vec3::from_array(gltf_material.emissive_factor()));

    if let Some(info) = pbr.metallic_roughness_texture() {
        material.set_metallic_roughness_texture(texture_ref(info.texture(), TextureRole::Data));
    }
    if let Some(info) = gltf_material.emissive_texture() {
        material.set_emissive_texture(texture_ref(info.texture(), TextureRole::Color));
    }
    if let Some(info) = gltf_material.occlusion_texture() {
        material.set_occlusion_strength(info.strength());
        material.set_occlusion_texture(texture_ref(info.texture(), TextureRole::Data));
    }

    material.set_alpha_mode(match gltf_material.alpha_mode() {
        gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
        gltf::material::AlphaMode::Mask => AlphaMode::Mask {
            cutoff: gltf_material.alpha_cutoff().unwrap_or(0.5),
        },
        gltf::material::AlphaMode::Blend => AlphaMode::Blend,
    });

    material
}

impl NodeHierarchy {
    fn of(document: &gltf::Document) -> Self {
        // Name path per node, from every scene root. Bone ids are hashed from
        // these paths, so a skeleton and the animation clips that drive it
        // must both resolve bone identity through this one map.
        let mut paths: HashMap<usize, NodePathInfo> = HashMap::new();
        for scene in document.scenes() {
            for root_node in scene.nodes() {
                collect_paths(&root_node, &[], &mut paths, &mut HashSet::new());
            }
        }

        let mut parents: HashMap<usize, usize> = HashMap::new();
        for node in document.nodes() {
            for child in node.children() {
                parents.insert(child.index(), node.index());
            }
        }
        Self { paths, parents }
    }
}

fn joint_bone_ids(
    skin: &gltf::Skin<'_>,
    node_paths: &HashMap<usize, NodePathInfo>,
) -> Option<Vec<Uuid>> {
    // A joint node unreachable from every scene root has no path entry,
    // so it has no stable bone id. A skeleton with a partial bone-id
    // list is worse than none: skip the whole skin, matching the
    // animation-channel loop's warn-and-skip.
    let mut bone_ids: Vec<Uuid> = Vec::with_capacity(skin.joints().count());
    for joint in skin.joints() {
        match node_paths.get(&joint.index()) {
            Some(node_path_info) => bone_ids.push(paths_to_uuid(&node_path_info.node_path)),
            None => {
                warn!("Missing an node name for node {}.", joint.index());
                return None;
            }
        }
    }
    Some(bone_ids)
}

fn add_channel(
    animation_clip: &mut AnimationClip,
    channel: &gltf::animation::Channel<'_>,
    buffers: &[Data],
    node_paths: &HashMap<usize, NodePathInfo>,
) {
    let target = channel.target();
    let target_node_idx = target.node().index();
    let channel_reader = channel.reader(|buffer| Some(&buffers[buffer.index()]));

    let time_samples = channel_reader
        .read_inputs()
        .map(|inputs| inputs.collect::<Vec<_>>());

    let output_samples = channel_reader.read_outputs().map(|outputs| match outputs {
        gltf::animation::util::ReadOutputs::Translations(iter) => {
            AnimationChanelOutput::from_translation(iter)
        }
        gltf::animation::util::ReadOutputs::Rotations(rotations) => match rotations {
            gltf::animation::util::Rotations::I8(_) => todo!(),
            gltf::animation::util::Rotations::U8(_) => todo!(),
            gltf::animation::util::Rotations::I16(_) => todo!(),
            gltf::animation::util::Rotations::U16(_) => todo!(),
            gltf::animation::util::Rotations::F32(iter) => {
                AnimationChanelOutput::from_rotation(iter)
            }
        },
        gltf::animation::util::ReadOutputs::Scales(iter) => AnimationChanelOutput::from_scale(iter),
        gltf::animation::util::ReadOutputs::MorphTargetWeights(_) => todo!(),
    });

    let Some((time_samples, outputs)) = time_samples.zip(output_samples) else {
        return;
    };

    if time_samples.is_empty() {
        warn!(
            "No time samples found for animation channel of index {}",
            channel.index()
        );
        return;
    }

    let animation_channel = AnimationChannel::new(time_samples, outputs);

    if let Some(node_path_info) = node_paths.get(&target_node_idx) {
        let target_id = paths_to_uuid(&node_path_info.node_path);
        animation_clip.add_channel(target_id, animation_channel);
    } else {
        warn!("Missing an node name for node {}.", target_node_idx);
    }
}

fn build_scene_nodes(
    document: &gltf::Document,
    skins: &[SkinInfo],
    ctx: &ImportContext,
    scene: &mut SceneBuild,
) -> Result<(), ImportError> {
    // Node walk. `document.nodes()` yields nodes in index order, so the
    // first `document.nodes().count()` entries of `nodes` line up 1:1 with
    // glTF node indices and every `children` index into that prefix stays
    // valid. Extra primitive child-nodes (for multi-primitive meshes) are
    // appended afterwards. Every runtime concern is emitted as a
    // `SerializedComponent`; referenced ids are recorded as we go.
    for gltf_node in document.nodes() {
        let mut scene_node = SceneNode {
            id: NodeId::default(),
            name: gltf_node.name().map(str::to_string).unwrap_or_default(),
            children: gltf_node.children().map(|c| c.index()).collect(),
            components: Vec::new(),
            link: None,
        };
        push_node_component(
            &mut scene_node,
            &Transform::from_matrix(&gltf_node.transform().matrix()),
        )?;

        if let Some(skin) = gltf_node.skin() {
            push_skeleton(
                &mut scene_node,
                &skin,
                skins,
                ctx,
                &mut scene.referenced_assets,
            )?;
        }

        if let Some(camera) = gltf_node.camera() {
            push_node_component(
                &mut scene_node,
                &VirtualCamera::new(0)
                    .disabled()
                    .with_lens(camera_lens(&camera)),
            )?;
        }

        if let Some(light) = gltf_node.light() {
            push_node_component(&mut scene_node, &punctual_light(&light))?;
        }

        scene.nodes.push(scene_node);
    }
    Ok(())
}

fn skin_binding(
    skin: &gltf::Skin<'_>,
    skins: &[SkinInfo],
    ctx: &ImportContext,
) -> Option<SkinBinding> {
    let skin_index = skin.index();
    skins
        .iter()
        .find(|info| info.skeleton_index == skin_index)
        .map(|info| SkinBinding {
            skeleton_id: ctx.sub_asset_id(&format!("skeleton/{skin_index}")),
            bones: info.bones.clone(),
        })
}

fn push_skeleton(
    scene_node: &mut SceneNode,
    skin: &gltf::Skin<'_>,
    skins: &[SkinInfo],
    ctx: &ImportContext,
    referenced_assets: &mut Vec<AssetId>,
) -> Result<(), ImportError> {
    // A skinned node carries the whole binding: which `skeleton/N`
    // sub-asset to load, the joint nodes, their stable ids, and the
    // root bone. This goes on the skinned node itself, which owns the
    // `AnimationPlayer`. When that node is a multi-primitive mesh its
    // drawable geometry lives on appended primitive children; the
    // second node-walk loop gives each of those a rootless
    // `SkeletonComponent`
    // so they skin from the same bone entities without a second player.
    if let Some(SkinBinding { skeleton_id, bones }) = skin_binding(skin, skins, ctx) {
        let root = skin
            .skeleton()
            .map(|node| SceneEntityRef::Index(node.index()))
            .or_else(|| {
                skin.joints()
                    .next()
                    .map(|j| SceneEntityRef::Index(j.index()))
            });

        push_node_component(
            scene_node,
            &SkeletonComponent {
                skeleton: AssetHandle::weak(skeleton_id),
                bones,
                root,
            },
        )?;
        referenced_assets.push(skeleton_id);
    }
    Ok(())
}

fn camera_lens(camera: &gltf::Camera<'_>) -> Lens {
    match camera.projection() {
        gltf::camera::Projection::Perspective(perspective) => Lens {
            fovy: perspective.yfov(),
            znear: perspective.znear(),
            zfar: perspective.zfar().unwrap_or(Lens::default().zfar),
        },
        gltf::camera::Projection::Orthographic(_) => {
            warn!(
                "Orthographic camera '{}' is not supported, using the default lens",
                camera.name().unwrap_or("<unnamed>")
            );
            Lens::default()
        }
    }
}

fn punctual_light(light: &gltf::khr_lights_punctual::Light<'_>) -> Light {
    // A `KHR_lights_punctual` light becomes a `Light` (+ render-world
    // sync). Intensity is divided by `LUMINOUS_EFFICACY` to undo
    // Blender's watt->photometric conversion. `shadowmaps_enabled` was
    // previously supplied per-spawn by `GLTFSpawnerComponent`, which no
    // longer exists; per-scene shadow control is a follow-up.
    let [r, g, b] = light.color();
    let light_type = match light.kind() {
        gltf::khr_lights_punctual::Kind::Directional => LightType::Directional,
        gltf::khr_lights_punctual::Kind::Point => LightType::Point,
        gltf::khr_lights_punctual::Kind::Spot {
            outer_cone_angle, ..
        } => LightType::Spot {
            cone_angle: outer_cone_angle,
        },
    };
    Light {
        color: Color::rgba(r, g, b, 1.0),
        intensity: light.intensity() / LUMINOUS_EFFICACY,
        shadowmaps_enabled: false,
        light_type,
        range: light.range().unwrap_or(0.0),
    }
}

fn attach_meshes(
    document: &gltf::Document,
    mesh_prims: &[Vec<PrimRef>],
    skins: &[SkinInfo],
    ctx: &ImportContext,
    scene: &mut SceneBuild,
) -> Result<(), ImportError> {
    for gltf_node in document.nodes() {
        let Some(gltf_mesh) = gltf_node.mesh() else {
            continue;
        };
        let node_index = gltf_node.index();
        let prims = &mesh_prims[gltf_mesh.index()];

        match prims.len() {
            0 => {}
            1 => {
                let p = &prims[0];
                let mesh_id = ctx.sub_asset_id(&format!("mesh/{}", p.mesh_sub_asset));
                let material_id = ctx.sub_asset_id(&format!("material/{}", p.material_sub_asset));

                push_mesh_components(&mut scene.nodes[node_index], mesh_id, material_id)?;
                scene.referenced_assets.push(mesh_id);
                scene.referenced_assets.push(material_id);
            }
            _ => push_primitive_children(&gltf_node, prims, skins, ctx, scene)?,
        }
    }
    Ok(())
}

fn push_primitive_children(
    gltf_node: &Node,
    prims: &[PrimRef],
    skins: &[SkinInfo],
    ctx: &ImportContext,
    scene: &mut SceneBuild,
) -> Result<(), ImportError> {
    let node_index = gltf_node.index();
    let SceneBuild {
        nodes,
        referenced_assets,
    } = scene;
    let node_name = nodes[node_index].name.clone();

    // The rooted `SkeletonComponent` sits on the owning
    // node; each drawable primitive child gets the binding half
    // so it skins from the same bone entities.
    let skin_binding = gltf_node
        .skin()
        .and_then(|skin| skin_binding(&skin, skins, ctx));

    for (k, p) in prims.iter().enumerate() {
        let child_index = nodes.len();
        let mesh_id = ctx.sub_asset_id(&format!("mesh/{}", p.mesh_sub_asset));
        let material_id = ctx.sub_asset_id(&format!("material/{}", p.material_sub_asset));

        let mut child = SceneNode {
            id: NodeId::default(),
            name: format!("{node_name}.primitive{k}"),
            children: Vec::new(),
            components: Vec::new(),
            link: None,
        };
        push_node_component(&mut child, &Transform::IDENTITY)?;
        push_mesh_components(&mut child, mesh_id, material_id)?;
        referenced_assets.push(mesh_id);
        referenced_assets.push(material_id);

        if let Some(SkinBinding { skeleton_id, bones }) = &skin_binding {
            push_node_component(
                &mut child,
                &SkeletonComponent {
                    skeleton: AssetHandle::weak(*skeleton_id),
                    bones: bones.clone(),
                    root: None,
                },
            )?;
            referenced_assets.push(*skeleton_id);
        }

        nodes.push(child);
        nodes[node_index].children.push(child_index);
    }
    Ok(())
}

/// Stores `component` onto `node`, mapping a failure into an `ImportError`
/// tagged against the `scene` sub-asset.
fn push_node_component<T: Reflect>(node: &mut SceneNode, component: &T) -> Result<(), ImportError> {
    node.push_component(component)
        .map_err(|err| ImportError::SerializationFailed {
            sub_asset_name: "scene".to_string(),
            message: err.to_string(),
        })
}

/// Pushes the mesh and material pair a drawable node carries.
fn push_mesh_components(
    node: &mut SceneNode,
    mesh_id: AssetId,
    material_id: AssetId,
) -> Result<(), ImportError> {
    push_node_component(
        node,
        &MeshComponent {
            handle: AssetHandle::weak(mesh_id),
        },
    )?;
    push_node_component(
        node,
        &MaterialComponent::<StandardMaterial> {
            handle: AssetHandle::weak(material_id),
        },
    )
}

fn track_external(ctx: &mut ImportContext, source_dir: &Path, uri: &str) {
    if uri.starts_with("data:") {
        return;
    }
    ctx.track_dependency(source_dir.join(percent_decode(uri)));
}

/// Minimal `%XX` percent-decoder for glTF `uri` fields, which are otherwise
/// plain relative file paths (occasionally with escaped spaces). Bytes that
/// are not a well-formed `%XX` escape pass through untouched.
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn texture_name(image_index: usize, srgb: bool) -> String {
    if srgb {
        format!("texture/{image_index}")
    } else {
        format!("texture/{image_index}_linear")
    }
}

fn image_bytes(
    image: &gltf::Image<'_>,
    buffers: &[Data],
    source_dir: &Path,
) -> Result<Vec<u8>, String> {
    match image.source() {
        gltf::image::Source::View { view, .. } => {
            let buffer = view.buffer().index();
            buffers[buffer]
                .get(view.offset()..view.offset() + view.length())
                .map(<[u8]>::to_vec)
                .ok_or_else(|| format!("its buffer view runs past the end of buffer {buffer}"))
        }
        gltf::image::Source::Uri { uri, .. } => match uri.strip_prefix("data:") {
            Some(data) => {
                let Some((_, encoded)) = data.split_once(";base64,") else {
                    return Err("its data URI is not base64".to_string());
                };
                base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .map_err(|e| format!("its data URI does not decode: {e}"))
            }
            None => {
                let path = source_dir.join(percent_decode(uri));
                std::fs::read(&path).map_err(|e| format!("reading '{}': {e}", path.display()))
            }
        },
    }
}

fn load_primitive(
    source_path: &Path,
    mesh_name: Option<&str>,
    buffers: &[Data],
    gltf_primitive: &Primitive,
) -> Result<Mesh, ImportError> {
    let context = || {
        format!(
            "primitive {} of mesh '{}'",
            gltf_primitive.index(),
            mesh_name.unwrap_or("<unnamed>")
        )
    };
    let malformed = |message: &str| ImportError::MalformedSource {
        source_path: source_path.to_path_buf(),
        message: format!("{}: {message}", context()),
    };
    let missing = |message: &str| ImportError::MissingRequiredData {
        source_path: source_path.to_path_buf(),
        message: format!("{}: {message}", context()),
    };

    let mut primitive = Mesh::default();

    let reader = gltf_primitive.reader(|buffer| Some(&buffers[buffer.index()]));

    primitive.vertices = reader
        .read_positions()
        .ok_or_else(|| missing("GLTF primitive has no vertex positions"))?
        .map(|pos| Vertex {
            pos_coords: pos,
            uv_coords: [0.0; 2],
            normal: [0.0, 0.0, 1.0],
            tangent: [0.0; 3],
            bitangent: [0.0; 3],
            bone_indices: [0; Vertex::MAX_AFFECTED_BONES],
            bone_weights: [0.0; Vertex::MAX_AFFECTED_BONES],
        })
        .collect();

    let indices = match reader.read_indices() {
        Some(indices) => indices.into_u32().collect(),
        None => (0..primitive.vertices.len() as u32).collect(),
    };
    primitive.indices = triangle_list(gltf_primitive.mode(), indices);

    if let Some(uv_0) = reader.read_tex_coords(0) {
        match uv_0 {
            gltf::mesh::util::ReadTexCoords::F32(iter) => {
                iter.enumerate().for_each(|(index, uvs)| {
                    primitive.vertices[index].uv_coords = uvs;
                });
            }
            _ => {
                return Err(malformed(
                    "unsupported GLTF texture coordinate format (expected F32)",
                ));
            }
        }
    }

    if let Some(normals) = reader.read_normals() {
        normals.enumerate().for_each(|(index, normal)| {
            primitive.vertices[index].normal = normal;
        });
    }

    if let Some(tangents) = reader.read_tangents() {
        tangents.enumerate().for_each(|(index, tangent)| {
            let vertex = &mut primitive.vertices[index];
            vertex.tangent = [tangent[0], tangent[1], tangent[2]];
            // GLTF tangents are vec4; w stores the handedness sign used
            // to reconstruct the bitangent.
            let bitangent = Vec3::from_array(vertex.normal)
                .cross(Vec3::new(tangent[0], tangent[1], tangent[2]))
                * tangent[3];
            vertex.bitangent = bitangent.to_array();
        });
    }

    if let Some(joints_0) = reader.read_joints(0) {
        match joints_0 {
            gltf::mesh::util::ReadJoints::U8(iter) => {
                iter.enumerate().for_each(|(index, joint)| {
                    primitive.vertices[index].bone_indices = [
                        joint[0].into(),
                        joint[1].into(),
                        joint[2].into(),
                        joint[3].into(),
                    ];
                })
            }
            gltf::mesh::util::ReadJoints::U16(iter) => {
                iter.enumerate().for_each(|(index, joint)| {
                    primitive.vertices[index].bone_indices = [
                        joint[0].into(),
                        joint[1].into(),
                        joint[2].into(),
                        joint[3].into(),
                    ];
                })
            }
        }
    }

    if let Some(weights_0) = reader.read_weights(0) {
        match weights_0 {
            gltf::mesh::util::ReadWeights::F32(iter) => {
                iter.enumerate().for_each(|(index, weight)| {
                    primitive.vertices[index].bone_weights = weight;
                });
            }
            _ => {
                return Err(malformed(
                    "unsupported GLTF bone weight format (expected F32)",
                ));
            }
        }
    }

    Ok(primitive)
}

fn triangle_list(mode: Mode, indices: Vec<u32>) -> Vec<u32> {
    match mode {
        Mode::TriangleStrip => indices
            .windows(3)
            .enumerate()
            .flat_map(|(triangle, corners)| match triangle % 2 {
                0 => [corners[0], corners[1], corners[2]],
                _ => [corners[1], corners[0], corners[2]],
            })
            .collect(),
        Mode::TriangleFan => indices
            .get(1..)
            .unwrap_or_default()
            .windows(2)
            .flat_map(|edge| [indices[0], edge[0], edge[1]])
            .collect(),
        _ => indices,
    }
}

/// Walks the node hierarchy from a scene root, recording each node's full name
/// path. `visited` guards against cycles in malformed documents. Bone ids are
/// derived from these paths, so a skeleton and its animation clips must both
/// go through this map to agree on bone identity.
fn collect_paths(
    node: &Node,
    current_path: &[Cow<'static, str>],
    paths: &mut HashMap<usize, NodePathInfo>,
    visited: &mut HashSet<usize>,
) {
    let mut path = current_path.to_owned();
    let node_name = node
        .name()
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("GLTF Node: {}", node.index()));

    path.push(Cow::from(node_name));

    visited.insert(node.index());
    for child in node.children() {
        if !visited.contains(&child.index()) {
            collect_paths(&child, &path, paths, visited);
        }
    }
    paths.insert(node.index(), NodePathInfo { node_path: path });
}

/// Hashes a node's name path into the stable `Uuid` used to key animation
/// channels and skeleton bones. Not cryptographic; it only needs to be
/// deterministic across an import and a runtime load of the same document.
fn paths_to_uuid(paths: &[Cow<'static, str>]) -> Uuid {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    paths.join("/").hash(&mut hasher);
    Uuid::from_u128(hasher.finish() as u128)
}
