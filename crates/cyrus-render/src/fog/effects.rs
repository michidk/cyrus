//! Environmental pool presentation and retained draw cadence.
mod geometry;
mod observation;
pub use observation::inspect_effect_geometry;
mod timing;
pub(super) use timing::EffectDrawClock;

use super::{EffectDraw, EffectDrawView, SceneMaterial, TextureAnimations};
use crate::{camera::ViewCamera, environment::EnvironmentRequest};
use bevy::{camera::visibility::NoFrustumCulling, prelude::*};
use cyrus_assets::environment::Environment;
use cyrus_game::{AppState, fidelity::Fidelity};
use cyrus_script::script::{EnvironmentalEffect, ScriptActors};
use cyrus_world::lifecycle::PreparedWorld;

#[derive(Component)]
pub(super) struct EffectBillboard {
    pub slot: usize,
    pub alpha: u16,
    pub admitted: bool,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(in crate::fog) struct RetainedEffectDraw {
    pub slot: usize,
    pub descriptor: u32,
    pub position: [i32; 3],
    pub frame: usize,
}

struct Slot {
    entity: Entity,
    mesh: Handle<Mesh>,
    material: Handle<SceneMaterial>,
    shape: Option<(Vec2, u8, u16)>,
    position: Vec3,
}

#[derive(Resource, Default)]
struct LiveEffects {
    owner: Option<(AssetId<Environment>, u32, u64)>,
    repaint: bool,
    pending: Option<Vec<(usize, cyrus_script::script::EnvironmentalEffect)>>,
    slots: Vec<Slot>,
    /// Presentation slots for actor flat records, grown on demand and ordered after the pool.
    flat_slots: Vec<Slot>,
    pending_flats: Option<Vec<cyrus_script::script::ActorFlatDraw>>,
    flat_packets: Vec<(Vec3, super::EffectDraw)>,
    /// Flat textures already reported as missing from the prepared images.
    reported_flats: std::collections::BTreeSet<u16>,
    lights: crate::lighting::runtime::RuntimeLights,
}

pub(super) fn register(app: &mut App) {
    app.init_resource::<LiveEffects>()
        .add_systems(
            Update,
            bind.in_set(cyrus_script::script::SceneSubmission)
                .after(super::texture::TextureSystems::Bind),
        )
        .add_systems(
            Update,
            capture
                .in_set(cyrus_script::script::SceneSubmission)
                .after(bind),
        )
        .add_systems(
            PostUpdate,
            draw.after(super::texture::TextureSystems::Request)
                .before(bevy::asset::AssetEventSystems),
        );
}

// Bevy supplies independent source stores, logical ownership and derived GPU assets.
#[allow(clippy::too_many_arguments)]
fn bind(
    mut commands: Commands,
    request: Res<EnvironmentRequest>,
    environments: Res<Assets<Environment>>,
    prepared: Option<Res<PreparedWorld>>,
    ready: Option<Res<crate::ReadyScene>>,
    active: Option<Res<crate::environment::ActiveEnvironment>>,
    animation_sources: (
        Option<Res<cyrus_world::animation::AnimationRequest>>,
        Option<Res<Assets<cyrus_assets::animation::Animations>>>,
    ),
    mut actors: Option<ResMut<ScriptActors>>,
    mut textures: ResMut<TextureAnimations>,
    fidelity: Res<Fidelity>,
    distance: Res<super::RenderDistance>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut live: ResMut<LiveEffects>,
) {
    let world = actors.as_mut().and_then(|actors| actors.current.as_mut());
    let owner = world
        .as_ref()
        .zip(prepared.as_ref())
        .and_then(|(world, prepared)| {
            (super::owns_prepared_environment(
                world,
                prepared,
                &request,
                active.as_deref(),
                animation_sources.0.as_deref(),
                animation_sources.1.as_deref(),
            ) && ready
                .as_ref()
                .is_some_and(|ready| ready.0 == prepared.animations))
            .then_some((request.0.id(), world.world, world.generation()))
        });
    if live.owner != owner {
        // A session replacement supplies its own packets and clock. Fresh logical
        // generations must not inherit the previous world's retained draw.
        if owner.is_some() && !textures.effects_repaint {
            textures.effect_draws.clear();
            textures.effect_clock = Default::default();
        }
        let live = &mut *live;
        let released = live.slots.drain(..).chain(live.flat_slots.drain(..));
        for slot in released {
            commands.entity(slot.entity).despawn();
            meshes.remove(slot.mesh.id());
            materials.remove(slot.material.id());
        }
        live.owner = None;
        live.pending = None;
        live.pending_flats = None;
        live.flat_packets.clear();
        live.reported_flats.clear();
    }
    let (Some(owner), Some(world), Some(environment), Some(clipping)) = (
        owner,
        world,
        environments.get(&request.0),
        distance.effective(&fidelity),
    ) else {
        return;
    };
    if live.owner == Some(owner)
        || !textures.is_bound_to(request.0.id())
        || textures.effects_error.is_some()
    {
        return;
    }
    let Some(source) = &environment.effects else {
        return;
    };
    let result = (|| -> anyhow::Result<()> {
        source.validate()?;
        for (id, image) in &source.images {
            anyhow::ensure!(
                image.flags & EffectDraw::BASE != 0 && image.flags & !EffectDraw::SUPPORTED == 0,
                "effect texture {id}: drawing flags {:#x} unsupported",
                image.flags
            );
        }
        // Binding validates the source and preserves an already prepared logical pool.
        world.prepare_environment_effects(source)?;
        let fog = super::fog_extension(environment, &fidelity, clipping);
        if !source.disabled {
            for index in 0..source.capacity as usize {
                let placeholder = EffectDraw {
                    texture: Handle::default(),
                    frame: 0,
                    half_extents: Vec2::ZERO,
                    radius: 0.0,
                    brightness: 255,
                    alpha: 255,
                    flags: 1,
                    constant_rgb: None,
                };
                let mesh = meshes.add(geometry::mesh(&placeholder)?);
                let material =
                    materials.add(geometry::material(&placeholder, &fog, &Handle::default()));
                let entity = commands
                    .spawn((
                        Mesh3d(mesh.clone()),
                        MeshMaterial3d(material.clone()),
                        Transform::default(),
                        GlobalTransform::default(),
                        Visibility::Visible,
                        NoFrustumCulling,
                        EffectBillboard {
                            slot: index,
                            alpha: 255,
                            admitted: false,
                        },
                    ))
                    .id();
                live.slots.push(Slot {
                    entity,
                    mesh,
                    material,
                    shape: None,
                    position: Vec3::ZERO,
                });
            }
        }
        live.owner = Some(owner);
        live.repaint = true;
        Ok(())
    })();
    if let Err(error) = result {
        let message = format!("world {} effect presentation: {error:#}", owner.1);
        error!("{message}");
        textures.effects_error = Some(message);
    }
}

// The original builds effect packets before object updates and lifetime expiry.
// Independent ECS inputs keep scheduler admission and presentation time separate.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn capture(
    timing: (
        Res<Time<Real>>,
        Option<Res<cyrus_script::script::WorldClockSample>>,
        Option<Res<crate::presentation_clock::PresentationClock>>,
    ),
    state: Option<Res<State<AppState>>>,
    logbook: Option<Res<cyrus_script::logbook::LogbookScreen>>,
    request: Res<EnvironmentRequest>,
    console: Option<Res<cyrus_console::Console>>,
    cameras: Query<(), With<ViewCamera>>,
    mut actors: Option<ResMut<ScriptActors>>,
    mut textures: ResMut<TextureAnimations>,
    mut live: ResMut<LiveEffects>,
) {
    live.pending = None;
    let stopped = actors
        .as_ref()
        .is_some_and(|actors| actors.world_loop_outcome.is_some());
    let world = actors.as_mut().and_then(|actors| actors.current.as_mut());
    let Some(world) =
        world.filter(|world| live.owner == Some((request.0.id(), world.world, world.generation())))
    else {
        textures.effect_clock.pause();
        return;
    };
    if stopped
        || cameras.single().is_err()
        || console.is_some_and(|console| console.open)
        || !state.is_some_and(|state| *state.get() == AppState::InGame)
        || logbook.is_some_and(|screen| screen.suspended())
        || textures.effects_error.is_some()
    {
        textures.effect_clock.pause();
        return;
    }
    let (time, clock, presentation) = timing;
    let elapsed =
        crate::presentation_clock::PresentationClock::elapsed(presentation.as_deref(), &time);
    let Some(step) = clock
        .as_ref()
        .and_then(|sample| sample.presentation_step(world.generation()))
    else {
        textures.effect_clock.pause();
        return;
    };
    let ticks = step.nominal_ticks;
    match textures.effect_clock.advance(elapsed) {
        Ok(draws) => {
            let effects = world.prepare_environment_effect_draws(ticks, draws);
            if draws != 0 {
                live.pending = Some(
                    effects
                        .map(|(slot, effect)| (slot, effect.clone()))
                        .collect(),
                );
                match world.actor_flat_draws() {
                    Ok(flats) => live.pending_flats = Some(flats),
                    Err(error) => {
                        textures.effects_error = Some(format!(
                            "world {} actor flat submission: {error:#}",
                            world.world
                        ))
                    }
                }
            }
        }
        Err(error) => {
            textures.effects_error = Some(format!(
                "world {} effect submission: {error:#}",
                world.world
            ))
        }
    }
}

// Admission runs after ordinary image requests and retains each packet's selected handle.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw(
    mut commands: Commands,
    light_view: crate::lighting::runtime::LightView,
    timing: (
        Res<Time<Real>>,
        Option<Res<crate::presentation_clock::PresentationClock>>,
    ),
    state: Option<Res<State<AppState>>>,
    logbook: Option<Res<cyrus_script::logbook::LogbookScreen>>,
    request: Res<EnvironmentRequest>,
    environments: Res<Assets<Environment>>,
    fidelity: Res<Fidelity>,
    distance: Res<super::RenderDistance>,
    mut actors: Option<ResMut<ScriptActors>>,
    mut textures: ResMut<TextureAnimations>,
    mut live: ResMut<LiveEffects>,
    assets: (
        ResMut<Assets<Mesh>>,
        ResMut<Assets<SceneMaterial>>,
        ResMut<Assets<Image>>,
    ),
    mut camera: Query<
        (
            &GlobalTransform,
            &Projection,
            Option<&mut bevy::pbr::ScreenSpaceTransmission>,
        ),
        With<ViewCamera>,
    >,
    flats: Query<(), With<crate::flat::Flat>>,
) {
    let (time, presentation) = timing;
    let (mut meshes, mut materials, mut images) = assets;
    let world = actors.as_mut().and_then(|actors| actors.current.as_mut());
    let (
        Some(world),
        Some(owner),
        Ok((camera, projection, transmission)),
        Some(environment),
        Some(clipping),
    ) = (
        world,
        live.owner,
        camera.single_mut(),
        environments.get(&request.0),
        distance.effective(&fidelity),
    )
    else {
        textures.effect_clock.pause();
        return;
    };
    if owner != (request.0.id(), world.world, world.generation())
        || !state.is_some_and(|state| *state.get() == AppState::InGame)
        || logbook.is_some_and(|screen| screen.suspended())
        || textures.effects_error.is_some()
    {
        textures.effect_clock.pause();
        return;
    }
    let elapsed =
        crate::presentation_clock::PresentationClock::elapsed(presentation.as_deref(), &time);
    let result = (|| -> anyhow::Result<()> {
        let projection = projection.get_clip_from_view();
        let scale = Vec2::new(projection.x_axis.x, projection.y_axis.y);
        if let Some(effects) = live.pending.take() {
            let now = cyrus_script::clock::bios_tick(elapsed);
            let mut retained = Vec::new();
            for (index, effect) in effects {
                let position = exported_position(effect.position);
                let center = camera.affine().inverse().transform_point3(position) * 20.0;
                let view = EffectDrawView {
                    center: [center.x, center.y, -center.z],
                    projection_scale: scale,
                    clipping,
                };
                if let Some(packet) = textures.request_effect_draw(
                    request.0.id(),
                    effect.descriptor,
                    effect.frame,
                    &view,
                    now,
                )? {
                    retained.push(RetainedEffectDraw {
                        slot: index,
                        descriptor: effect.descriptor,
                        position: effect.position,
                        frame: packet.frame,
                    });
                }
            }
            textures.effect_draws = retained;
            live.repaint = true;
        }
        live.repaint |= std::mem::take(&mut textures.effects_repaint);
        if let Some(flats) = live.pending_flats.take() {
            let now = cyrus_script::clock::bios_tick(elapsed);
            let mut packets = Vec::new();
            for flat in flats {
                let texture = flat.descriptor as u16;
                if !textures.effect_image_prepared(texture) {
                    if live.reported_flats.insert(texture) {
                        error!(
                            "world {}: actor flat texture {texture:#06x} has no prepared image; its flats are not drawn (re-export the world)",
                            owner.1
                        );
                    }
                    continue;
                }
                let position = exported_position(flat.position);
                let center = camera.affine().inverse().transform_point3(position) * 20.0;
                let view = EffectDrawView {
                    center: [center.x, center.y, -center.z],
                    projection_scale: scale,
                    clipping,
                };
                let explicit = if flat.descriptor & EnvironmentalEffect::ALTERNATE_DRAW != 0 {
                    Some(usize::try_from(flat.frame).map_err(|_| {
                        anyhow::anyhow!(
                            "actor flat texture {texture}: negative frame {}",
                            flat.frame
                        )
                    })?)
                } else {
                    None
                };
                if let Some(packet) = textures.request_actor_flat_draw(
                    request.0.id(),
                    texture,
                    explicit,
                    &view,
                    now,
                )? {
                    packets.push((position, packet));
                }
            }
            live.flat_packets = packets;
            live.repaint = true;
        }
        let lights = live.lights.update_for_map_target(
            request.0.id(),
            &world.object_lights(),
            light_view.position(
                camera.translation(),
                world.camera().map(|camera| camera.current),
            ),
            &mut images,
        );
        if !live.repaint {
            for slot in live.slots.iter().chain(&live.flat_slots) {
                let transform =
                    Transform::from_translation(slot.position).with_rotation(camera.rotation());
                commands
                    .entity(slot.entity)
                    .insert((transform, GlobalTransform::from(transform)));
            }
            if let Some(mut transmission) = transmission {
                transmission.steps =
                    (flats.iter().len() + textures.effect_draws.len() + live.flat_packets.len())
                        .max(1);
            }
            return Ok(());
        }
        for (index, slot) in live.slots.iter().chain(&live.flat_slots).enumerate() {
            commands.entity(slot.entity).insert(EffectBillboard {
                slot: index,
                alpha: 255,
                admitted: false,
            });
        }
        let fog = super::fog_extension(environment, &fidelity, clipping);
        let mut admitted = 0;
        for retained in &textures.effect_draws {
            let index = retained.slot;
            let position = exported_position(retained.position);
            let packet = textures.retained_effect_draw(retained.descriptor, retained.frame)?;
            let slot = live
                .slots
                .get_mut(index)
                .ok_or_else(|| anyhow::anyhow!("effect slot {index}: presentation slot absent"))?;
            let shape = (packet.half_extents, packet.brightness, packet.flags);
            if slot.shape != Some(shape) {
                meshes.insert(slot.mesh.id(), geometry::mesh(&packet)?)?;
                slot.shape = Some(shape);
            }
            replace_material(
                &mut materials,
                slot.material.id(),
                geometry::material(&packet, &fog, &lights),
            )?;
            slot.position = position;
            let transform = Transform::from_translation(position).with_rotation(camera.rotation());
            commands.entity(slot.entity).insert((
                transform,
                GlobalTransform::from(transform),
                EffectBillboard {
                    slot: index,
                    alpha: packet.alpha,
                    admitted: true,
                },
            ));
            admitted += 1;
        }
        let pool = live.slots.len();
        let packets = std::mem::take(&mut live.flat_packets);
        while live.flat_slots.len() < packets.len() {
            let placeholder = EffectDraw {
                texture: Handle::default(),
                frame: 0,
                half_extents: Vec2::ZERO,
                radius: 0.0,
                brightness: 255,
                alpha: 255,
                flags: 1,
                constant_rgb: None,
            };
            let mesh = meshes.add(geometry::mesh(&placeholder)?);
            let material =
                materials.add(geometry::material(&placeholder, &fog, &Handle::default()));
            let entity = commands
                .spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::default(),
                    GlobalTransform::default(),
                    Visibility::Visible,
                    NoFrustumCulling,
                    EffectBillboard {
                        slot: pool + live.flat_slots.len(),
                        alpha: 255,
                        admitted: false,
                    },
                ))
                .id();
            live.flat_slots.push(Slot {
                entity,
                mesh,
                material,
                shape: None,
                position: Vec3::ZERO,
            });
        }
        for (index, (position, packet)) in packets.iter().enumerate() {
            let slot = &mut live.flat_slots[index];
            let shape = (packet.half_extents, packet.brightness, packet.flags);
            if slot.shape != Some(shape) {
                meshes.insert(slot.mesh.id(), geometry::mesh(packet)?)?;
                slot.shape = Some(shape);
            }
            replace_material(
                &mut materials,
                slot.material.id(),
                geometry::material(packet, &fog, &lights),
            )?;
            slot.position = *position;
            let transform = Transform::from_translation(*position).with_rotation(camera.rotation());
            commands.entity(slot.entity).insert((
                transform,
                GlobalTransform::from(transform),
                EffectBillboard {
                    slot: pool + index,
                    alpha: packet.alpha,
                    admitted: true,
                },
            ));
        }
        live.flat_packets = packets;
        if let Some(mut transmission) = transmission {
            transmission.steps = (flats.iter().len() + admitted + live.flat_packets.len()).max(1);
        }
        live.repaint = false;
        Ok(())
    })();
    if let Err(error) = result {
        let message = format!("world {} effect draw: {error:#}", owner.1);
        error!("{message}");
        textures.effects_error = Some(message);
    }
}

fn exported_position([x, y, z]: [i32; 3]) -> Vec3 {
    Vec3::new(
        -(x as f32) / 20.0,
        -(y as f32) / 20.0,
        -((16_777_215.0 - f64::from(z) * 256.0) as f32) * (1.0 / 5120.0),
    )
}

/// Replaces an effect slot's material only when it differs. A replaced material is prepared again
/// before its next draw, so rewriting an unchanged one every frame costs work and can drop the draw.
fn replace_material(
    materials: &mut Assets<SceneMaterial>,
    id: AssetId<SceneMaterial>,
    next: SceneMaterial,
) -> anyhow::Result<()> {
    if materials.get(id).is_some_and(|current| {
        current.extension == next.extension
            && current.base.base_color_texture == next.base.base_color_texture
    }) {
        return Ok(());
    }
    materials.insert(id, next)?;
    Ok(())
}

#[cfg(test)]
mod tests;
