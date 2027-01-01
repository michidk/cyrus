//! Shared materials for the models under modern lighting, so the camera's passes batch their draws.
//!
//! Every model has its own material because the material carries the original's per-object
//! placement, light radius and light texture, which only the original's vertex lighting reads.
//! Modern lighting replaces that lighting, so models whose remaining material values are equal
//! look the same through one material. Bevy batches draws by material; with one material per
//! model, every visible model was a batch of its own in the depth prepass and the opaque pass.
//! While `Area::Lighting` is Modern each static scene model draws with the shared material for its
//! values, and back in Faithful it gets its own again, brought up to date with the fog, light
//! texture and animation frame the shared one received meanwhile. Script actors keep their own:
//! their texture sets change per actor.
use super::super::SceneMaterial;
use super::super::texture::Binding;
use crate::camera::ViewCamera;
use crate::environment::EnvironmentRequest;
use crate::persistence::StagedRenderRoot;
use bevy::{camera::visibility::RenderLayers, platform::collections::HashMap, prelude::*};
use cyrus_script::script::ScriptBinding;

/// The shared material for each set of modern-relevant material values in the current world.
#[derive(Resource, Default)]
pub(super) struct SharedMaterials {
    environment: Option<AssetId<cyrus_assets::environment::Environment>>,
    by_key: HashMap<String, Handle<SceneMaterial>>,
}

/// A model drawing with a shared material, and its own material for Faithful.
#[derive(Component)]
pub(super) struct Unshared(Handle<SceneMaterial>);

/// A model that keeps its own material under modern lighting.
#[derive(Component)]
pub(super) struct KeepsOwn;

/// The values of `material` that modern lighting reads, with the animation it follows; models with
/// equal keys look the same through one material. Flats keep the original's shading and return
/// `None`.
fn key(material: &SceneMaterial, animation: Option<&Binding>) -> Option<String> {
    let model = &material.extension;
    if model.compositing.x >= 0.0 {
        return None;
    }
    Some(format!(
        "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}|{:?}|{}|{}",
        material.base,
        model.solid_color,
        model.chroma_key,
        model.compositing,
        model.lighting.w,
        model.texture_layout,
        model.texture_scale,
        model.fog.water.y,
        animation.map(|binding| &binding.key),
        model.calm_water,
        model.camera_subject,
    ))
}

/// Static scene models not yet on a shared material, with their render layers and script binding.
#[allow(clippy::type_complexity)]
type Unsorted<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut MeshMaterial3d<SceneMaterial>,
        Option<&'static RenderLayers>,
        Option<&'static Binding>,
    ),
    (
        Without<Unshared>,
        Without<KeepsOwn>,
        Without<crate::model_pack::Replacement>,
        Without<crate::model_pack::GeneratedPart>,
        With<super::glow::GlowChecked>,
    ),
>;

/// Where a model sits: its ancestors, the scripted or staged roots that keep their own materials,
/// and the view cameras' layers.
#[allow(clippy::type_complexity)]
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct Placement<'w, 's> {
    parents: Query<'w, 's, &'static ChildOf>,
    excluded: Query<'w, 's, (), Or<(With<ScriptBinding>, With<StagedRenderRoot>)>>,
    cameras: Query<'w, 's, Option<&'static RenderLayers>, With<ViewCamera>>,
}

/// Detach a pending asset override from batching while retaining its private
/// original-lighting material and the shared material's current environment.
pub(crate) fn retain_own_material(world: &mut World, entity: Entity) {
    let Some(own) = world.get::<Unshared>(entity).map(|source| source.0.clone()) else {
        return;
    };
    let Some(current) = world
        .get::<MeshMaterial3d<SceneMaterial>>(entity)
        .map(|source| source.0.clone())
    else {
        return;
    };
    {
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        let Some(current) = materials.get(&current).cloned() else {
            return;
        };
        let Some(mut original) = materials.get_mut(&own) else {
            return;
        };
        refresh_environment(&mut original, &current);
    }
    world
        .entity_mut(entity)
        .insert(MeshMaterial3d(own))
        .remove::<Unshared>();
}

fn refresh_environment(original: &mut SceneMaterial, current: &SceneMaterial) {
    let terrain = original.extension.fog.water.y;
    original.base.base_color_texture = current.base.base_color_texture.clone();
    original.extension.fog = current.extension.fog.clone();
    original.extension.fog.water.y = terrain;
    original.extension.lights = current.extension.lights.clone();
}

/// Moves visible static scene models onto shared materials.
pub(super) fn share(
    mut commands: Commands,
    request: Res<EnvironmentRequest>,
    mut shared: ResMut<SharedMaterials>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut models: Unsorted,
    placement: Placement,
) {
    let Placement {
        parents,
        excluded,
        cameras,
    } = placement;
    if shared.environment != Some(request.0.id()) {
        shared.environment = Some(request.0.id());
        shared.by_key.clear();
    }
    let seen = cameras.iter().fold(RenderLayers::none(), |seen, layers| {
        seen.union(layers.unwrap_or(&RenderLayers::default()))
    });
    for (entity, mut handle, layers, animation) in &mut models {
        // Clipped models' camera-space draws stay hidden under modern lighting; they are skipped
        // until the camera sees them.
        if !layers.unwrap_or(&RenderLayers::default()).intersects(&seen) {
            continue;
        }
        let Some(material) = materials.get(&handle.0) else {
            continue;
        };
        let actor = std::iter::once(entity)
            .chain(parents.iter_ancestors(entity))
            .any(|node| excluded.contains(node));
        let Some(key) = key(material, animation).filter(|_| !actor) else {
            // A model can despawn before these commands apply (a world loading in), so the
            // marker insert and removal tolerate a missing entity.
            commands.entity(entity).try_insert(KeepsOwn);
            continue;
        };
        let material = material.clone();
        let target = shared
            .by_key
            .entry(key)
            .or_insert_with(|| materials.add(material))
            .clone();
        let own = std::mem::replace(&mut handle.0, target);
        commands.entity(entity).try_insert(Unshared(own));
    }
}

/// Gives every model its own material back, with what the shared one received meanwhile.
pub(super) fn unshare(
    commands: &mut Commands,
    shared: &mut SharedMaterials,
    materials: &mut Assets<SceneMaterial>,
    models: &mut Query<
        (Entity, &mut MeshMaterial3d<SceneMaterial>, &Unshared),
        Without<crate::model_pack::Replacement>,
    >,
    kept: &Query<Entity, With<KeepsOwn>>,
) {
    for (entity, mut handle, Unshared(own)) in models.iter_mut() {
        if let Some(current) = materials.get(&handle.0).cloned()
            && let Some(mut material) = materials.get_mut(own)
        {
            refresh_environment(&mut material, &current);
        }
        handle.0 = own.clone();
        commands.entity(entity).try_remove::<Unshared>();
    }
    for entity in kept {
        commands.entity(entity).try_remove::<KeepsOwn>();
    }
    shared.by_key.clear();
}

#[cfg(test)]
mod tests {
    use super::super::super::{FogExtension, model_material};
    use super::*;

    #[test]
    fn camera_subject_geometry_never_shares_an_obstruction_material_with_scenery() {
        let mut material = crate::fog::fixture_model_material(Handle::default());
        let scenery = key(&material, None);
        assert_eq!(
            super::super::super::ModelUniform::from(&material.extension)
                .model
                .surface
                .y,
            0.0
        );
        material.extension.camera_subject = true;
        assert_ne!(key(&material, None), scenery);
        assert_eq!(
            super::super::super::ModelUniform::from(&material.extension)
                .model
                .surface
                .y,
            1.0
        );
    }

    fn fog(lights_on: f32) -> FogExtension {
        FogExtension {
            color: Vec4::ZERO,
            clipping: Vec4::ZERO,
            table: [Vec4::ZERO; 16],
            water: Vec4::ZERO,
            obstruction: Vec4::ZERO,
            ambient: Vec4::ZERO,
            directional: Vec4::ZERO,
            direction: Vec4::ZERO,
            lighting: Vec4::new(lights_on, 0.0, 0.0, 0.0),
        }
    }

    /// A model whose per-object light radius differs, which modern lighting does not read.
    fn model(world: &mut World, radius: i32, chroma_key: Vec4) -> Entity {
        let material = model_material(
            &StandardMaterial::default(),
            &fog(1.0),
            false,
            None,
            None,
            radius,
            None,
            None,
            chroma_key,
            UVec4::ZERO,
            Vec4::ZERO,
            &Handle::default(),
        );
        let handle = world.resource_mut::<Assets<SceneMaterial>>().add(material);
        world
            .spawn((MeshMaterial3d(handle), super::super::glow::GlowChecked))
            .id()
    }

    fn material(world: &World, entity: Entity) -> AssetId<SceneMaterial> {
        world
            .get::<MeshMaterial3d<SceneMaterial>>(entity)
            .unwrap()
            .0
            .id()
    }

    #[test]
    fn asset_override_retains_private_material_and_current_environment() {
        let mut world = World::new();
        world.init_resource::<Assets<SceneMaterial>>();
        world.init_resource::<SharedMaterials>();
        world.insert_resource(EnvironmentRequest(Handle::default()));
        world.spawn(ViewCamera);
        let entity = model(&mut world, 10, Vec4::ZERO);
        let own = material(&world, entity);
        world.run_system_cached(share).unwrap();
        assert_ne!(material(&world, entity), own);
        let shared = world
            .get::<MeshMaterial3d<SceneMaterial>>(entity)
            .unwrap()
            .0
            .clone();
        world
            .resource_mut::<Assets<SceneMaterial>>()
            .get_mut(&shared)
            .unwrap()
            .extension
            .fog = fog(0.0);
        retain_own_material(&mut world, entity);
        assert_eq!(material(&world, entity), own);
        assert!(!world.entity(entity).contains::<Unshared>());
        let restored = world.resource::<Assets<SceneMaterial>>().get(own).unwrap();
        assert!(!restored.extension.fog.modern_lighting());
        assert_eq!(restored.extension.lighting.x, 10.0 / 256.0);
    }

    #[test]
    fn equal_modern_values_share_a_material_until_faithful_restores_each_own() {
        let mut world = World::new();
        world.init_resource::<Assets<SceneMaterial>>();
        world.init_resource::<SharedMaterials>();
        world.insert_resource(EnvironmentRequest(Handle::default()));
        world.spawn(ViewCamera);
        let first = model(&mut world, 10, Vec4::ZERO);
        let own = material(&world, first);
        let second = model(&mut world, 20, Vec4::ZERO);
        let keyed = model(&mut world, 10, Vec4::ONE);
        let staged = world.spawn(StagedRenderRoot).id();
        let actor = model(&mut world, 10, Vec4::ZERO);
        world.entity_mut(actor).insert(ChildOf(staged));

        world.run_system_cached(share).unwrap();
        assert_eq!(material(&world, first), material(&world, second));
        assert_ne!(material(&world, first), own);
        assert_ne!(material(&world, keyed), material(&world, first));
        assert!(world.entity(actor).contains::<KeepsOwn>());

        // Faithful lighting arrives through the shared material; the restored one must carry it.
        let shared = world
            .get::<MeshMaterial3d<SceneMaterial>>(first)
            .unwrap()
            .0
            .clone();
        world
            .resource_mut::<Assets<SceneMaterial>>()
            .get_mut(&shared)
            .unwrap()
            .extension
            .fog = fog(0.0);
        world
            .run_system_cached(
                |mut commands: Commands,
                 mut shared: ResMut<SharedMaterials>,
                 mut materials: ResMut<Assets<SceneMaterial>>,
                 mut models: Query<
                    (Entity, &mut MeshMaterial3d<SceneMaterial>, &Unshared),
                    Without<crate::model_pack::Replacement>,
                >,
                 kept: Query<Entity, With<KeepsOwn>>| {
                    unshare(
                        &mut commands,
                        &mut shared,
                        &mut materials,
                        &mut models,
                        &kept,
                    );
                },
            )
            .unwrap();
        assert_eq!(material(&world, first), own);
        assert!(!world.entity(first).contains::<Unshared>());
        assert!(!world.entity(actor).contains::<KeepsOwn>());
        let restored = world.resource::<Assets<SceneMaterial>>().get(own).unwrap();
        assert!(!restored.extension.fog.modern_lighting());
        // The per-object values the original lighting reads stay the model's own.
        assert_eq!(restored.extension.lighting.x, 10.0 / 256.0);
    }
}
