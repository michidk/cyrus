//! Typed wrappers over the host's hook resources (`crates/cyrus-mods/wit/cyrus.wit` documents
//! each hook; the wrappers keep its units and timing). Every wrapper takes `&self`: the raw
//! resources already mutate through the host.
use crate::bindings::cyrus::mods::components as raw;
use crate::keys::{Action, Key};
use crate::math::{Pose, Quat, Vec3};
use crate::state::{Persist, StateKey};
use crate::{ActorId, AnimationGroup};

/// A rejected camera request leaves any earlier valid request intact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraError {
    InvalidPose,
}

/// The view camera.
pub struct Camera(pub(crate) raw::Camera);

impl Camera {
    /// The current view pose.
    pub fn pose(&self) -> Option<Pose> {
        Pose::from_list(&self.0.pose())
    }

    /// Drive the camera this frame, which suppresses player input. Stop calling to hand it back.
    pub fn drive(&self, pose: Pose) -> Result<(), CameraError> {
        let values = pose.to_list();
        // Wasvy's codec must never receive nonfinite floats: reject before invoking WIT.
        if Pose::from_list(&values).is_none() {
            return Err(CameraError::InvalidPose);
        }
        self.0
            .drive(&values)
            .then_some(())
            .ok_or(CameraError::InvalidPose)
    }

    /// The mouse and right stick turn the follow camera around the player this frame.
    pub fn orbit(&self) {
        self.0.orbit();
    }

    /// Turn the orbit camera by `amount` heading units (2048 per turn, positive left).
    pub fn turn(&self, amount: f32) {
        self.0.turn(amount);
    }

    /// Manual mouse or right-stick camera input was recently sampled.
    pub fn manual(&self) -> bool {
        self.0.manual()
    }
}

/// How the player's ground locomotion is claimed for a frame (`Movement::claim`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Claim {
    /// Where the player faces, in engine units (2048 to a turn).
    pub heading: u32,
    /// The direction it moves along, in the same units.
    pub travel: u32,
    /// Map units per nominal update (see `Player::speed`); zero stands.
    pub speed: f32,
    pub run: bool,
    /// Start the original jump.
    pub jump: bool,
}

/// The player's movement.
pub struct Movement(pub(crate) raw::Movement);

impl Movement {
    /// Steer toward `x` (right) and `y` (forward) relative to the camera; set `wasd` when the mod
    /// reads W, A, S and D.
    pub fn steer(&self, x: f32, y: f32, jump: bool, wasd: bool) {
        self.0.steer(x, y, jump, wasd);
    }

    /// Play animation `group` on the player; with `interrupt` the current group gives way now.
    pub fn play(&self, group: AnimationGroup, interrupt: bool) {
        self.0.play(u32::from(group.index()), interrupt);
    }

    /// Face `heading` (2048 to a turn) this frame.
    pub fn face(&self, heading: u32) {
        self.0.face(heading);
    }

    /// Play the player's animation `scale` times as fast this frame (at most 8).
    pub fn tempo(&self, scale: f32) {
        self.0.tempo(scale);
    }

    /// Take over ground locomotion for this frame; call it every frame.
    pub fn claim(&self, claim: Claim) {
        self.0.claim(
            claim.heading,
            claim.travel,
            claim.speed,
            claim.run,
            claim.jump,
        );
    }

    /// Scale a claimed player's jump height and forward jump speed (1 and 1 are the original).
    pub fn tune(&self, jump_height: f32, jump_speed: f32) {
        self.0.tune(jump_height, jump_speed);
    }
}

/// The selected player's state; readings are `None` or default before a world has one.
pub struct Player(pub(crate) raw::Player);

impl Player {
    /// Map units, original axes; `None` while there is no player (menus, loading).
    pub fn position(&self) -> Option<Vec3> {
        let &[x, y, z] = &self.0.position()[..] else {
            return None;
        };
        Some(Vec3::new(x, y, z))
    }

    /// Facing, in engine units (2048 to a turn).
    pub fn heading(&self) -> u32 {
        self.0.heading()
    }

    /// Move the player to `position` (map units, original axes) facing `heading` before the
    /// next update; the engine resolves ground and falls from there.
    pub fn place(&self, position: Vec3, heading: u32) {
        self.0.place(position.x, position.y, position.z, heading);
    }

    /// The direction the camera looks, in heading units.
    pub fn view(&self) -> u32 {
        self.0.view()
    }

    pub fn airborne(&self) -> bool {
        self.0.airborne()
    }

    /// A weapon is drawn or the combat stance is on.
    pub fn armed(&self) -> bool {
        self.0.armed()
    }

    /// Walking or running speed in map units per nominal update.
    pub fn speed(&self, run: bool) -> f32 {
        self.0.speed(run)
    }

    /// The playing animation group.
    pub fn animation(&self) -> Option<AnimationGroup> {
        self.0
            .animation()
            .first()
            .copied()
            .and_then(|v| u16::try_from(v).ok())
            .map(AnimationGroup::from_index)
    }

    /// The group waiting to follow the playing one.
    pub fn pending(&self) -> Option<AnimationGroup> {
        self.0
            .pending()
            .first()
            .copied()
            .and_then(|v| u16::try_from(v).ok())
            .map(AnimationGroup::from_index)
    }

    /// The group the player returns to when nothing is requested.
    pub fn idle(&self) -> Option<AnimationGroup> {
        self.0
            .idle()
            .first()
            .copied()
            .and_then(|v| u16::try_from(v).ok())
            .map(AnimationGroup::from_index)
    }
}

/// Where a probe segment first met geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    pub point: Vec3,
    /// Unit length.
    pub normal: Vec3,
}

/// Collision probes for a mod that claims the player's movement.
pub struct Collision(pub(crate) raw::Collision);

impl Collision {
    /// Queue a segment (map units, original axes). Queue the same probes every frame.
    pub fn cast(&self, from: Vec3, to: Vec3) {
        self.0.cast(from.x, from.y, from.z, to.x, to.y, to.z);
    }

    /// Probe number `index` of the last answered batch (answers arrive two frames after a cast);
    /// `None` when the segment hit nothing or nothing was answered.
    pub fn hit(&self, index: u32) -> Option<Contact> {
        let &[px, py, pz, nx, ny, nz] = &self.0.hit(index)[..] else {
            return None;
        };
        Some(Contact {
            point: Vec3::new(px, py, pz),
            normal: Vec3::new(nx, ny, nz),
        })
    }
}

/// One script native call made while it was watched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeCall {
    pub function: String,
    /// The script name of the actor that called it.
    pub actor: String,
    /// The integer arguments (actor and string arguments are left out).
    pub arguments: Vec<i32>,
}

/// Script natives a mod can watch.
pub struct Natives(pub(crate) raw::Natives);

impl Natives {
    /// Watch a native by its installed `SOUP386.DEF` name; call every frame you want its calls.
    pub fn watch(&self, function: &str) {
        self.0.watch(function);
    }

    /// The calls made last frame to what was watched, oldest first.
    pub fn calls(&self) -> Vec<NativeCall> {
        (0..self.0.count())
            .map(|index| NativeCall {
                function: self.0.function(index),
                actor: self.0.actor(index),
                arguments: self.0.arguments(index),
            })
            .collect()
    }
}

/// Whether the Lighting area draws the original way or the modern one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lighting {
    Faithful,
    Modern,
}

/// How the loaded world's water moves, as its installed environment describes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Water {
    /// Wave amplitude, speed and frequency in the world file's units.
    pub amplitude: f32,
    pub speed: f32,
    pub frequency: f32,
    /// The terrain grid cell size in scene units.
    pub cell: f32,
}

/// Facts about the loaded world and the presentation, refreshed every frame.
pub struct Environment(pub(crate) raw::Environment);

impl Environment {
    /// Presentation clock in seconds.
    pub fn seconds(&self) -> f32 {
        self.0.seconds()
    }

    /// Changes whenever a world is loaded or reloaded; 0 while none is. Prefer `Cx::world_changed`.
    pub fn generation(&self) -> u64 {
        self.0.generation()
    }

    /// The loaded world's WORLD.INI index; `None` while no world is loaded.
    pub fn world(&self) -> Option<u32> {
        self.0.index().first().copied()
    }

    pub fn lighting(&self) -> Lighting {
        if self.0.lighting() == "modern" {
            Lighting::Modern
        } else {
            Lighting::Faithful
        }
    }

    /// The loaded world's water; `None` when it has none.
    pub fn water(&self) -> Option<Water> {
        let &[amplitude, speed, frequency, cell] = &self.0.water()[..] else {
            return None;
        };
        Some(Water {
            amplitude,
            speed,
            frequency,
            cell,
        })
    }
}

/// One actor of the loaded world.
#[derive(Clone, Debug, PartialEq)]
pub struct Actor {
    /// The lifecycle token when a complete logical snapshot is available.
    pub id: Option<ActorId>,
    pub player: bool,
    /// Valid for the current world generation only.
    pub index: u32,
    /// The actor's script name.
    pub name: String,
    /// Map units, original axes; `None` before the actor has a position.
    pub position: Option<Vec3>,
    pub health: u8,
    /// A script hid the actor, so it is not drawn.
    pub hidden: bool,
}

/// The actors of the loaded world, read-only and refreshed every frame.
pub struct Actors(pub(crate) raw::Actors);

impl Actors {
    pub fn count(&self) -> u32 {
        self.0.count()
    }

    /// Bounded frame snapshot; positions and identity match the host's lifecycle publication.
    pub fn page(&self, offset: u32) -> Vec<Actor> {
        let ids = self.0.ids(offset, 128);
        let names = self.0.names(offset, 128);
        let observations = self.0.page(offset, 128);
        ids.into_iter()
            .zip(names)
            .zip(observations.as_chunks::<7>().0)
            .enumerate()
            .map(|(i, ((id, name), v))| Actor {
                id: (id != 0).then_some(ActorId(id)),
                player: v[6] != 0.0,
                index: offset + i as u32,
                name,
                position: (v[0] != 0.0).then(|| Vec3::new(v[1], v[2], v[3])),
                health: v[4] as u8,
                hidden: v[5] != 0.0,
            })
            .collect()
    }
    pub fn get(&self, index: u32) -> Option<Actor> {
        self.page(index)
            .into_iter()
            .find(|actor| actor.index == index)
    }
    /// Every actor, in actor order, using three host calls per bounded page.
    pub fn all(&self) -> impl Iterator<Item = Actor> + '_ {
        (0..self.count())
            .step_by(128)
            .flat_map(|offset| self.page(offset))
    }
    /// Find a nearest qualifying actor in one pass over bounded snapshots.
    pub fn nearest(
        &self,
        from: Vec3,
        range: f32,
        keep: impl Fn(&Actor) -> bool,
    ) -> Option<(Actor, f32)> {
        self.all()
            .filter_map(|actor| {
                let distance = (actor.position? - from).length();
                (distance <= range && keep(&actor)).then_some((actor, distance))
            })
            .reduce(|a, b| if b.1 < a.1 { b } else { a })
    }
    pub fn find(&self, name: &str) -> Option<Actor> {
        self.all()
            .find(|actor| actor.name.eq_ignore_ascii_case(name))
    }
}

/// The terrain surface slot: what the surface shader library does with the terrain's water.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainSurface {
    /// Turns on the library's shore foam, wet sand and ripples.
    pub effects: bool,
    /// Wave amplitude in scene units; above zero the terrain shader moves the waves.
    pub amplitude: f32,
    /// The terrain grid cell size in scene units (`Water::cell`); needed for the waves.
    pub cell: f32,
}

/// Parameter blocks for the game's shaders. A mod replaces a shader library (`[[shader]]` in
/// mod.toml) and fills the slot that library reads; fill it every frame, and when the mod stops
/// the shaders return to the original.
pub struct Effects(pub(crate) raw::Effects);

impl Effects {
    /// Fill the optional camera-obstruction shader target for this frame.
    /// Center and positive radius are in scene units. This changes presentation only.
    pub fn camera_obstruction(&self, center: Vec3, radius: f32) {
        self.0.set(
            "camera-obstruction",
            &[center.x, center.y, center.z, radius],
        );
    }

    pub fn terrain_surface(&self, surface: TerrainSurface) {
        self.0.set(
            "terrain-surface",
            &[
                f32::from(u8::from(surface.effects)),
                0.0,
                surface.amplitude,
                surface.cell,
            ],
        );
    }
}

/// Text lines in the top-left corner; call `show` every frame the text should stay.
pub struct Hud(pub(crate) raw::Hud);

impl Hud {
    pub fn show(&self, line: &str) {
        self.0.show(line);
    }
}

/// Keyboard and mouse this frame.
pub struct Input(pub(crate) raw::Input);

impl Input {
    /// The key is held.
    pub fn down(&self, key: Key) -> bool {
        self.0.pressed(key.name())
    }

    /// The key went down this frame.
    pub fn tapped(&self, key: Key) -> bool {
        self.0.tapped(key.name())
    }

    /// The player holds `action` under the game's own bindings.
    pub fn action(&self, action: Action) -> bool {
        self.0.held(action.name())
    }

    /// Mouse motion since the last frame in pixels: x, y.
    pub fn mouse(&self) -> [f32; 2] {
        match self.0.mouse()[..] {
            [x, y] => [x, y],
            _ => [0.0; 2],
        }
    }

    /// Seconds since the last frame.
    pub fn delta(&self) -> f32 {
        self.0.delta()
    }
}

/// The player's values for this mod's `[[setting]]` entries; a key that is not declared reads
/// false, 0 or "". Read every frame so a change in the Mods window takes effect at once.
pub struct Settings {
    pub(crate) raw: raw::Settings,
    pub(crate) id: &'static str,
}

impl Settings {
    pub fn flag(&self, key: &str) -> bool {
        self.raw.flag(self.id, key)
    }

    pub fn number(&self, key: &str) -> f32 {
        self.raw.number(self.id, key)
    }

    pub fn choice(&self, key: &str) -> String {
        self.raw.choice(self.id, key)
    }
}

/// What the mod keeps between frames, for the session, under keys private to this mod.
pub struct Memory {
    pub(crate) raw: raw::Memory,
    pub(crate) id: &'static str,
}

impl Memory {
    pub fn load<T: Persist>(&self, key: StateKey<T>) -> Option<T> {
        let values = self
            .raw
            .read(self.id, key.name, key.scope.code(), key.version)?;
        T::unpack(&values)
    }
    /// Return whether the host accepted the write. None removes the key.
    pub fn save<T: Persist>(&self, key: StateKey<T>, value: Option<&T>) -> bool {
        let values = value.map(T::pack);
        if values
            .as_ref()
            .is_some_and(|values| values.iter().any(|value| !value.is_finite()))
        {
            return false;
        }
        self.raw.write(
            self.id,
            key.name,
            key.scope.code(),
            key.version,
            values.as_deref(),
        )
    }
}

/// The loaded world's placed static models, which a mod may tilt about their base each frame.
pub struct Scenery(pub(crate) raw::Scenery);

impl Scenery {
    /// Frame bases in bounded pages, avoiding one host call per piece.
    pub fn bases(&self) -> impl Iterator<Item = (u32, Vec3)> + '_ {
        (0..self.count()).step_by(256).flat_map(|offset| {
            self.0
                .bases(offset, 256)
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(_, v)| v[0] != 0.)
                .map(|(i, v)| (offset + i as u32, Vec3::new(v[1], v[2], v[3])))
                .collect::<Vec<_>>()
        })
    }
    pub fn models(&self) -> impl Iterator<Item = (u32, String)> + '_ {
        (0..self.count()).step_by(256).flat_map(|offset| {
            self.0
                .names(offset, 256)
                .into_iter()
                .enumerate()
                .map(move |(i, name)| (offset + i as u32, name))
        })
    }
    /// Submit bounded index/quaternion batches for this frame.
    pub fn tilts(&self, tilts: &[(u32, Quat)]) -> bool {
        tilts.chunks(256).all(|page| {
            if page
                .iter()
                .any(|(_, q)| Pose::from_list(&[0., 0., 0., q.x, q.y, q.z, q.w]).is_none())
            {
                return false;
            }
            let indices: Vec<_> = page.iter().map(|(i, _)| *i).collect();
            let rotations: Vec<_> = page
                .iter()
                .flat_map(|(_, q)| [q.x, q.y, q.z, q.w])
                .collect();
            self.0.tilts(&indices, &rotations)
        })
    }
    /// Changes when pieces come or go; indices are valid for one revision.
    pub fn revision(&self) -> u64 {
        self.0.revision()
    }
    pub fn count(&self) -> u32 {
        self.0.count()
    }
    /// The installed model name, upper case, such as `PALMTR01`.
    pub fn model(&self, index: u32) -> String {
        self.0.model(index)
    }
    /// World position of the bottom of its bounds.
    pub fn base(&self, index: u32) -> Option<Vec3> {
        let &[x, y, z] = &self.0.base(index)[..] else {
            return None;
        };
        Some(Vec3::new(x, y, z))
    }
    /// Tilt the piece this frame by a world-space rotation about its base. Untilted pieces rest.
    pub fn tilt(&self, index: u32, rotation: Quat) {
        self.0
            .tilt(index, &[rotation.x, rotation.y, rotation.z, rotation.w]);
    }
}
