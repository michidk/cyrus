//! Guest SDK for cyrus mods: typed handles for every hook in `crates/cyrus-mods/wit/cyrus.wit`,
//! a `Mod` trait and one `export_mod!` line instead of hand-written systems and queries.
//!
//! ```ignore
//! struct Hello;
//!
//! impl cyrus_mod_sdk::Mod for Hello {
//!     const ID: &'static str = "hello";
//!     fn frame(cx: &cyrus_mod_sdk::Cx) {
//!         cx.hud.show("hello");
//!     }
//! }
//!
//! cyrus_mod_sdk::export_mod!(Hello);
//! ```
//!
//! `frame` runs every `Update` with every hook in the context; the host copies answers one frame
//! later, except particle emissions, which render after the current Update. A fresh instance of the mod runs for each call, so keep state in `Cx::memory`.
#![deny(clippy::unwrap_used)]

mod effects;
mod gameplay;
mod geometry;
pub use geometry::{
    Floor, Geometry, GeometryError, GeometryLease, Material, Mesh, Pixels, Region, Terrain,
    TerrainRevision, TerrainTriangle, TextureId, Vertex, WorldGeneration,
};
mod lifecycle;
pub use lifecycle::{ActorId, ActorSnapshot, ActorState, DeathEvent, Lifecycle};
mod physics;
pub use physics::{
    Assembly, AttachmentBinding, BodyDesc, BodyIndex, ClaimError, JointDesc, Physics, Shape,
    VertexWeight,
};
mod handles;
mod keys;
mod math;
mod state;

pub use cyrus_soup::AnimationGroup;
pub use effects::{Damage, DamageEvent, ParticleBurst, Particles};
pub use gameplay::{SaveStatus, Saves};
pub use handles::{
    Actor, Actors, Camera, CameraError, Claim, Collision, Contact, Effects, Environment, Hud,
    Input, Lighting, Memory, Movement, NativeCall, Natives, Player, Scenery, Settings,
    TerrainSurface, Water,
};
pub use keys::{Action, Key};
pub use math::{Pose, Quat, Vec3};
pub use state::{Persist, StateKey, StateScope};

use bindings::cyrus::mods::components as raw;
use bindings::wasvy::ecs::app::{App, Query, QueryFor, Schedule, System};

#[doc(hidden)]
pub mod bindings {
    wasvy_macros::guest_bindings!({
        path: ["../cyrus-mods/wit", "wit"],
        world: "cyrus:sdk/guest",
        with: {
            "wasvy:ecs/app@0.0.11": generate,
            "cyrus:mods/components@0.2.0": generate,
        },
        pub_export_macro: true,
        default_bindings_module: "cyrus_mod_sdk::bindings",
    });
}

/// A mod: its folder name and what it does each frame.
pub trait Mod {
    /// The mod's folder name under `game-config/mods`; keys settings and memory.
    const ID: &'static str;

    /// One frame of the mod.
    fn frame(cx: &Cx);
}

/// Every hook, for one frame.
pub struct Cx {
    pub actors: Actors,
    pub saves: Saves,
    pub camera: Camera,
    pub collision: Collision,
    pub effects: Effects,
    pub environment: Environment,
    pub hud: Hud,
    pub input: Input,
    pub memory: Memory,
    pub movement: Movement,
    pub natives: Natives,
    pub player: Player,
    pub settings: Settings,
    /// A world was loaded or unloaded since the previous frame this mod ran, or this is the first
    /// frame it sees a world. Reset state kept per world when it is true.
    pub world_changed: bool,
    pub damage: Damage,
    pub particles: Particles,
    pub terrain: Terrain,
    pub geometry: Geometry,
    pub lifecycle: Lifecycle,
    pub physics: Physics,
    pub scenery: Scenery,
}

/// The memory key this SDK keeps the last seen world generation under; the tilde keeps it apart
/// from a mod's own names.
const WORLD_GENERATION: StateKey<u64> = StateKey::session("~world-generation", 1);

/// Hooks in query order. wasvy panics when a method is called through the other mutability, so
/// the hooks whose host methods take `&mut self` are queried `Mut` and the others `Ref`.
fn query_for() -> [QueryFor; 20] {
    [
        QueryFor::Ref(raw::Actors::type_path()),
        QueryFor::Mut(raw::Camera::type_path()),
        QueryFor::Mut(raw::Collision::type_path()),
        QueryFor::Mut(raw::Effects::type_path()),
        QueryFor::Ref(raw::Environment::type_path()),
        QueryFor::Mut(raw::Hud::type_path()),
        QueryFor::Ref(raw::Input::type_path()),
        QueryFor::Mut(raw::Memory::type_path()),
        QueryFor::Mut(raw::Movement::type_path()),
        QueryFor::Mut(raw::Natives::type_path()),
        QueryFor::Mut(raw::Player::type_path()),
        QueryFor::Ref(raw::Settings::type_path()),
        QueryFor::Ref(raw::Damage::type_path()),
        QueryFor::Mut(raw::Particles::type_path()),
        QueryFor::Mut(raw::Saves::type_path()),
        QueryFor::Ref(raw::Terrain::type_path()),
        QueryFor::Mut(raw::Geometry::type_path()),
        QueryFor::Ref(raw::Lifecycle::type_path()),
        QueryFor::Mut(raw::Physics::type_path()),
        QueryFor::Mut(raw::Scenery::type_path()),
    ]
}

#[doc(hidden)]
pub fn register(app: App) {
    let frame = System::new("frame");
    frame.add_query(&query_for());
    app.add_systems(&Schedule::Update, &[&frame]);
}

#[doc(hidden)]
pub fn run<M: Mod>(query: Query) {
    while let Some(row) = query.iter() {
        let memory = Memory {
            raw: raw::Memory::new(row.component(7)),
            id: M::ID,
        };
        let environment = Environment(raw::Environment::new(row.component(4)));
        let generation = environment.generation();
        let last = memory.load(WORLD_GENERATION).unwrap_or(0);
        let world_changed = generation != last;
        if world_changed {
            memory.save(WORLD_GENERATION, Some(&generation));
        }
        let cx = Cx {
            actors: Actors(raw::Actors::new(row.component(0))),
            camera: Camera(raw::Camera::new(row.component(1))),
            collision: Collision(raw::Collision::new(row.component(2))),
            effects: Effects(raw::Effects::new(row.component(3))),
            environment,
            hud: Hud(raw::Hud::new(row.component(5))),
            input: Input(raw::Input::new(row.component(6))),
            memory,
            movement: Movement(raw::Movement::new(row.component(8))),
            natives: Natives(raw::Natives::new(row.component(9))),
            player: Player(raw::Player::new(row.component(10))),
            saves: Saves {
                raw: raw::Saves::new(row.component(14)),
                id: M::ID,
            },
            settings: Settings {
                raw: raw::Settings::new(row.component(11)),
                id: M::ID,
            },
            world_changed,
            damage: Damage(raw::Damage::new(row.component(12))),
            terrain: Terrain(raw::Terrain::new(row.component(15))),
            geometry: Geometry {
                raw: raw::Geometry::new(row.component(16)),
                id: M::ID,
            },
            lifecycle: Lifecycle(raw::Lifecycle::new(row.component(17))),
            physics: Physics {
                raw: raw::Physics::new(row.component(18)),
                id: M::ID,
            },
            particles: Particles {
                raw: raw::Particles::new(row.component(13)),
                id: M::ID,
            },
            scenery: Scenery(raw::Scenery::new(row.component(19))),
        };
        M::frame(&cx);
    }
}

/// Export `$mod` (a [`Mod`]) as the component's `setup` and `frame`.
#[macro_export]
macro_rules! export_mod {
    ($mod:ty) => {
        struct __CyrusModExport;

        impl $crate::bindings::Guest for __CyrusModExport {
            fn setup(app: $crate::bindings::wasvy::ecs::app::App) {
                $crate::register(app);
            }

            fn frame(query: $crate::bindings::wasvy::ecs::app::Query) {
                $crate::run::<$mod>(query);
            }
        }

        $crate::bindings::export!(__CyrusModExport with_types_in $crate::bindings);
    };
}
