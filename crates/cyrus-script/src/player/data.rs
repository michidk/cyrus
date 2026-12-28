//! Player-owned scene inputs shared by native and browser runtimes.
use super::definition::PlayerDefinition;
use anyhow::Context;
use bevy::asset::{AssetLoader, LoadContext, io::Reader};
use bevy::prelude::{Asset, Handle, Resource, TypePath};
use cyrus_assets::collision::CollisionScene;
pub use cyrus_assets::player::{MovementSettings, SceneData};
use cyrus_collision::{collision_world::StaticCollision, ground::TerrainGround};

/// Validated player inputs. Loading this asset does not enable unsupported movement.
#[derive(Asset, TypePath)]
pub struct PlayerScene {
    /// Complete authored cache identity, established by decoding. Hand-built inspection
    /// scenes without this provenance cannot supply complete save compatibility.
    pub source_identity: Option<String>,
    pub world: u32,
    /// Authored model radii in map units; absent entries require re-export.
    pub model_radii: std::collections::BTreeMap<String, f32>,
    /// Installed keyboard-slot defaults of the fifteen actions, independent of per-user menu
    /// preferences. Absent in caches written before all fifteen were exported.
    pub control_codes: Option<[u8; 15]>,
    pub settings: MovementSettings,
    pub definition: Option<PlayerDefinition>,
    pub terrain: Option<TerrainGround>,
    pub collision: CollisionScene,
    /// Prepared original polygons for runtime instance queries.
    pub static_collision: StaticCollision,
    /// Initial live static geometry. Missing means an older cache, not an empty world.
    pub actor_collision: Option<cyrus_collision::actor_models::ActorModelCollision>,
    /// Why the installed player definition cannot be used in this world.
    pub unavailable: Option<String>,
}

impl PlayerScene {
    /// Select static candidates using the current player model's authored radius.
    /// `None` means no active model; a named model missing cache data is an error.
    pub fn candidates(
        &self,
        view: [i32; 2],
        position: [i64; 3],
        model: Option<&str>,
    ) -> anyhow::Result<cyrus_collision::collision_world::StaticCandidates> {
        let radius = model
            .map(|name| {
                self.model_radii.get(name).copied().with_context(|| {
                    format!(
                        "world {} player model {name}: radius absent; re-export world",
                        self.world
                    )
                })
            })
            .transpose()?;
        self.static_collision.candidates(view, position, radius)
    }

    /// Resolve selected support without changing actor surface state or the shared veto.
    pub fn support_surface(
        &self,
        support: &cyrus_collision::ground::SelectedSupport,
        position: [i64; 3],
    ) -> anyhow::Result<cyrus_assets::surface::Surface> {
        match support.source() {
            cyrus_collision::ground::SupportSource::Model { model, face } => {
                self.static_collision.face_surface(model, face)
            }
            cyrus_collision::ground::SupportSource::Actor { actor, face } => {
                let models = self.actor_collision.as_ref().with_context(|| {
                    format!(
                        "world {}: missing live collision geometry; re-export",
                        self.world
                    )
                })?;
                let assignments = self.collision.texture_surfaces.as_ref();
                models.face_surface(actor, face, assignments)
            }
            cyrus_collision::ground::SupportSource::Transient { model, face } => {
                let models = self.actor_collision.as_ref().with_context(|| {
                    format!(
                        "world {}: missing live collision geometry; re-export",
                        self.world
                    )
                })?;
                let assignments = self.collision.texture_surfaces.as_ref();
                models.face_surface(model, face, assignments)
            }
            cyrus_collision::ground::SupportSource::Terrain => {
                let context = || format!("world {} terrain surface", self.world);
                let terrain = self
                    .terrain
                    .as_ref()
                    .context("missing terrain")
                    .with_context(context)?;
                let assignments = self
                    .collision
                    .texture_surfaces
                    .as_ref()
                    .context("missing SURFACE.INI assignments; re-export world")
                    .with_context(context)?;
                Ok(terrain
                    .material(position, assignments)
                    .with_context(context)?
                    .context("support outside terrain material grid")
                    .with_context(context)?
                    .surface)
            }
        }
    }

    /// Decode the exported player cache, validating terrain before runtime queries.
    pub fn decode(bytes: &[u8]) -> anyhow::Result<Self> {
        Self::from_data(serde_json::from_slice::<SceneData>(bytes)?)
    }
}

/// Current world's player inputs, independent of render meshes.
#[derive(Resource)]
pub struct PlayerSceneRequest(pub Handle<PlayerScene>);

#[derive(Resource)]
pub(super) struct RestoredPlayerScene {
    animations: bevy::asset::AssetId<cyrus_assets::animation::Animations>,
    scripts: bevy::asset::AssetId<cyrus_assets::script::Scripts>,
    path: bevy::asset::AssetPath<'static>,
}
impl PlayerSceneRequest {
    /// Queue the validated replacement handle without starting a second sidecar load.
    /// The complete session owner publishes this with the matching prepared world.
    pub fn queue_restored(
        self,
        commands: &mut bevy::prelude::Commands,
        prepared: &cyrus_world::lifecycle::PreparedWorld,
    ) {
        commands.insert_resource(RestoredPlayerScene {
            animations: prepared.animations.id(),
            scripts: prepared.scripts.id(),
            path: prepared.player_path.clone(),
        });
        commands.insert_resource(self);
    }
}

impl PlayerScene {
    /// Build runtime collision and player inputs from prepared data with the same
    /// validation and source-identity calculation used by [`Self::decode`].
    pub fn from_data(data: SceneData) -> anyhow::Result<PlayerScene> {
        data.validate()?;
        let source_identity = blake3::hash(&serde_json::to_vec(&data)?)
            .to_hex()
            .to_string();
        anyhow::ensure!(
            data.version == 2,
            "world {}: unsupported player schema {}; re-export",
            data.world,
            data.version
        );
        let collision = data.collision.with_context(|| {
            format!(
                "world {}: missing player collision data; re-export",
                data.world
            )
        })?;
        collision
            .validate()
            .with_context(|| format!("world {} collision", data.world))?;
        let static_collision = StaticCollision::new(&collision)
            .with_context(|| format!("world {} static collision", data.world))?;
        let actor_collision = collision
            .actor_models
            .as_ref()
            .map(cyrus_collision::actor_models::ActorModelCollision::new)
            .transpose()
            .with_context(|| format!("world {} live collision", data.world))?;
        let terrain = match (data.heights, data.water, data.terrain_textures) {
            (Some(heights), Some(water), textures) => Some(
                TerrainGround::new(heights, water, textures)
                    .with_context(|| format!("world {} player terrain", data.world))?,
            ),
            (None, None, None) => None,
            _ => anyhow::bail!("world {}: incomplete player terrain", data.world),
        };
        let (definition, unavailable) = match PlayerDefinition::from_metadata(&data.definition) {
            Ok(definition) => (Some(definition), None),
            Err(error) => (
                None,
                Some(format!("world {} player: {error:#}", data.world)),
            ),
        };
        Ok(PlayerScene {
            source_identity: Some(source_identity),
            model_radii: data.model_radii,
            world: data.world,
            control_codes: data.control_codes,
            settings: data.settings,
            definition,
            terrain,
            collision,
            static_collision,
            actor_collision,
            unavailable,
        })
    }
}

#[derive(Default, TypePath)]
pub(super) struct PlayerSceneLoader;
impl AssetLoader for PlayerSceneLoader {
    type Asset = PlayerScene;
    type Settings = ();
    type Error = anyhow::Error;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> anyhow::Result<PlayerScene> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        PlayerScene::decode(&bytes)
    }

    fn extensions(&self) -> &[&str] {
        &["player"]
    }
}

/// Host binding adapters run after this set to observe the new sidecar request.
#[derive(bevy::prelude::SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlayerSceneLoading;

/// Starts game-owned runtime preparation from the committed world's sidecar path.
pub(super) fn request(
    mut commands: bevy::prelude::Commands,
    assets: bevy::prelude::Res<bevy::prelude::AssetServer>,
    prepared: Option<bevy::prelude::Res<cyrus_world::lifecycle::PreparedWorld>>,
    restored: Option<bevy::prelude::Res<RestoredPlayerScene>>,
) {
    use bevy::prelude::DetectChanges;
    let Some(prepared) = prepared else {
        return;
    };
    if let Some(restored) = restored {
        commands.remove_resource::<RestoredPlayerScene>();
        if restored.animations == prepared.animations.id()
            && restored.scripts == prepared.scripts.id()
            && restored.path == prepared.player_path
        {
            return;
        }
    }
    if prepared.is_changed() {
        commands.insert_resource(PlayerSceneRequest(
            assets.load(prepared.player_path.clone()),
        ));
    }
}

#[cfg(test)]
mod restoration_tests {
    use super::*;
    use bevy::prelude::*;

    #[test]
    fn restored_sidecar_survives_first_update_but_new_world_loads_normally() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<PlayerScene>()
            .init_asset_loader::<PlayerSceneLoader>()
            .add_systems(Update, request);
        let prepared = cyrus_world::lifecycle::PreparedWorld {
            requested_name: "TEST".into(),
            world: Some(17),
            animations: Handle::default(),
            scripts: Handle::default(),
            player_path: "original.player".into(),
            scene_path: "scene.glb".into(),
            environment_path: "scene.environment".into(),
        };
        let retained = Handle::<PlayerScene>::default();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        PlayerSceneRequest(retained.clone())
            .queue_restored(&mut Commands::new(&mut queue, app.world()), &prepared);
        app.insert_resource(prepared);
        queue.apply(app.world_mut());
        app.update();
        assert_eq!(app.world().resource::<PlayerSceneRequest>().0, retained);
        app.update();
        assert_eq!(app.world().resource::<PlayerSceneRequest>().0, retained);
        app.world_mut()
            .resource_mut::<cyrus_world::lifecycle::PreparedWorld>()
            .player_path = "next.player".into();
        app.update();
        assert_ne!(app.world().resource::<PlayerSceneRequest>().0, retained);
    }
}
