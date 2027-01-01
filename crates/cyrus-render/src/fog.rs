//! Documented Glide fog and clipping for exported scene materials.
mod clipping;
pub(crate) use clipping::model_render_layers;
mod compositing;
mod effects;
pub mod geometry;
pub use effects::inspect_effect_geometry;
pub(crate) mod modern_lighting;
mod observation;
mod preparation;
pub(crate) mod ray_tracing;
pub use observation::BoundSceneLightImage;
mod texture;
pub use modern_lighting::{
    DayNight, Daylight, Effect, ModernEffects, ModernLightingPlugin, SkyLight, Tonemapper,
};
pub use preparation::{
    SceneMaterialAssetsPlugin, prepare_scene_materials, validate_scene_materials,
};
#[cfg(feature = "raytracing")]
pub use ray_tracing::RayTracingPlugin;
pub use ray_tracing::{RayTracing, RayTracingSupport, ray_traced};
pub use texture::{
    EffectDraw, EffectDrawView, TextureAnimations, TextureFrame, TexturePlaybackSnapshot,
    TextureSourcesSnapshot,
};

use crate::camera::ViewCamera;
use crate::environment::EnvironmentRequest;
use bevy::{
    asset::embedded_asset,
    camera::visibility::RenderLayers,
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::{ShaderRef, load_shader_library},
};
use cyrus_assets::environment::Environment;
use cyrus_game::fidelity::Area;
use cyrus_game::fidelity::Fidelity;
use cyrus_game::fidelity::Mode;
use std::collections::{HashMap, HashSet};

/// How far Modern fog lets the scene reach by default, in engine units, unless the world's own
/// clipping reaches farther; a Modern tuning choice.
pub const MODERN_RENDER_DISTANCE: f32 = 50_000.0;

/// Original scene clipping and a debug-only Modern fog override, in engine units.
#[derive(Resource, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct RenderDistance {
    /// Near/far distances from the active world's environment. None while loading.
    pub original: Option<[f32; 2]>,
    /// Optional far distance selected in the debug menu. Faithful fog ignores it.
    pub override_far: Option<f32>,
}

impl RenderDistance {
    /// Effective near/far range in engine units; sky clipping remains independent.
    pub fn effective(&self, fidelity: &Fidelity) -> Option<[f32; 2]> {
        self.original.map(|[near, far]| {
            [
                near,
                if fidelity.mode(Area::Fog) == Mode::Modern {
                    self.override_far.unwrap_or(far.max(MODERN_RENDER_DISTANCE))
                } else {
                    far
                },
            ]
        })
    }
}

pub(crate) type SceneMaterial = ExtendedMaterial<StandardMaterial, ModelExtension>;

pub(crate) fn remodeled_material(
    original: &SceneMaterial,
    image: Handle<Image>,
    normal: Option<Handle<Image>>,
) -> SceneMaterial {
    let mut material = original.clone();
    material.base.base_color = Color::WHITE;
    material.base.base_color_texture = Some(image);
    material.base.normal_map_texture = normal;
    material.base.flip_normal_map_y = true;
    material.base.alpha_mode = AlphaMode::Opaque;
    material.extension.solid_color = Vec4::ZERO;
    material.extension.chroma_key = Vec4::ZERO;
    material.extension.texture_layout = UVec4::ZERO;
    material.extension.texture_scale = Vec4::ZERO;
    material
}

#[cfg(test)]
pub(crate) fn fixture_model_material(image: Handle<Image>) -> SceneMaterial {
    let fog = FogExtension {
        color: Vec4::ONE,
        clipping: Vec4::new(1.0, 1000.0, 0.0, 0.0),
        table: [Vec4::ZERO; 16],
        water: Vec4::ZERO,
        obstruction: Vec4::ZERO,
        ambient: Vec4::ONE,
        directional: Vec4::ONE,
        direction: Vec4::Z,
        lighting: Vec4::ZERO,
    };
    let base = StandardMaterial {
        base_color_texture: Some(image),
        ..Default::default()
    };
    model_material(
        &base,
        &fog,
        false,
        None,
        None,
        1000,
        None,
        Some(0),
        Vec4::ONE,
        UVec4::ONE,
        Vec4::ONE,
        &Handle::default(),
    )
}

#[derive(Component)]
pub(crate) struct PreparedModel;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct SceneModelsReady;

fn owns_prepared_environment(
    world: &cyrus_script::script::ScriptWorld,
    prepared: &cyrus_world::lifecycle::PreparedWorld,
    environment: &EnvironmentRequest,
    active: Option<&crate::environment::ActiveEnvironment>,
    request: Option<&cyrus_world::animation::AnimationRequest>,
    animations: Option<&Assets<cyrus_assets::animation::Animations>>,
) -> bool {
    let Some(request) = request else { return false };
    let Some(animations) = animations.and_then(|assets| assets.get(&prepared.animations)) else {
        return false;
    };
    prepared.world.is_none_or(|id| id == world.world)
        && (environment.0.path() == Some(&prepared.environment_path)
            || active.is_some_and(|active| {
                active.source == Some(environment.0.id())
                    && active.restored_path.as_ref() == Some(&prepared.environment_path)
            }))
        && request.0 == prepared.animations
        && animations.world == world.world
        && animations.metadata["script_content_id"].as_str() == Some(world.content_id.as_str())
}

type MaterialCache = HashMap<
    (
        AssetId<StandardMaterial>,
        i32,
        Option<[u8; 3]>,
        Option<(Entity, u64)>,
        Option<u8>,
        Option<u16>,
        bool,
    ),
    Handle<SceneMaterial>,
>;
type TerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainExtension>;

// Bindless where the platform allows, so terrain pieces with different textures share a batch.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
#[bind_group_data(TerrainKey)]
#[data(50, FogExtension, binding_array(101))]
#[bindless(index_table(range(50..51), binding(100)))]
struct TerrainExtension {
    fog: FogExtension,
}

impl From<&TerrainExtension> for FogExtension {
    fn from(extension: &TerrainExtension) -> Self {
        extension.fog.clone()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TerrainKey {
    modern: bool,
}

impl From<&TerrainExtension> for TerrainKey {
    fn from(extension: &TerrainExtension) -> Self {
        Self {
            modern: extension.fog.modern_lighting(),
        }
    }
}

/// Whether a pipeline being specialized is Bevy's prepass, which also draws the shadow maps. It
/// runs Bevy's own prepass shader on the standard vertex attributes, so the original's extra
/// attributes and depth states must stay out of it.
fn is_prepass(descriptor: &bevy::render::render_resource::RenderPipelineDescriptor) -> bool {
    has_def(descriptor, "PREPASS_PIPELINE")
}

/// Whether the pipeline's vertex stage sets the boolean shader define `define`.
fn has_def(
    descriptor: &bevy::render::render_resource::RenderPipelineDescriptor,
    define: &str,
) -> bool {
    descriptor
        .vertex
        .shader_defs
        .iter()
        .any(|def| matches!(def, bevy::shader::ShaderDefVal::Bool(name, true) if name == define))
}

/// Adds the `MODERN_LIGHTING` shader define to both stages.
fn define_modern_lighting(
    descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
) {
    descriptor.vertex.shader_defs.push("MODERN_LIGHTING".into());
    if let Some(fragment) = &mut descriptor.fragment {
        fragment.shader_defs.push("MODERN_LIGHTING".into());
    }
}

/// Makes a prepass pipeline write nothing. Without a fragment shader its depth would cover the whole
/// mesh where the main pass discards keyed texels, so the mesh casts no shadow and leaves no hole in
/// the prepass.
fn skip_prepass(descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor) {
    if let Some(depth) = &mut descriptor.depth_stencil {
        depth.depth_write_enabled = Some(false);
        depth.depth_compare = Some(bevy::render::render_resource::CompareFunction::Never);
    }
}

impl MaterialExtension for TerrainExtension {
    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://cyrus_render/model_prepass.wesl".into()
    }

    fn vertex_shader() -> ShaderRef {
        "embedded://cyrus_render/terrain.wesl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "embedded://cyrus_render/terrain.wesl".into()
    }

    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        if is_prepass(descriptor) {
            if let Some(fragment) = &mut descriptor.fragment {
                fragment.shader_defs.push("TERRAIN_PREPASS".into());
            }
            return Ok(());
        }
        if key.bind_group_data.modern {
            define_modern_lighting(descriptor);
        }
        if layout.0.contains(crate::terrain::PROJECTED) {
            descriptor
                .vertex
                .shader_defs
                .push("PREPARED_TERRAIN".into());
            if let Some(fragment) = &mut descriptor.fragment {
                fragment.shader_defs.push("PREPARED_TERRAIN".into());
            }
            let extra = layout.0.get_layout(&[
                crate::terrain::PROJECTED.at_shader_location(8),
                crate::terrain::RED.at_shader_location(9),
                crate::terrain::GREEN.at_shader_location(10),
                crate::terrain::BLUE.at_shader_location(11),
                // Prepared terrain removes tangents, leaving location 4 available.
                crate::terrain::TEXTURE[0].at_shader_location(4),
                crate::terrain::TEXTURE[1].at_shader_location(12),
                crate::terrain::TEXTURE[2].at_shader_location(13),
                crate::terrain::TEXTURE[3].at_shader_location(14),
                crate::terrain::TEXTURE[4].at_shader_location(15),
            ])?;
            descriptor.vertex.buffers[0]
                .attributes
                .extend(extra.attributes);
        }
        Ok(())
    }
}

#[derive(ShaderType, Clone, Debug, PartialEq)]
struct FogExtension {
    color: Vec4,
    clipping: Vec4,
    table: [Vec4; 16],
    water: Vec4,
    obstruction: Vec4,
    ambient: Vec4,
    directional: Vec4,
    direction: Vec4,
    /// x: 1 while `Area::Lighting` is Modern; y: 1 while `Area::Textures` is Modern, which
    /// point-samples world textures. z enables optional anisotropic filtering. w: 1 while
    /// modern-lit water is glossy.
    lighting: Vec4,
}

/// The fog the scene materials use for the current world, for passes that fog without them.
#[derive(Resource, Default, Clone, PartialEq)]
// Only the ray-traced fog pass reads it.
#[cfg_attr(not(feature = "raytracing"), allow(dead_code))]
struct SceneFog(Option<FogExtension>);

impl FogExtension {
    fn modern_lighting(&self) -> bool {
        self.lighting.x != 0.0
    }

    /// The water gloss switch of the modern lighting; glossy without the effects resource.
    fn set_water_gloss(&mut self, effects: Option<&ModernEffects>) {
        self.lighting.w = f32::from(u8::from(effects.is_none_or(|effects| effects.water_gloss)));
    }
}

// Bindless where the platform allows, so models with different textures share a batch; the
// values travel in one buffer, `ModelUniform`, which also keeps WebGL within its fragment binding
// budget.
#[derive(Asset, TypePath, AsBindGroup, Clone, PartialEq)]
#[bind_group_data(ModelKey)]
#[data(50, ModelUniform, binding_array(101))]
#[bindless(index_table(range(50..52), binding(100)))]
pub(crate) struct ModelExtension {
    fog: FogExtension,
    /// The light table of `lighting::runtime`, RGBA8 bytes of 32-bit floats.
    #[texture(51)]
    lights: Handle<Image>,
    placement: Mat4,
    lighting: Vec4,
    solid_color: Vec4,
    compositing: Vec4,
    chroma_key: Vec4,
    texture_layout: UVec4,
    texture_scale: Vec4,
    /// The texture is water by SURFACE.INI; the modern screen pass reflects it without ripples.
    calm_water: bool,
    camera_subject: bool,
}

/// `ModelExtension` as the shaders read it, `ModelMaterial` in `model_lights.wesl`.
#[derive(ShaderType)]
struct ModelUniform {
    fog: FogExtension,
    model: ModelParameters,
}

#[derive(ShaderType)]
struct ModelParameters {
    placement: Mat4,
    parameters: Vec4,
    solid_color: Vec4,
    compositing: Vec4,
    chroma_key: Vec4,
    texture_layout: UVec4,
    texture_scale: Vec4,
    /// x: 1 on calm water; y: 1 on geometry belonging to the camera subject.
    surface: Vec4,
}

impl From<&ModelExtension> for ModelUniform {
    fn from(extension: &ModelExtension) -> Self {
        Self {
            fog: extension.fog.clone(),
            model: ModelParameters {
                placement: extension.placement,
                parameters: extension.lighting,
                solid_color: extension.solid_color,
                compositing: extension.compositing,
                chroma_key: extension.chroma_key,
                texture_layout: extension.texture_layout,
                texture_scale: extension.texture_scale,
                surface: Vec4::new(
                    f32::from(extension.calm_water),
                    f32::from(extension.camera_subject),
                    0.0,
                    0.0,
                ),
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ModelKey {
    flat: bool,
    write_depth: bool,
    always_pass: bool,
    keyed: bool,
    modern: bool,
}

impl From<&ModelExtension> for ModelKey {
    fn from(extension: &ModelExtension) -> Self {
        Self {
            flat: extension.compositing.x >= 0.0,
            write_depth: extension.compositing.y as u16 & 0x200 == 0,
            always_pass: extension.compositing.y as u16 & 0x100 != 0,
            keyed: extension.chroma_key.w != 0.0,
            // Flats are sprites and keep the original's shading.
            modern: extension.fog.modern_lighting() && extension.compositing.x < 0.0,
        }
    }
}

impl MaterialExtension for ModelExtension {
    fn specialize(
        _pipeline: &bevy::pbr::MaterialExtensionPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: bevy::pbr::MaterialExtensionKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        if is_prepass(descriptor) {
            // The camera prepass, which writes normals, cuts keyed texels out in
            // `model_prepass.wesl`; the shadow pass runs no fragment shader, so keyed models
            // still cast no shadow.
            if key.bind_group_data.flat
                || (key.bind_group_data.keyed && !has_def(descriptor, "NORMAL_PREPASS"))
            {
                skip_prepass(descriptor);
            }
            return Ok(());
        }
        if key.bind_group_data.modern {
            define_modern_lighting(descriptor);
        }
        if layout.0.contains(crate::model_pack::UPSTREAM_TINT) {
            descriptor.vertex.shader_defs.push("UPSTREAM_TINT".into());
            if let Some(fragment) = &mut descriptor.fragment {
                fragment.shader_defs.push("UPSTREAM_TINT".into());
            }
            let extra = layout
                .0
                .get_layout(&[crate::model_pack::UPSTREAM_TINT.at_shader_location(15)])?;
            descriptor.vertex.buffers[0]
                .attributes
                .extend(extra.attributes);
        }
        if layout.0.contains(clipping::PROJECTED) {
            descriptor.vertex.shader_defs.push("PREPARED_MODEL".into());
            if let Some(fragment) = &mut descriptor.fragment {
                fragment.shader_defs.push("PREPARED_MODEL".into());
            }
            let extra = layout.0.get_layout(&[
                clipping::PROJECTED.at_shader_location(6),
                crate::terrain::RED.at_shader_location(7),
                crate::terrain::GREEN.at_shader_location(8),
                crate::terrain::BLUE.at_shader_location(9),
                crate::terrain::TEXTURE[0].at_shader_location(10),
                crate::terrain::TEXTURE[1].at_shader_location(11),
                crate::terrain::TEXTURE[2].at_shader_location(12),
                crate::terrain::TEXTURE[3].at_shader_location(13),
                crate::terrain::TEXTURE[4].at_shader_location(14),
            ])?;
            descriptor.vertex.buffers[0]
                .attributes
                .extend(extra.attributes);
        }
        if key.bind_group_data.flat
            && let Some(depth) = &mut descriptor.depth_stencil
        {
            depth.depth_write_enabled = Some(key.bind_group_data.write_depth);
            depth.depth_compare = Some(if key.bind_group_data.always_pass {
                bevy::render::render_resource::CompareFunction::Always
            } else {
                bevy::render::render_resource::CompareFunction::Greater
            });
        }
        Ok(())
    }
    fn vertex_shader() -> ShaderRef {
        "embedded://cyrus_render/scene_fog.wesl".into()
    }
    fn fragment_shader() -> ShaderRef {
        "embedded://cyrus_render/scene_fog.wesl".into()
    }
    fn prepass_fragment_shader() -> ShaderRef {
        "embedded://cyrus_render/model_prepass.wesl".into()
    }
}

#[derive(Component)]
struct RejectedLighting;

pub(crate) struct FogPlugin;
impl Plugin for FogPlugin {
    fn build(&self, app: &mut App) {
        geometry::register(app);
        texture::register(app);
        effects::register(app);
        clipping::register(app);
        compositing::register(app);
        load_shader_library!(app, "glide_fog.wesl");
        load_shader_library!(app, "scene_shading.wesl");
        load_shader_library!(app, "geometry_surface.wesl");
        load_shader_library!(app, "model_lights.wesl");
        load_shader_library!(app, "sampling.wesl");
        load_shader_library!(app, "terrain_texture.wesl");
        load_shader_library!(app, "terrain_surface.wesl");
        load_shader_library!(app, "camera_obstruction.wesl");
        embedded_asset!(app, "scene_fog.wesl");
        embedded_asset!(app, "model_prepass.wesl");
        embedded_asset!(app, "terrain.wesl");
        app.init_resource::<RenderDistance>()
            .init_resource::<SceneFog>()
            .add_plugins((
                MaterialPlugin::<SceneMaterial>::default(),
                MaterialPlugin::<TerrainMaterial>::default(),
            ))
            .add_systems(
                Update,
                (
                    apply_scene_fog.in_set(SceneModelsReady),
                    prepare_flat_compositing,
                )
                    .after(crate::flat::PrepareFlats)
                    .after(cyrus_script::script::OrdinaryUpdates),
            );
    }
}

fn prepare_flat_compositing(
    mut commands: Commands,
    mut cameras: Query<(Entity, Option<&mut bevy::pbr::ScreenSpaceTransmission>), With<ViewCamera>>,
    flats: Query<&crate::flat::Flat>,
) {
    let steps = flats.iter().len().max(1);
    for (camera, transmission) in &mut cameras {
        if let Some(mut transmission) = transmission {
            if transmission.steps != steps {
                transmission.steps = steps;
            }
        } else {
            commands
                .entity(camera)
                .insert(bevy::pbr::ScreenSpaceTransmission { steps, ..default() });
        }
    }
}

/// Everything that can make a live scene material's light texture differ from the current one:
/// the texture handle itself, a material assigned or replaced, a node re-parented or released
/// from staging, and a material asset added or changed.
#[derive(bevy::ecs::system::SystemParam)]
struct LightBindingInputs<'w, 's> {
    previous: Local<'s, Option<Handle<Image>>>,
    assigned: Query<'w, 's, (), Changed<MeshMaterial3d<SceneMaterial>>>,
    reparented: Query<'w, 's, (), Changed<ChildOf>>,
    released: RemovedComponents<'w, 's, crate::persistence::StagedRenderRoot>,
    /// Absent only where no material plugin registered the stream; every pass then runs.
    material_events: Option<MessageReader<'w, 's, AssetEvent<SceneMaterial>>>,
}

impl LightBindingInputs<'_, '_> {
    /// Whether the light-texture pass can change anything this frame. Consumes the change streams.
    fn changed(mut self, light_texture: &Handle<Image>) -> bool {
        let released = self.released.read().count() > 0;
        // Read the whole stream, so stale events do not trigger a later pass.
        let materials = self.material_events.as_mut().is_none_or(|events| {
            events
                .read()
                .filter(|event| {
                    matches!(
                        event,
                        AssetEvent::Added { .. } | AssetEvent::Modified { .. }
                    )
                })
                .count()
                > 0
        });
        let texture = self.previous.as_ref() != Some(light_texture);
        *self.previous = Some(light_texture.clone());
        texture || released || materials || !self.assigned.is_empty() || !self.reparented.is_empty()
    }
}

// This system joins the active environment, camera and GLTF material assets.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn apply_scene_fog(
    mut commands: Commands,
    request: Res<EnvironmentRequest>,
    environments: Res<Assets<Environment>>,
    distance: Res<RenderDistance>,
    (fidelity, daylight, inputs, effects, scene_fog): (
        Res<Fidelity>,
        Option<Res<Daylight>>,
        Option<Res<crate::hooks::EffectSlots>>,
        Option<Res<ModernEffects>>,
        Option<ResMut<SceneFog>>,
    ),
    mut cameras: Query<(&mut Projection, Option<&Transform>), With<ViewCamera>>,
    mut entities: Query<
        (
            Entity,
            &MeshMaterial3d<StandardMaterial>,
            &mut Mesh3d,
            Option<&RenderLayers>,
            Option<&bevy::gltf::GltfExtras>,
            Option<&bevy::gltf::GltfMaterialExtras>,
            Option<&bevy::gltf::GltfMaterialName>,
        ),
        (Without<RejectedLighting>, Without<ray_tracing::StandIn>),
    >,
    mut meshes: ResMut<Assets<Mesh>>,
    materials: Res<Assets<StandardMaterial>>,
    names: Query<&Name>,
    hierarchy: (
        Query<&ChildOf>,
        Query<(), With<crate::persistence::StagedRenderRoot>>,
        Query<&cyrus_script::script::ScriptBinding>,
        LightBindingInputs,
        Query<(), With<cyrus_script::player::Player>>,
    ),
    mut fog_materials: ResMut<Assets<SceneMaterial>>,
    mut converted: Local<MaterialCache>,
    mut terrain_materials: ResMut<Assets<TerrainMaterial>>,
    mut terrain_cache: Local<HashMap<AssetId<StandardMaterial>, Handle<TerrainMaterial>>>,
    runtime: (
        Local<Option<(AssetId<Environment>, FogExtension)>>,
        Local<crate::lighting::runtime::RuntimeLights>,
        ResMut<Assets<Image>>,
        Query<(Entity, &MeshMaterial3d<SceneMaterial>)>,
        Query<(Entity, &MeshMaterial3d<TerrainMaterial>)>,
        Query<&bevy::gltf::GltfExtras>,
        Query<&crate::flat::Flat>,
        (
            Option<Res<cyrus_script::script::ScriptActors>>,
            Option<Res<cyrus_world::lifecycle::PreparedWorld>>,
            Option<Res<cyrus_world::animation::AnimationRequest>>,
            Option<Res<Assets<cyrus_assets::animation::Animations>>>,
            Option<Res<crate::environment::ActiveEnvironment>>,
        ),
        crate::lighting::runtime::LightView,
    ),
) {
    let (parents, staged, actor_bindings, mut light_inputs, players) = hierarchy;
    let (
        mut previous,
        mut lights,
        mut images,
        scene_handles,
        terrain_handles,
        node_extras,
        flats,
        light_owners,
        light_view,
    ) = runtime;
    let (Some(environment), Some([near, far])) =
        (environments.get(&request.0), distance.effective(&fidelity))
    else {
        // Change streams can expire unread meanwhile; the next pass checks every material.
        *light_inputs.previous = None;
        return;
    };
    let position = cameras
        .iter()
        .find_map(|(_, transform)| transform.map(|t| t.translation))
        .unwrap_or_default();
    let retained_world = light_owners
        .0
        .as_ref()
        .zip(light_owners.1.as_ref())
        .and_then(|(actors, prepared)| {
            let current = actors.current.as_ref()?;
            owns_prepared_environment(
                current,
                prepared,
                &request,
                light_owners.4.as_deref(),
                light_owners.2.as_deref(),
                light_owners.3.as_deref(),
            )
            .then_some(current)
        });
    let retained_lights = retained_world.map(|current| current.object_lights());
    let transient = retained_world
        .map(|world| world.held_torch_lights())
        .unwrap_or_default();
    let light_texture = lights.update_with_transient(
        request.0.id(),
        retained_lights
            .as_deref()
            .unwrap_or(&environment.object_lights),
        &transient,
        light_view.position(
            position,
            retained_world
                .and_then(|world| world.camera())
                .map(|camera| camera.current),
        ),
        &mut images,
    );
    for (mut projection, _) in &mut cameras {
        if let Projection::Custom(custom) = &mut *projection
            && let Some(crate::camera::projection::GameProjection(perspective)) = custom.get_mut()
            && (perspective.near != near / 20.0 || perspective.far != far / 20.0)
        {
            perspective.near = near / 20.0;
            perspective.far = far / 20.0;
        }
    }
    let mut extension = fog_extension(environment, &fidelity, [near, far]);
    // A provider's terrain surface slot; without one the shaders keep the original look.
    extension.water = inputs
        .as_deref()
        .map_or(Vec4::ZERO, crate::hooks::EffectSlots::terrain_surface);
    extension.obstruction = inputs
        .as_deref()
        .map_or(Vec4::ZERO, crate::hooks::EffectSlots::camera_obstruction);
    extension.set_water_gloss(effects.as_deref());
    // The modern day/night cycle tints the fog with the sky.
    if let Some(sky) = daylight.and_then(|daylight| daylight.0) {
        extension.color = (extension.color.truncate() * sky.tint).extend(extension.color.w);
    }
    if request.is_changed()
        || previous
            .as_ref()
            .is_none_or(|(source, _)| *source != request.0.id())
    {
        converted.clear();
        terrain_cache.clear();
    }
    let is_live = |entity| {
        !std::iter::once(entity)
            .chain(parents.iter_ancestors(entity))
            .any(|node| staged.contains(node))
    };
    if light_inputs.changed(&light_texture) {
        for (entity, handle) in &scene_handles {
            if !is_live(entity) {
                continue;
            }
            if let Some(mut material) = fog_materials.get_mut(&handle.0)
                && material.extension.lights != light_texture
            {
                material.extension.lights = light_texture.clone();
            }
        }
    }
    if previous.as_ref().is_none_or(|(_, old)| *old != extension) {
        // Retained assets from a departed world must not trigger fresh GPU uploads.
        for id in scene_handles
            .iter()
            .filter(|(entity, _)| is_live(*entity))
            .map(|(_, h)| h.0.id())
            .collect::<HashSet<_>>()
        {
            let Some(mut material) = fog_materials.get_mut(id) else {
                continue;
            };
            let terrain = material.extension.fog.water.y;
            material.extension.fog = extension.clone();
            material.extension.fog.water.y = terrain;
        }
        for id in terrain_handles
            .iter()
            .filter(|(entity, _)| is_live(*entity))
            .map(|(_, h)| h.0.id())
            .collect::<HashSet<_>>()
        {
            let Some(mut material) = terrain_materials.get_mut(id) else {
                continue;
            };
            material.extension.fog = extension.clone();
            material.extension.fog.water.y = 1.0;
        }
    }
    if let Some(mut scene_fog) = scene_fog {
        scene_fog.set_if_neq(SceneFog(Some(extension.clone())));
    }
    *previous = Some((request.0.id(), extension.clone()));
    for (entity, handle, mut mesh, layers, extras, material_extras, material_name) in &mut entities
    {
        if layers.is_some_and(|layers| !layers.intersects(&RenderLayers::default())) {
            continue;
        }
        if std::iter::once(entity)
            .chain(parents.iter_ancestors(entity))
            .any(|node| staged.contains(node))
        {
            continue;
        }
        let Some(base) = materials.get(&handle.0) else {
            continue;
        };
        let terrain = is_under_terrain(entity, &parents, &names);
        if terrain && environment.terrain_lighting.is_some() {
            let material = terrain_cache
                .entry(handle.0.id())
                .or_insert_with(|| {
                    let mut fog = extension.clone();
                    fog.water.y = 1.0;
                    terrain_materials.add(TerrainMaterial {
                        base: base.clone(),
                        extension: TerrainExtension { fog },
                    })
                })
                .clone();
            commands
                .entity(entity)
                .remove::<MeshMaterial3d<StandardMaterial>>()
                .insert(MeshMaterial3d(material));
            continue;
        }
        let static_instance = static_lighting_instance(entity, &parents, &names, environment);
        let actor_binding = std::iter::once(entity)
            .chain(parents.iter_ancestors(entity))
            .find_map(|ancestor| {
                actor_bindings
                    .get(ancestor)
                    .ok()
                    .map(|binding| (ancestor, binding))
            });
        // Static actor geometry can arrive before the logical binding. Keep its
        // source material until the entry checkpoint can be resolved.
        let actor_geometry = is_actor_geometry(entity, &parents, &names);
        if actor_geometry
            && actor_binding.is_none()
            && !environment.prelighting.instances.is_empty()
            && !environment.prelighting.lights.is_empty()
        {
            continue;
        }
        let instance = if !environment.prelighting.instances.is_empty()
            && !environment.prelighting.lights.is_empty()
            && let Some((ancestor, binding)) = actor_binding
        {
            let Some(world) = retained_world.filter(|world| {
                binding.actor.generation == world.generation()
                    && light_owners
                        .2
                        .as_ref()
                        .is_some_and(|request| binding.source == request.0)
            }) else {
                continue;
            };
            let Ok(input) = world.actor_prelight(binding.actor) else {
                continue;
            };
            input.map(|input| {
                (
                    ancestor,
                    world.generation(),
                    crate::lighting::ModelLightingInstance::from(input),
                )
            })
        } else {
            static_instance
        };
        let mut radius = 0;
        let mut solid_rgb = None;
        let mut attributes = None;
        let mut chroma_key = Vec4::ZERO;
        let mut texture_layout = UVec4::ZERO;
        let mut texture_scale = Vec4::ZERO;
        if base
            .base_color_texture
            .as_ref()
            .is_some_and(|image| !images.contains(image))
        {
            continue;
        }
        if !terrain {
            let Some(original) = meshes.get(&mesh.0) else {
                continue;
            };
            let prepared = extras
                .ok_or_else(|| anyhow::anyhow!("missing model lighting metadata"))
                .and_then(|extras| {
                    prepare_model_geometry(
                        environment,
                        base,
                        original,
                        &extras.value,
                        material_extras.map(|extras| extras.value.as_str()),
                        std::iter::once(entity)
                            .chain(parents.iter_ancestors(entity))
                            .filter_map(|ancestor| {
                                node_extras
                                    .get(ancestor)
                                    .ok()
                                    .map(|extras| extras.value.as_str())
                            }),
                        flats.get(entity).ok(),
                        instance.as_ref().map(|(_, _, instance)| instance),
                        &images,
                    )
                });
            match prepared {
                Ok(prepared) => {
                    solid_rgb = prepared.solid_rgb;
                    attributes = prepared.attributes;
                    chroma_key = prepared.chroma_key;
                    texture_layout = prepared.texture_layout;
                    texture_scale = prepared.texture_scale;
                    mesh.0 = meshes.add(prepared.mesh);
                    radius = prepared.radius;
                }
                Err(error) => {
                    error!(
                        "world {} mesh {:?}: {error}; re-export the world",
                        request
                            .0
                            .path()
                            .map_or("unknown".into(), ToString::to_string),
                        names.get(entity).map(Name::as_str)
                    );
                    commands
                        .entity(entity)
                        .insert((RejectedLighting, Visibility::Hidden));
                    continue;
                }
            }
        }
        let camera_subject = std::iter::once(entity)
            .chain(parents.iter_ancestors(entity))
            .any(|ancestor| players.contains(ancestor));
        let material = converted
            .entry((
                handle.0.id(),
                radius,
                solid_rgb,
                instance
                    .as_ref()
                    .map(|(entity, generation, _)| (*entity, *generation)),
                attributes,
                flats.get(entity).ok().map(|flat| flat.alpha),
                camera_subject,
            ))
            .or_insert_with(|| {
                let mut material = model_material(
                    base,
                    &extension,
                    terrain,
                    flats.get(entity).ok(),
                    instance.as_ref().map(|(_, _, instance)| instance),
                    radius,
                    solid_rgb,
                    attributes,
                    chroma_key,
                    texture_layout,
                    texture_scale,
                    &light_texture,
                );
                material.extension.calm_water =
                    !terrain && is_water_texture(material_name, environment);
                material.extension.camera_subject = camera_subject;
                fog_materials.add(material)
            })
            .clone();
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert((MeshMaterial3d(material), PreparedModel));
    }
}

/// Whether the entity or one of its ancestors is the world's `Terrain` node.
pub(crate) fn is_under_terrain(
    entity: Entity,
    parents: &Query<&ChildOf>,
    names: &Query<&Name>,
) -> bool {
    std::iter::once(entity)
        .chain(parents.iter_ancestors(entity))
        .any(|ancestor| {
            names
                .get(ancestor)
                .is_ok_and(|name| name.as_str() == "Terrain")
        })
}

/// The prelit instance record of the nearest named ancestor, with the node that owns it.
fn static_lighting_instance(
    entity: Entity,
    parents: &Query<&ChildOf>,
    names: &Query<&Name>,
    environment: &Environment,
) -> Option<(Entity, u64, crate::lighting::ModelLightingInstance)> {
    std::iter::once(entity)
        .chain(parents.iter_ancestors(entity))
        .find_map(|ancestor| {
            names.get(ancestor).ok().and_then(|name| {
                environment
                    .prelighting
                    .instances
                    .get(name.as_str())
                    .map(|instance| {
                        (
                            ancestor,
                            0,
                            crate::lighting::ModelLightingInstance::from(instance),
                        )
                    })
            })
        })
}

/// Whether the entity sits under an actor body node (`B_<index>_...`).
fn is_actor_geometry(entity: Entity, parents: &Query<&ChildOf>, names: &Query<&Name>) -> bool {
    std::iter::once(entity)
        .chain(parents.iter_ancestors(entity))
        .any(|ancestor| {
            names.get(ancestor).is_ok_and(|name| {
                name.as_str()
                    .strip_prefix("B_")
                    .and_then(|name| name.split_once('_'))
                    .is_some_and(|(index, _)| index.parse::<usize>().is_ok())
            })
        })
}

/// Whether a model mesh's texture is water by SURFACE.INI, read from the glTF material name
/// preservation gives it, `TEXBSI.<set> / <name> (image <index>)`.
pub fn is_water_texture(
    name: Option<&bevy::gltf::GltfMaterialName>,
    environment: &Environment,
) -> bool {
    let Some((set, rest)) = name
        .and_then(|name| name.0.strip_prefix("TEXBSI."))
        .and_then(|rest| rest.split_once(' '))
    else {
        return false;
    };
    let image = rest
        .rsplit_once("(image ")
        .and_then(|(_, image)| image.strip_suffix(')'))
        .and_then(|image| image.parse::<u16>().ok());
    match (set.parse::<u16>(), image) {
        (Ok(set), Some(image)) if image < 128 => environment
            .water_textures
            .binary_search(&((set << 7) | image))
            .is_ok(),
        _ => false,
    }
}

// Material assembly combines independently authored surface, instance-lighting and texture inputs.
#[allow(clippy::too_many_arguments)]
fn model_material(
    base: &StandardMaterial,
    extension: &FogExtension,
    terrain: bool,
    flat: Option<&crate::flat::Flat>,
    instance: Option<&crate::lighting::ModelLightingInstance>,
    radius: i32,
    solid_rgb: Option<[u8; 3]>,
    attributes: Option<u8>,
    chroma_key: Vec4,
    texture_layout: UVec4,
    texture_scale: Vec4,
    light_texture: &Handle<Image>,
) -> SceneMaterial {
    let mut extension = extension.clone();
    extension.water.y = u8::from(terrain) as f32;
    let mut base = base.clone();
    if flat.is_some() {
        base.specular_transmission = 1.0;
    }
    // Known opaque paths bypass the generic material alpha mask.
    if attributes.is_some_and(|flags| flags & 2 == 0) {
        base.alpha_mode = AlphaMode::Opaque;
    }
    SceneMaterial {
        base,
        extension: ModelExtension {
            solid_color: solid_rgb.map_or(Vec4::ZERO, |rgb| {
                Vec3::from_array(rgb.map(f32::from)).extend(1.0)
            }),
            chroma_key,
            texture_layout,
            texture_scale,
            fog: extension,
            compositing: Vec4::new(
                flat.map_or(-1.0, |flat| f32::from(flat.alpha)),
                0.0,
                0.0,
                0.0,
            ),
            lights: light_texture.clone(),
            placement: instance.map_or(Mat4::IDENTITY, |instance| {
                let m = instance.matrix;
                Mat4::from_cols(
                    Vec4::new(m[0][0], m[1][0], m[2][0], 0.0),
                    Vec4::new(m[0][1], m[1][1], m[2][1], 0.0),
                    Vec4::new(m[0][2], m[1][2], m[2][2], 0.0),
                    Vec3::from_array(instance.position).extend(1.0),
                )
            }),
            lighting: Vec4::new(
                flat.map_or(radius as f32 / 256.0, |flat| flat.radius),
                u8::from(instance.is_some()) as f32,
                u8::from(!terrain) as f32,
                attributes.map_or(-1.0, f32::from),
            ),
            calm_water: false,
            camera_subject: false,
        },
    }
}

/// The fog uniform for `environment`. Its lighting flag selects the modern shader branch, which
/// draws the world-space geometry of modern lighting, which ray tracing traces.
fn fog_extension(
    environment: &Environment,
    fidelity: &Fidelity,
    [near, far]: [f32; 2],
) -> FogExtension {
    FogExtension {
        ambient: Vec3::from(environment.model_lighting.ambient).extend(0.0),
        directional: Vec3::from(environment.model_lighting.directional).extend(0.0),
        direction: Vec3::from(environment.model_lighting.direction).extend(0.0),
        color: Vec3::from_array(environment.background.map(|v| v as f32 / 255.0)).extend(0.0),
        clipping: Vec4::new(
            near,
            far,
            u8::from(fidelity.mode(Area::Fog) == Mode::Modern) as f32,
            0.0,
        ),
        water: Vec4::ZERO,
        obstruction: Vec4::ZERO,
        lighting: Vec4::new(
            u8::from(fidelity.mode(Area::Lighting) == Mode::Modern) as f32,
            u8::from(fidelity.mode(Area::Textures) == Mode::Modern) as f32,
            u8::from(fidelity.mode(Area::AnisotropicFiltering) == Mode::Modern) as f32,
            // Glossy water; see `FogExtension::set_water_gloss`.
            1.0,
        ),
        table: environment
            .fog_table
            .map(|values| Vec4::from_array(values.map(|value| value as f32))),
    }
}

struct PreparedModelGeometry {
    mesh: Mesh,
    radius: i32,
    solid_rgb: Option<[u8; 3]>,
    attributes: Option<u8>,
    chroma_key: Vec4,
    texture_layout: UVec4,
    texture_scale: Vec4,
}

// Shared validation is independent of asset allocation and entity publication.
#[allow(clippy::too_many_arguments)]
fn prepare_model_geometry<'a>(
    environment: &Environment,
    base: &StandardMaterial,
    original: &Mesh,
    extras: &str,
    material_extras: Option<&str>,
    ancestry: impl IntoIterator<Item = &'a str>,
    flat: Option<&crate::flat::Flat>,
    instance: Option<&crate::lighting::ModelLightingInstance>,
    images: &Assets<Image>,
) -> anyhow::Result<PreparedModelGeometry> {
    let mut chroma_key = Vec4::ZERO;
    let mut texture_layout = UVec4::ZERO;
    let mut texture_scale = Vec4::ZERO;
    let mut attributes = crate::sampling::attributes(ancestry.into_iter())?;
    if flat.is_some() {
        // The material sampling word uses point/chroma bits shared with ROB flags.
        attributes = Some(3);
    }
    if attributes.is_some()
        && let Some(base_texture) = base.base_color_texture.as_ref()
        && let Some((key_index, key)) = crate::sampling::chroma_key(material_extras, extras)?
    {
        // w: 0 unkeyed, 1 keyed by palette entry zero, 2 keyed by the image's own FLAT key.
        let keyed = attributes.is_some_and(|flags| flags & 2 != 0);
        chroma_key = Vec3::from_array(key.map(f32::from)).extend(f32::from(
            u8::from(keyed) * if key_index != 0 { 2 } else { 1 },
        ));
        if flat.is_none() && attributes.is_some_and(|flags| flags & 4 == 0) {
            let image = images
                .get(base_texture)
                .ok_or_else(|| anyhow::anyhow!("model texture image is not loaded"))?;
            let layout = rgpre::import::bsi::GlideTextureLayout::new(
                [
                    u16::try_from(image.width())?,
                    u16::try_from(image.height())?,
                ],
                Some(environment.texture_scale),
            )?;
            let [w, h] = layout.allocation_dimensions().map(u32::from);
            let [x, y] = layout.sampling_stride().map(u32::from);
            texture_layout = UVec4::new(w, h, x, y);
            let [u, v] = layout.coordinate_scale();
            texture_scale = Vec4::new(u, v, layout.sampling_level() as f32, 0.0);
        }
    }
    let (mut mesh, radius, solid_rgb) = crate::lighting::model_mesh_at(
        original,
        extras,
        instance
            .filter(|_| !environment.prelighting.lights.is_empty())
            .map(|instance| (environment, instance)),
        // The selected world palette also owns standalone actor solids; ROB
        // provenance determines sampling flags, not palette selection.
        flat.is_none(),
    )?;
    if let Some(brightness) = flat.and_then(|flat| flat.brightness)
        && let Some(bevy::mesh::VertexAttributeValues::Float32x2(uv)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_UV_1)
    {
        for value in uv {
            value[0] = f32::from(brightness);
        }
    }
    Ok(PreparedModelGeometry {
        mesh,
        radius,
        solid_rgb,
        attributes,
        chroma_key,
        texture_layout,
        texture_scale,
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod actor_prelight_tests {
    use super::*;

    #[test]
    fn installed_static_actor_binds_baked_rgb_to_private_mesh() -> anyhow::Result<()> {
        use cyrus_assets::{install::GameInstall, native::Files};
        use cyrus_script::script::ScriptWorld;
        let root = std::env::var_os("REDGUARD_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../redguard")
            });
        let Ok(install) = GameInstall::open(&root) else {
            eprintln!("skipped: no install (bound static actor prelighting)");
            return Ok(());
        };
        let files = Files::open(&install)?;
        let prepare = |name: &str| -> anyhow::Result<Vec<u8>> {
            Ok(cyrus_assets::game::prepare(&files, name)?
                .remove(name)
                .unwrap())
        };
        let scripts = serde_json::from_slice(&prepare("TAVERN.scripts")?)?;
        let animations = serde_json::from_slice(&prepare("TAVERN.animations")?)?;
        let scene = cyrus_script::player::data::PlayerScene::decode(&prepare("TAVERN.player")?)?;
        let models = cyrus_collision::actor_models::ActorModelCollision::new(
            scene.collision.actor_models.as_ref().unwrap(),
        )?;
        let mut logical = ScriptWorld::prepare(&scripts, 80)?;
        logical.prepare_model_resources(&animations, &models)?;
        logical.prepare_actor_prelighting()?;
        let inputs = std::collections::BTreeMap::from([(
            15,
            logical.actor_prelight(logical.id(15)?)?.unwrap().clone(),
        )]);
        let environment_bytes = prepare("TAVERN.environment")?;
        let environment: Environment = serde_json::from_slice(&environment_bytes)?;
        assert_eq!(environment.prelighting.instances.len(), 21);
        assert_eq!(environment.prelighting.lights.len(), 10);
        let glb = gltf::Gltf::from_slice(&prepare("TAVERN.glb")?)?;
        let node = glb
            .nodes()
            .find(|node| node.name() == Some("B_015_FIRESND"))
            .unwrap();
        let primitive = node.mesh().unwrap().primitives().next().unwrap();
        let read = |semantic| -> Vec<[f32; 3]> {
            let accessor = primitive.get(&semantic).unwrap();
            assert_eq!(accessor.data_type(), gltf::accessor::DataType::F32);
            assert_eq!(accessor.dimensions(), gltf::accessor::Dimensions::Vec3);
            let view = accessor.view().unwrap();
            let bytes = glb.blob.as_ref().unwrap();
            let start = view.offset() + accessor.offset();
            (0..accessor.count())
                .map(|i| {
                    std::array::from_fn(|axis| {
                        let offset = start + i * view.stride().unwrap_or(12) + axis * 4;
                        f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
                    })
                })
                .collect()
        };
        let mut mesh = Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, read(gltf::Semantic::Positions));
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, read(gltf::Semantic::Normals));
        let mut world = World::new();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<SceneMaterial>>();
        world.init_resource::<Assets<TerrainMaterial>>();
        let original = world.resource_mut::<Assets<Mesh>>().add(mesh);
        let material = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial::default());
        let root = world
            .spawn((
                Name::new("B_015_FIRESND"),
                bevy::gltf::GltfExtras {
                    value: node.extras().as_ref().unwrap().get().to_owned(),
                },
                Visibility::Hidden,
            ))
            .id();
        let entity = world
            .spawn((
                ChildOf(root),
                Mesh3d(original.clone()),
                MeshMaterial3d(material),
                bevy::gltf::GltfExtras {
                    value: primitive.extras().as_ref().unwrap().get().to_owned(),
                },
            ))
            .id();
        let mut environments = Assets::<Environment>::default();
        let environment_handle =
            environments.add(serde_json::from_slice::<Environment>(&environment_bytes)?);
        world.insert_resource(environments);
        world.insert_resource(EnvironmentRequest(environment_handle));
        world.insert_resource(Fidelity::default());
        world.insert_resource(RenderDistance {
            original: Some([7.0, 3800.0]),
            override_far: None,
        });
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_scene_fog);
        schedule.run(&mut world);
        assert!(
            world
                .get::<MeshMaterial3d<StandardMaterial>>(entity)
                .is_some(),
            "unbound static actor converted before logical readiness"
        );
        assert!(world.get::<MeshMaterial3d<SceneMaterial>>(entity).is_none());
        world
            .entity_mut(root)
            .insert(crate::persistence::StagedRenderRoot);
        preparation::prepare_scene_materials(
            &mut world,
            &[root],
            &environment,
            Handle::<Environment>::default().id(),
            &Fidelity::default(),
            [7.0, 3800.0],
            Vec3::ZERO,
            &[],
            &inputs,
        )?;
        assert!(world.get::<MeshMaterial3d<SceneMaterial>>(entity).is_some());
        assert!(
            world
                .get::<MeshMaterial3d<StandardMaterial>>(entity)
                .is_none()
        );
        let bound = &world.get::<Mesh3d>(entity).unwrap().0;
        assert_ne!(bound.id(), original.id());
        let meshes = world.resource::<Assets<Mesh>>();
        assert!(
            meshes
                .get(&original)
                .unwrap()
                .attribute(Mesh::ATTRIBUTE_COLOR)
                .is_none()
        );
        let Some(bevy::mesh::VertexAttributeValues::Float32x4(colors)) =
            meshes.get(bound).unwrap().attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("static actor has no baked RGB")
        };
        assert!(!colors.is_empty());
        eprintln!(
            "FIRESND first RGB {:?}, vertices {}",
            colors[0],
            colors.len()
        );
        assert!(
            colors
                .iter()
                .all(|color| color.iter().all(|value| value.is_finite()))
        );
        Ok(())
    }
}
