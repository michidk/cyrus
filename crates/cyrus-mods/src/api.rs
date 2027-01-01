//! Host components behind `wit/cyrus.wit`, exchanged with the engine once per frame.
//!
//! They live on one host entity and are copied to and from the engine's hook resources once per frame in `PreUpdate`,
//! so a mod's answer takes effect one frame after it was written.
//!
//! wasvy passes a component to its methods with the mutability of the mod's query
//! and panics on a mismatch, so `Camera`, `Movement`, `Memory`, `Effects`, `Natives`, `Collision`, `Player` and `Hud` (queried `Mut`) take
//! `&mut self` throughout and `Input`, `Settings`, `Environment` and `Actors` (queried `Ref`) take `&self`. Method names
//! are single words: wasvy looks them up by their WIT name, which uses dashes.
use crate::settings::{ModSettings, Value};
use bevy::ecs::system::SystemParam;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use cyrus_render::camera::{CameraTakeover, ViewCamera};
use cyrus_render::hooks::{EffectSlots, WorldFacts};
use cyrus_script::player::input::{
    CameraOrbit, CollisionProbes, Gait, Inputs, LocomotionClaim, LocomotionClaimed, ModernLook,
    MovementWish, PlayAnimation, PlayerInput, PlayerRequests, PlayerTuning, Probe, Wish,
};
use cyrus_script::script::{CameraFrameState, ScriptActors};
use cyrus_soup::{AnimationGroup, Native};
use std::collections::{BTreeSet, HashMap};
use wasvy::prelude::*;

/// Actual health loss published once per frame to every mod.
#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Damage {
    events: Vec<DamageHit>,
}

#[derive(Reflect)]
struct DamageHit {
    id: Vec<u64>,
    actor_index: usize,
    actor_generation: u64,
    actor: String,
    loss: u32,
    position: Vec<f32>,
    source: Vec<f32>,
}

#[wasvy::methods]
impl Damage {
    pub fn id(&self, index: u32) -> Vec<u64> {
        self.events
            .get(index as usize)
            .map(|e| e.id.clone())
            .unwrap_or_default()
    }
    pub fn count(&self) -> u32 {
        self.events.len() as u32
    }
    pub fn actor(&self, index: u32) -> String {
        self.events
            .get(index as usize)
            .map(|e| e.actor.clone())
            .unwrap_or_default()
    }
    pub fn loss(&self, index: u32) -> u32 {
        self.events.get(index as usize).map_or(0, |e| e.loss)
    }
    pub fn position(&self, index: u32) -> Vec<f32> {
        self.events
            .get(index as usize)
            .map(|e| e.position.clone())
            .unwrap_or_default()
    }
    pub fn source(&self, index: u32) -> Vec<f32> {
        self.events
            .get(index as usize)
            .map(|event| event.source.clone())
            .unwrap_or_default()
    }
}

/// Facts about the loaded world and the presentation, published each frame
/// ([`cyrus_render::hooks::WorldFacts`]).
#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Environment {
    seconds: f32,
    generation: u64,
    index: Vec<u32>,
    modern_lighting: bool,
    water: Vec<f32>,
}

#[wasvy::methods]
impl Environment {
    pub fn seconds(&self) -> f32 {
        self.seconds
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn index(&self) -> Vec<u32> {
        self.index.clone()
    }
    pub fn lighting(&self) -> String {
        if self.modern_lighting {
            "modern"
        } else {
            "faithful"
        }
        .to_owned()
    }
    pub fn water(&self) -> Vec<f32> {
        self.water.clone()
    }
}

/// The actors of the loaded world as an observer sees them, in actor order, refreshed each frame.
#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Actors {
    ids: Vec<u64>,
    players: Vec<bool>,
    names: Vec<String>,
    /// Position in map units, x, y, z; empty before the actor has one.
    positions: Vec<Vec<f32>>,
    health: Vec<u8>,
    hidden: Vec<bool>,
    /// The world generation `names` was read for.
    generation: u64,
}

#[wasvy::methods]
impl Actors {
    /// Aligned pages of at most 128 entries: identity, names, and seven-value observations.
    pub fn ids(&self, offset: u32, limit: u32) -> Vec<u64> {
        if limit > 128 {
            return vec![];
        }
        self.names
            .iter()
            .enumerate()
            .skip(offset as usize)
            .take(limit as usize)
            .map(|(i, _)| self.ids.get(i).copied().unwrap_or(0))
            .collect()
    }
    pub fn names(&self, offset: u32, limit: u32) -> Vec<String> {
        if limit > 128 {
            return vec![];
        }
        self.names
            .iter()
            .skip(offset as usize)
            .take(limit as usize)
            .cloned()
            .collect()
    }
    pub fn page(&self, offset: u32, limit: u32) -> Vec<f32> {
        if limit > 128 {
            return vec![];
        }
        self.names
            .iter()
            .enumerate()
            .skip(offset as usize)
            .take(limit as usize)
            .flat_map(|(i, _)| {
                let p = self.positions.get(i).filter(|p| p.len() == 3);
                let xyz = p.map(|p| [p[0], p[1], p[2]]).unwrap_or_default();
                [
                    f32::from(p.is_some()),
                    xyz[0],
                    xyz[1],
                    xyz[2],
                    f32::from(self.health.get(i).copied().unwrap_or(0)),
                    f32::from(self.hidden.get(i).copied().unwrap_or(false)),
                    f32::from(self.players.get(i).copied().unwrap_or(false)),
                ]
            })
            .collect()
    }
    pub fn count(&self) -> u32 {
        self.names.len() as u32
    }
    pub fn name(&self, index: u32) -> String {
        self.names.get(index as usize).cloned().unwrap_or_default()
    }
    pub fn position(&self, index: u32) -> Vec<f32> {
        self.positions
            .get(index as usize)
            .cloned()
            .unwrap_or_default()
    }
    pub fn health(&self, index: u32) -> u32 {
        self.health
            .get(index as usize)
            .copied()
            .map_or(0, u32::from)
    }
    pub fn hidden(&self, index: u32) -> bool {
        self.hidden.get(index as usize).copied().unwrap_or(false)
    }
}

#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Camera {
    pose: Vec<f32>,
    takeover: Option<Vec<f32>>,
    orbit: bool,
    turn: f32,
    manual: bool,
}

#[wasvy::methods]
impl Camera {
    pub fn pose(&mut self) -> Vec<f32> {
        self.pose.clone()
    }
    pub fn drive(&mut self, pose: Vec<f32>) -> bool {
        if camera_transform(&pose).is_none() {
            return false;
        }
        self.takeover = Some(pose);
        true
    }
    pub fn orbit(&mut self) {
        self.orbit = true;
    }
    pub fn turn(&mut self, amount: f32) {
        if amount.is_finite() {
            self.turn += amount;
        }
    }
    pub fn manual(&mut self) -> bool {
        self.manual
    }
}

#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Movement {
    wish: Option<(f32, f32, bool, bool)>,
    play: Option<(u32, bool)>,
    face: Option<u32>,
    tempo: Option<f32>,
    claim: Option<(u32, u32, f32, bool, bool)>,
    tuning: Option<(f32, f32)>,
}

#[wasvy::methods]
impl Movement {
    pub fn steer(&mut self, x: f32, y: f32, jump: bool, wasd: bool) {
        self.wish = Some((x, y, jump, wasd));
    }
    pub fn play(&mut self, group: u32, interrupt: bool) {
        self.play = Some((group, interrupt));
    }
    pub fn face(&mut self, heading: u32) {
        self.face = Some(heading);
    }
    pub fn tempo(&mut self, scale: f32) {
        self.tempo = Some(scale);
    }
    pub fn claim(&mut self, heading: u32, travel: u32, speed: f32, run: bool, jump: bool) {
        self.claim = Some((heading, travel, speed, run, jump));
    }
    pub fn tune(&mut self, jump_height: f32, jump_speed: f32) {
        self.tuning = Some((jump_height, jump_speed));
    }
}

/// Script natives a mod watches and the calls made to them.
#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Natives {
    watched: Vec<String>,
    /// Calls to the natives watched last frame, one `function|actor|a,b,c` string per call.
    calls: Vec<String>,
}

#[wasvy::methods]
impl Natives {
    pub fn watch(&mut self, function: String) {
        self.watched.push(function);
    }
    pub fn count(&mut self) -> u32 {
        self.calls.len() as u32
    }
    pub fn function(&mut self, index: u32) -> String {
        self.field(index, 0)
    }
    pub fn actor(&mut self, index: u32) -> String {
        self.field(index, 1)
    }
    pub fn arguments(&mut self, index: u32) -> Vec<i32> {
        self.field(index, 2)
            .split(',')
            .filter_map(|value| value.parse().ok())
            .collect()
    }
}

impl Natives {
    fn field(&self, index: u32, part: usize) -> String {
        self.calls
            .get(index as usize)
            .and_then(|call| call.splitn(3, '|').nth(part))
            .unwrap_or_default()
            .to_owned()
    }
}

/// Collision probes: queued by the mod, answered by the engine while it claims locomotion.
#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Collision {
    /// Six values per queued probe: start then end.
    queued: Vec<f32>,
    /// One entry per probe of the last answered batch: six values, or none for a miss.
    hits: Vec<Vec<f32>>,
}

#[wasvy::methods]
impl Collision {
    pub fn cast(&mut self, sx: f32, sy: f32, sz: f32, ex: f32, ey: f32, ez: f32) {
        self.queued.extend([sx, sy, sz, ex, ey, ez]);
    }
    pub fn hit(&mut self, index: u32) -> Vec<f32> {
        self.hits.get(index as usize).cloned().unwrap_or_default()
    }
}

/// The selected player as the last update left it.
#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Player {
    position: Vec<f32>,
    heading: u32,
    view: u32,
    airborne: bool,
    walk_speed: f32,
    run_speed: f32,
    armed: bool,
    /// Current, pending and idle animation group; each empty when absent.
    animation: Vec<u32>,
    pending: Vec<u32>,
    idle: Vec<u32>,
    /// A requested placement: map position, then heading.
    placement: Option<([f32; 3], u32)>,
}

#[wasvy::methods]
impl Player {
    pub fn animation(&mut self) -> Vec<u32> {
        self.animation.clone()
    }
    pub fn pending(&mut self) -> Vec<u32> {
        self.pending.clone()
    }
    pub fn idle(&mut self) -> Vec<u32> {
        self.idle.clone()
    }
    pub fn armed(&mut self) -> bool {
        self.armed
    }
    pub fn position(&mut self) -> Vec<f32> {
        self.position.clone()
    }
    pub fn heading(&mut self) -> u32 {
        self.heading
    }
    pub fn view(&mut self) -> u32 {
        self.view
    }
    pub fn airborne(&mut self) -> bool {
        self.airborne
    }
    pub fn speed(&mut self, run: bool) -> f32 {
        if run { self.run_speed } else { self.walk_speed }
    }
    pub fn place(&mut self, x: f32, y: f32, z: f32, heading: u32) {
        if [x, y, z].iter().all(|value| value.is_finite()) {
            self.placement = Some(([x, y, z], heading));
        }
    }
}

/// Setting values of every mod, keyed `mod id/setting key`.
#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Settings {
    flags: HashMap<String, bool>,
    numbers: HashMap<String, f32>,
    choices: HashMap<String, String>,
}

#[wasvy::methods]
impl Settings {
    pub fn flag(&self, id: String, key: String) -> bool {
        self.flags
            .get(&format!("{id}/{key}"))
            .copied()
            .unwrap_or_default()
    }
    pub fn number(&self, id: String, key: String) -> f32 {
        self.numbers
            .get(&format!("{id}/{key}"))
            .copied()
            .unwrap_or_default()
    }
    pub fn choice(&self, id: String, key: String) -> String {
        self.choices
            .get(&format!("{id}/{key}"))
            .cloned()
            .unwrap_or_default()
    }
}

pub use crate::state::Memory;

/// Effect slots mods filled this frame; the engine takes them every frame (see [`EffectSlots`]).
#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Effects {
    slots: HashMap<String, Vec<f32>>,
}

#[wasvy::methods]
impl Effects {
    pub fn set(&mut self, slot: String, params: Vec<f32>) {
        self.slots.insert(slot, params);
    }
}

/// Text lines mods wrote this frame; drawn over the game and then cleared.
#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Hud {
    lines: Vec<String>,
}

#[wasvy::methods]
impl Hud {
    pub fn show(&mut self, line: String) {
        self.lines.push(line);
    }
}

impl Hud {
    /// The lines written since the last call, oldest first.
    pub(crate) fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.lines)
    }
}

#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Input {
    held: Vec<String>,
    pressed: Vec<String>,
    just_pressed: Vec<String>,
    mouse_delta: Vec<f32>,
    delta_seconds: f32,
}
#[cfg(test)]
impl Input {
    pub(crate) fn set_test_delta(&mut self, seconds: f32) {
        self.delta_seconds = seconds;
    }
}

#[wasvy::methods]
impl Input {
    pub fn held(&self, action: String) -> bool {
        self.held.contains(&action)
    }
    pub fn pressed(&self, key: String) -> bool {
        self.pressed.contains(&key)
    }
    pub fn tapped(&self, key: String) -> bool {
        self.just_pressed.contains(&key)
    }
    pub fn mouse(&self) -> Vec<f32> {
        self.mouse_delta.clone()
    }
    pub fn delta(&self) -> f32 {
        self.delta_seconds
    }
}

pub(crate) fn spawn_host(mut commands: Commands) {
    commands
        .spawn((
            Name::new("cyrus mod API"),
            Environment::default(),
            Actors::default(),
            crate::gameplay::Saves::default(),
            Camera::default(),
            Movement::default(),
            Settings::default(),
            Player::default(),
            Collision::default(),
            Natives::default(),
            Memory::default(),
            Effects::default(),
            Hud::default(),
            Input::default(),
            (
                Damage::default(),
                crate::particles::Particles::default(),
                crate::terrain::Terrain::default(),
                crate::geometry::Geometry::default(),
            ),
        ))
        .insert((
            crate::lifecycle::Lifecycle::default(),
            crate::physics::Physics::default(),
            crate::scenery::Scenery::default(),
        ));
}

/// Every component of the host entity.
type Host = (
    &'static mut Environment,
    &'static mut Actors,
    &'static mut Camera,
    &'static mut Movement,
    &'static mut Settings,
    &'static mut Player,
    &'static mut Collision,
    &'static mut Natives,
    &'static mut Effects,
    &'static mut Input,
    &'static mut Damage,
);
/// Engine-side resources the mod answers are handed to.
#[derive(SystemParam)]
pub(crate) struct Outputs<'w> {
    probes: ResMut<'w, CollisionProbes>,
    claimed: ResMut<'w, LocomotionClaimed>,
    movement: ResMut<'w, MovementWish>,
    takeover: ResMut<'w, CameraTakeover>,
    requests: ResMut<'w, PlayerRequests>,
    orbit: ResMut<'w, CameraOrbit>,
}

/// Engine state published to mods each frame.
#[derive(SystemParam)]
pub(crate) struct Sources<'w, 's> {
    actors: Option<ResMut<'w, ScriptActors>>,
    camera_frame: Option<Res<'w, CameraFrameState>>,
    values: Res<'w, ModSettings>,
    facts: Res<'w, WorldFacts>,
    look: Option<Res<'w, ModernLook>>,
    console: Option<Res<'w, cyrus_console::Console>>,
    logbook: Option<Res<'w, cyrus_script::logbook::LogbookScreen>>,
    view: Query<'w, 's, &'static Transform, With<ViewCamera>>,
    keys: Res<'w, ButtonInput<KeyCode>>,
    bindings: Inputs<'w>,
    mouse: Res<'w, AccumulatedMouseMotion>,
    time: Res<'w, Time>,
}

/// Hands last frame's mod answers to the engine and publishes this frame's state.
pub(crate) fn exchange(
    mut host: Query<Host>,
    mut slots: ResMut<EffectSlots>,
    mut out: Outputs,
    mut src: Sources,
) {
    let Ok((
        mut environment,
        mut actors,
        mut camera,
        mut steering,
        mut settings,
        mut player,
        mut collision,
        mut natives,
        mut effects,
        mut input,
        mut damage,
    )) = host.single_mut()
    else {
        return;
    };
    if src.values.is_changed() {
        publish_settings(&mut settings, &src.values);
    }
    publish_environment(&mut environment, &src.facts, src.actors.as_deref());
    publish_actors(&mut actors, src.actors.as_deref());
    // Effect slots last only for the frame after they were written.
    slots.0 = take_effect_slots(&mut effects);

    out.takeover.0 = camera
        .takeover
        .take()
        .and_then(|pose| camera_transform(&pose));
    out.movement.0 = steering.wish.take().map(|(x, y, jump, wasd)| {
        let direction = Vec2::new(x, y);
        Wish {
            // A mod's NaN or infinity must not become a heading.
            direction: if direction.is_finite() {
                direction.clamp_length_max(1.0)
            } else {
                Vec2::ZERO
            },
            jump,
            wasd,
        }
    });
    out.orbit.enabled = std::mem::take(&mut camera.orbit);
    out.orbit.turn = std::mem::take(&mut camera.turn);
    camera.manual =
        src.mouse.delta != Vec2::ZERO || src.look.as_deref().is_some_and(|look| look.manual);
    *out.requests = take_player_requests(&mut steering);
    out.claimed.0 = take_claim(&mut steering);
    exchange_collision(&mut out.probes, &mut collision);
    natives.calls = exchange_natives(&mut natives, src.actors.as_deref_mut());
    damage.events = src
        .actors
        .as_deref_mut()
        .and_then(|actors| actors.current.as_mut())
        .map(|world| world.take_damage_events())
        .unwrap_or_default()
        .into_iter()
        .map(|event| DamageHit {
            id: vec![],
            actor_index: event.actor.index,
            actor_generation: event.actor.generation,
            actor: event.name,
            loss: u32::from(event.loss),
            position: event.position.map(Vec::from).unwrap_or_default(),
            source: event.source_position.map(Vec::from).unwrap_or_default(),
        })
        .collect();
    if let Err(error) = apply_player_placement(&mut player, src.actors.as_deref_mut()) {
        warn!("mod player placement: {error:#}");
    }
    publish_player(&mut player, src.actors.as_deref());
    camera.pose = src.view.single().map_or_else(
        |_| Vec::new(),
        |t| {
            t.translation
                .to_array()
                .into_iter()
                .chain(t.rotation.to_array())
                .collect()
        },
    );
    // The same heading the game derives for camera-relative movement: the view yaw, mirrored.
    player.view = src
        .camera_frame
        .as_deref()
        .and_then(|frame| frame.published.as_ref())
        .map_or(player.heading, |camera| {
            u32::from(camera.view_angles[1].wrapping_neg() & 2047)
        });

    // Keys typed into the console or read in the logbook are not the mods'.
    let typing = src.console.as_deref().is_some_and(|console| console.open)
        || src
            .logbook
            .as_deref()
            .is_some_and(|screen| screen.suspended());
    if typing {
        input.held.clear();
        input.pressed.clear();
        input.just_pressed.clear();
        input.mouse_delta = vec![0.0, 0.0];
    } else {
        input.held = held_actions(
            &src.bindings
                .bindings()
                .sample_devices(src.bindings.devices()),
        );
        input.pressed = src
            .keys
            .get_pressed()
            .map(|key| format!("{key:?}"))
            .collect();
        input.just_pressed = src
            .keys
            .get_just_pressed()
            .map(|key| format!("{key:?}"))
            .collect();
        input.mouse_delta = src.mouse.delta.to_array().to_vec();
    }
    input.delta_seconds = src.time.delta_secs();
}

/// Rebuilds the settings a mod reads from the configured values, keyed `mod/key`.
fn publish_settings(settings: &mut Settings, values: &ModSettings) {
    *settings = Settings::default();
    for (id, entries) in &values.values {
        for (key, value) in entries {
            let name = format!("{id}/{key}");
            match value {
                Value::Bool(value) => {
                    settings.flags.insert(name, *value);
                }
                Value::Number(value) => {
                    settings.numbers.insert(name, *value);
                }
                Value::Choice(value) => {
                    settings.choices.insert(name, value.clone());
                }
            }
        }
    }
}

/// Publishes the clock, the Lighting mode, the water and which world is loaded. The generation
/// changes whenever a world is prepared again, so a mod notices a load by comparing it with the
/// one it saw last.
fn publish_environment(
    environment: &mut Environment,
    facts: &WorldFacts,
    actors: Option<&ScriptActors>,
) {
    environment.seconds = facts.seconds;
    environment.modern_lighting = facts.modern_lighting;
    environment.water = facts
        .water
        .map(|water| vec![water.amplitude, water.speed, water.frequency, water.cell])
        .unwrap_or_default();
    let current = actors.and_then(|actors| actors.current.as_ref());
    environment.index = current.map(|script| script.world).into_iter().collect();
    // A fresh script world is prepared per load, with its own generation; fold it into a counter
    // that only moves forward and is never zero while a world is loaded.
    environment.generation = current.map_or(0, |script| script.generation());
}

/// Refreshes the observer view of the world's actors: names only when the world changed, the rest
/// every frame.
fn publish_actors(view: &mut Actors, actors: Option<&ScriptActors>) {
    let Some(current) = actors.and_then(|actors| actors.current.as_ref()) else {
        *view = Actors::default();
        return;
    };
    if view.generation != current.generation() || view.names.is_empty() {
        view.generation = current.generation();
        view.names = current
            .actor_facts()
            .map(|fact| fact.name.to_owned())
            .collect();
    }
    view.positions.clear();
    view.health.clear();
    view.hidden.clear();
    for fact in current.actor_facts() {
        view.positions.push(
            fact.position
                .map(|q8| q8.map(|axis| axis as f32 / 256.0).to_vec())
                .unwrap_or_default(),
        );
        view.health.push(fact.health);
        view.hidden.push(fact.hidden);
    }
}

/// Attach the lifecycle publication's opaque tokens to every observer of the same logical actor.
pub(crate) fn publish_identities(
    mut host: Query<(&crate::lifecycle::Lifecycle, &mut Actors, &mut Damage)>,
) {
    let Ok((lifecycle, mut actors, mut damage)) = host.single_mut() else {
        return;
    };
    actors.ids = (0..actors.names.len())
        .map(|index| {
            lifecycle
                .token_for(cyrus_script::script::ScriptActorId {
                    generation: actors.generation,
                    index,
                })
                .unwrap_or(0)
        })
        .collect();
    actors.players = actors.ids.iter().map(|&id| lifecycle.player(id)).collect();
    for event in &mut damage.events {
        event.id = lifecycle
            .token_for(cyrus_script::script::ScriptActorId {
                generation: event.actor_generation,
                index: event.actor_index,
            })
            .into_iter()
            .collect();
    }
}

/// The four-value parameter blocks mods wrote into effect slots; any other length is dropped
/// with a warning.
fn take_effect_slots(effects: &mut Effects) -> HashMap<String, [f32; 4]> {
    std::mem::take(&mut effects.slots)
        .into_iter()
        .filter_map(
            |(key, values)| match <[f32; 4]>::try_from(values.as_slice()) {
                Ok(values) => Some((key, values)),
                Err(_) => {
                    warn_once!(
                        "mods: effects: slot {key} needs 4 values, got {}",
                        values.len()
                    );
                    None
                }
            },
        )
        .collect()
}

/// The animation, heading and tempo requests a mod queued this frame.
fn take_player_requests(steering: &mut Movement) -> PlayerRequests {
    PlayerRequests {
        animation: steering.play.take().and_then(|(group, interrupt)| {
            let group = u16::try_from(group).ok();
            if group.is_none() {
                warn_once!("mods: play: animation group out of range");
            }
            group.map(|group| PlayAnimation {
                group: AnimationGroup::from_index(group),
                interrupt,
            })
        }),
        heading: steering.face.take().map(|heading| (heading & 2047) as u16),
        tempo: steering.tempo.take(),
    }
}

/// The locomotion claim a mod made this frame, with its jump tuning.
fn take_claim(steering: &mut Movement) -> Option<LocomotionClaim> {
    let tuning = steering
        .tuning
        .take()
        .map_or_else(Default::default, |(height, speed)| PlayerTuning {
            // A mod's NaN or infinity must not become a jump.
            jump_height: if height.is_finite() {
                height.max(0.0)
            } else {
                1.0
            },
            jump_speed: if speed.is_finite() {
                speed.max(0.0)
            } else {
                1.0
            },
        });
    steering
        .claim
        .take()
        .map(|(heading, travel, speed, run, jump)| LocomotionClaim {
            heading: (heading & 2047) as u16,
            travel: (travel & 2047) as u16,
            speed,
            gait: if run { Gait::Run } else { Gait::Walk },
            jump,
            tuning,
        })
}

/// Queues the segment probes mods asked for and hands back last frame's answers.
fn exchange_collision(probes: &mut CollisionProbes, collision: &mut Collision) {
    probes.requests = std::mem::take(&mut collision.queued)
        .as_chunks::<6>()
        .0
        .iter()
        .map(|&[sx, sy, sz, ex, ey, ez]| Probe {
            start: [sx, sy, sz],
            end: [ex, ey, ez],
        })
        .collect();
    if let Some(answers) = probes.take_answers() {
        collision.hits = answers
            .into_iter()
            .map(|hit| hit.map_or_else(Vec::new, |hit| [hit.point, hit.normal].concat()))
            .collect();
    }
}

/// Watches the natives mods named this frame and returns the calls made to last frame's.
fn exchange_natives(natives: &mut Natives, actors: Option<&mut ScriptActors>) -> Vec<String> {
    let watched = std::mem::take(&mut natives.watched);
    let known: BTreeSet<Native> = watched
        .iter()
        .filter_map(|name| {
            let native = Native::from_name(name);
            if native.is_none() {
                warn_once!("mods: watch: no script native named {name}");
            }
            native
        })
        .collect();
    actors
        .and_then(|actors| actors.current.as_mut())
        .map(|world| {
            let calls = world.take_native_calls();
            world.watch_natives(known);
            calls
        })
        .unwrap_or_default()
        .into_iter()
        .map(|call| {
            let integers: Vec<String> = call.integers.iter().map(i32::to_string).collect();
            format!("{}|{}|{}", call.function, call.actor, integers.join(","))
        })
        .collect()
}

/// Consume the guest request once, using the controller's ordinary placement and ground settle.
fn apply_player_placement(
    player: &mut Player,
    actors: Option<&mut ScriptActors>,
) -> anyhow::Result<()> {
    if let Some((position, heading)) = player.placement.take()
        && let Some(world) = actors.and_then(|actors| actors.current.as_mut())
    {
        world.place_selected_player(
            position.map(|value| (value * 256.0) as i32),
            (heading & 2047) as u16,
        )?;
    }
    Ok(())
}

/// Publishes the player's locomotion state, or the empty default outside a script world.
fn publish_player(player: &mut Player, actors: Option<&ScriptActors>) {
    let Some(status) = actors.and_then(|actors| actors.current.as_ref()?.locomotion_status())
    else {
        *player = Player::default();
        return;
    };
    player.position = status.position.map(|q8| q8 as f32 / 256.0).to_vec();
    player.heading = u32::from(status.heading);
    player.airborne = status.airborne;
    player.armed = status.armed;
    let group = |group: Option<cyrus_soup::AnimationGroup>| {
        group
            .map(|group| u32::from(group.index()))
            .into_iter()
            .collect()
    };
    player.animation = group(status.animation);
    player.pending = group(status.pending_animation);
    player.idle = group(status.idle_animation);
    (player.walk_speed, player.run_speed) = if status.armed {
        (
            f32::from(status.fight_walk_speed),
            f32::from(status.fight_run_speed),
        )
    } else {
        (f32::from(status.walk_speed), f32::from(status.run_speed))
    };
}

/// Validate before normalization; scaling first also handles finite extreme magnitudes.
fn camera_transform(values: &[f32]) -> Option<Transform> {
    let &[x, y, z, qx, qy, qz, qw] = values else {
        return None;
    };
    if !values.iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(Transform::from_xyz(x, y, z).with_rotation(normalized_rotation([qx, qy, qz, qw])?))
}

pub(crate) fn normalized_rotation(values: [f32; 4]) -> Option<Quat> {
    if !values.iter().all(|v| v.is_finite()) {
        return None;
    }
    let scale = values.into_iter().map(f32::abs).fold(0., f32::max);
    if scale == 0. {
        return None;
    }
    let [x, y, z, w] = values.map(|v| v / scale);
    Some(Quat::from_xyzw(x, y, z, w).normalize())
}

/// The movement actions held under the installed key bindings, by the names `input.held` takes.
fn held_actions(input: &PlayerInput) -> Vec<String> {
    [
        ("forward", input.forward),
        ("back", input.backward),
        ("left", input.left),
        ("right", input.right),
        ("walk", input.walk),
        ("jump", input.jump),
    ]
    .into_iter()
    .filter(|(_, held)| *held)
    .map(|(name, _)| name.to_owned())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_calls_read_back_by_field_and_out_of_range_is_empty() {
        let mut natives = Natives {
            calls: vec![
                "Jump|LOGIC|".to_owned(),
                "SetAttribute|CYRUS|3,-7".to_owned(),
            ],
            ..default()
        };
        assert_eq!(natives.count(), 2);
        assert_eq!(natives.function(1), "SetAttribute");
        assert_eq!(natives.actor(1), "CYRUS");
        assert_eq!(natives.arguments(1), [3, -7]);
        assert!(natives.arguments(0).is_empty());
        assert_eq!(natives.function(9), "");
    }

    #[test]
    fn held_actions_name_the_bound_actions_that_are_down() {
        let input = PlayerInput {
            forward: true,
            walk: true,
            ..default()
        };
        assert_eq!(held_actions(&input), ["forward", "walk"]);
        assert!(held_actions(&PlayerInput::default()).is_empty());
    }

    #[test]
    fn actors_answer_neutral_values_outside_the_range() {
        let actors = Actors {
            names: vec!["SERPENT".into()],
            positions: vec![vec![1.0, 2.0, 3.0]],
            health: vec![20],
            hidden: vec![true],
            generation: 1,
            ..default()
        };
        assert_eq!(actors.count(), 1);
        assert_eq!(actors.name(0), "SERPENT");
        assert_eq!(actors.position(0), [1.0, 2.0, 3.0]);
        assert_eq!(actors.health(0), 20);
        assert!(actors.hidden(0));
        assert_eq!(actors.name(9), "");
        assert!(actors.position(9).is_empty());
        assert_eq!(actors.health(9), 0);
        assert!(!actors.hidden(9));
    }

    #[test]
    fn the_environment_reports_what_the_presentation_published() {
        let facts = WorldFacts {
            seconds: 12.5,
            modern_lighting: true,
            water: Some(cyrus_render::hooks::WaterFacts {
                amplitude: 24.0,
                speed: 512.0,
                frequency: 3.0,
                cell: 6.4,
            }),
        };
        let mut environment = Environment::default();
        publish_environment(&mut environment, &facts, None);
        assert_eq!(environment.seconds(), 12.5);
        assert_eq!(environment.lighting(), "modern");
        assert_eq!(environment.water(), [24.0, 512.0, 3.0, 6.4]);
        // No script world is loaded: no generation, no world index.
        assert_eq!(environment.generation(), 0);
        assert!(environment.index().is_empty());
        publish_environment(&mut environment, &WorldFacts::default(), None);
        assert_eq!(environment.lighting(), "faithful");
        assert!(environment.water().is_empty());
    }

    #[test]
    fn installed_player_place_moves_the_logical_player_once() -> anyhow::Result<()> {
        let root = std::env::var_os("REDGUARD_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../redguard")
            });
        let Ok(install) = cyrus_assets::install::GameInstall::locate(Some(&root)) else {
            eprintln!("skipped: no install (mod player placement)");
            return Ok(());
        };
        let files = cyrus_assets::native::Files::open(&install)?;
        let prepared = cyrus_assets::game::prepare(&files, "ISLAND.player")?;
        let scripts = serde_json::from_slice(&prepared["ISLAND.scripts"])?;
        let mut world = cyrus_script::script::ScriptWorld::prepare(&scripts, 1)?;
        world.prepare_spatial()?;
        let id = world.selected_player().expect("installed ISLAND player");
        world.initialize_player_spatial(id, [0; 3], [0; 3])?;
        let mut actors = ScriptActors::default();
        actors.current = Some(world);
        let mut player = Player::default();
        player.place(40000.25, -1000.5, 41536.0, 2048 + 513);
        apply_player_placement(&mut player, Some(&mut actors))?;
        let world = actors.current.as_ref().unwrap();
        let spatial = world.spatial(id)?;
        assert_eq!(spatial.local.position, [10240064, -256128, 10633216]);
        assert_eq!(spatial.local.angles[1], 513);
        assert_eq!(spatial.previous_local_position, spatial.local.position);
        assert!(player.placement.is_none());
        // A following frame without a guest call must not restore the old destination.
        actors
            .current
            .as_mut()
            .unwrap()
            .place_selected_player([256; 3], 0)?;
        apply_player_placement(&mut player, Some(&mut actors))?;
        assert_eq!(
            actors.current.as_ref().unwrap().spatial(id)?.local.position,
            [256; 3]
        );
        Ok(())
    }

    #[test]
    fn player_placement_keeps_the_last_finite_request() {
        let mut player = Player::default();
        player.place(1.0, 2.0, 3.0, 512);
        player.place(f32::NAN, 2.0, 3.0, 0);
        assert_eq!(player.placement, Some(([1.0, 2.0, 3.0], 512)));
        player.place(4.0, 5.0, 6.0, 1024);
        assert_eq!(player.placement, Some(([4.0, 5.0, 6.0], 1024)));
    }

    #[test]
    fn effect_slots_keep_only_four_value_blocks() {
        let mut effects = Effects::default();
        effects.set("terrain-surface".into(), vec![1.0, 0.0, 2.0, 3.0]);
        effects.set("too-short".into(), vec![1.0]);
        let slots = take_effect_slots(&mut effects);
        assert_eq!(slots.len(), 1);
        assert_eq!(slots["terrain-surface"], [1.0, 0.0, 2.0, 3.0]);
        assert!(
            take_effect_slots(&mut effects).is_empty(),
            "slots last one frame"
        );
    }
}

#[cfg(test)]
#[path = "particle_runtime_test.rs"]
mod particle_runtime_test;

#[cfg(test)]
#[path = "gameplay_runtime_test.rs"]
mod gameplay_runtime_test;

#[cfg(test)]
#[path = "grass_runtime_test.rs"]
mod grass_runtime_test;

#[cfg(test)]
#[path = "sway_runtime_test.rs"]
mod sway_runtime_test;

#[cfg(test)]
#[path = "camera_dither_runtime_test.rs"]
mod camera_dither_runtime_test;

#[cfg(test)]
mod camera_tests {
    use super::*;
    #[test]
    fn invalid_poses_never_replace_a_valid_camera_request() {
        let mut camera = Camera::default();
        let valid = vec![1., 2., 3., 0., 0., 0., 2.];
        assert!(camera.drive(valid.clone()));
        for invalid in [
            vec![0.; 7],
            vec![0.; 6],
            vec![f32::NAN; 7],
            vec![f32::INFINITY; 7],
        ] {
            assert!(!camera.drive(invalid));
            assert_eq!(camera.takeover, Some(valid.clone()));
        }
        for magnitude in [f32::MAX, f32::MIN_POSITIVE, f32::from_bits(1)] {
            let pose = camera_transform(&[1., 2., 3., magnitude, magnitude, 0., 0.]).unwrap();
            assert!(pose.rotation.is_finite());
            assert!((pose.rotation.length_squared() - 1.).abs() < 1e-5);
        }
    }
}

#[cfg(test)]
mod observation_tests {
    use super::*;
    #[test]
    fn bounded_actor_pages_preserve_duplicate_names_and_lossless_ids() {
        let actors = Actors {
            names: vec!["CYRUS".into(), "CYRUS".into()],
            ids: vec![u64::MAX - 1, u64::MAX],
            players: vec![true, false],
            positions: vec![vec![1., 2., 3.], vec![]],
            health: vec![20, 10],
            hidden: vec![false, true],
            ..default()
        };
        assert_eq!(actors.ids(0, 128), vec![u64::MAX - 1, u64::MAX]);
        assert_eq!(actors.names(1, 1), vec!["CYRUS"]);
        assert_eq!(actors.page(0, 1), vec![1., 1., 2., 3., 20., 0., 1.]);
        assert_eq!(actors.page(1, 1), vec![0., 0., 0., 0., 10., 1., 0.]);
        assert!(actors.page(0, 129).is_empty());
        assert!(actors.ids(u32::MAX, 128).is_empty());
    }
    #[test]
    fn observers_and_damage_use_the_lifecycle_token_and_reject_departed_generations() {
        let mut app = App::new();
        let entity = app
            .world_mut()
            .spawn((
                crate::lifecycle::Lifecycle::fixture_death(1),
                Actors {
                    names: vec!["CYRUS".into()],
                    generation: 1,
                    ..default()
                },
                Damage {
                    events: vec![DamageHit {
                        id: vec![],
                        actor_index: 0,
                        actor_generation: 1,
                        actor: "CYRUS".into(),
                        loss: 1,
                        position: vec![],
                        source: vec![],
                    }],
                },
            ))
            .id();
        app.add_systems(Update, publish_identities);
        app.update();
        assert_eq!(
            app.world().get::<Actors>(entity).unwrap().ids(0, 1),
            vec![1]
        );
        assert_eq!(
            app.world().get::<Damage>(entity).unwrap().events[0].id,
            vec![1]
        );
        app.world_mut().get_mut::<Damage>(entity).unwrap().events[0].actor_generation = 2;
        app.update();
        assert!(
            app.world().get::<Damage>(entity).unwrap().events[0]
                .id
                .is_empty()
        );
    }
}
