//! Original logical sessions are constructed from installed sources off-live.
use super::*;
use cyrus_game::{preferences::Preferences, random::EngineRandom};
use rgpre::import::savegame::{
    SaveGameplayGlobals, SaveSessionGlobals, SaveSlot, parse_save_clock, parse_save_flags,
    parse_save_inventory,
};

/// Complete source and retained-session ownership for original logical assembly.
/// Original saves intentionally omit some process-wide owners. Those owners come
/// from `prior`, never from a fresh-controller initializer or a native baseline.
struct OriginalSessionInputs<'a> {
    pub slot: &'a SaveSlot,
    pub sources: &'a BTreeMap<u32, WorldSnapshotSources<'a>>,
    pub allocations: &'a BTreeMap<u32, OriginalWorldAllocations<'a>>,
    pub hud: &'a cyrus_assets::hud::HudAsset,
    pub prior_hud: &'a super::super::ScriptHud,
    pub preferences: &'a Preferences,
    pub random: &'a EngineRandom,
    pub toggles: crate::player::input::PlayerToggles,
    pub bios_tick: u32,
}

impl ScriptActors {
    /// Prepare all saved logical worlds and services without changing this session.
    ///
    /// Every world starts from its installed allocation census. Actor state, poses,
    /// navigation, family/camera caches and native continuations then join one
    /// candidate. Globals, HUD and clock validate before the candidate is returned.
    /// A failure, including the last saved shell or a late retained-global binding,
    /// leaves all prior worlds and services untouched. No callbacks or updates run.
    /// The host must publish this with its prepared audio/render/player owners;
    /// this constructor does not enable player-facing original-save admission.
    fn prepare_original_session(
        &self,
        inputs: OriginalSessionInputs<'_>,
    ) -> Result<(LogicalSessionCandidate, Vec<(ScriptActorId, ScriptActorId)>)> {
        let OriginalSessionInputs {
            slot,
            sources,
            allocations,
            hud,
            prior_hud,
            preferences,
            random,
            toggles,
            bios_tick,
        } = inputs;
        let section = |name: [u8; 4]| -> Result<&[u8]> {
            let mut found = slot
                .game
                .sections
                .iter()
                .filter(|section| section.name == name);
            let data = &found
                .next()
                .with_context(|| {
                    format!(
                        "original session {} section {} absent",
                        slot.game.metadata.world_id,
                        String::from_utf8_lossy(&name)
                    )
                })?
                .data;
            anyhow::ensure!(
                found.next().is_none(),
                "original session duplicate section {}",
                String::from_utf8_lossy(&name)
            );
            Ok(data)
        };
        let globals_bytes = section(*b"SVG2")?;
        let session = SaveSessionGlobals::parse(globals_bytes)?;
        let gameplay = SaveGameplayGlobals::parse(section(*b"SVGV")?)?;
        let current = slot.game.metadata.world_id;
        let mut saves = BTreeMap::from([(current, &slot.game)]);
        // A world change rewrites the departing world's snapshot before any read, so a slot's
        // snapshot of the current world is stale; the main save supersedes it.
        for saved in slot
            .maps
            .values()
            .filter(|saved| saved.metadata.world_id != current)
        {
            anyhow::ensure!(
                saves.insert(saved.metadata.world_id, saved).is_none(),
                "original session repeats saved world {}",
                saved.metadata.world_id
            );
        }
        anyhow::ensure!(
            saves.keys().eq(sources.keys()) && saves.keys().eq(allocations.keys()),
            "original session saved/source/allocation world censuses differ"
        );
        let flags = super::super::GlobalFlagsSnapshot::from_original(
            &sources[&slot.game.metadata.world_id].scripts.definition,
            &parse_save_flags(section(*b"SVGF")?)?,
        )?;
        let mut generation = self.generation_high_water();
        let mut worlds = BTreeMap::new();
        for (&world_id, saved) in &saves {
            generation = generation
                .checked_add(1)
                .context("original session actor generation exhausted")?;
            let source = &sources[&world_id];
            source.identity()?;
            let scene = source
                .player
                .context("original session complete player/collision source absent")?;
            let models = scene
                .actor_collision
                .as_ref()
                .context("original session installed model allocations absent")?;
            // Saved loading rebuilds the shell list from SMSH. Fresh-entry shells
            // may already have ended in a visited world and must not reappear.
            let mut world = ScriptWorld::prepare_with_shells(source.scripts, generation, &[])?;
            world.prepare_spatial()?;
            world.prepare_markers(source.animations)?;
            world.prepare_navigation(source.animations)?;
            world.prepare_ropes(source.animations)?;
            if let Some(effects) = source.effects {
                world.prepare_environment_effects(effects)?;
            }
            world.prepare_model_resources(source.animations, models)?;
            for index in 0..world.actors.len() {
                if matches!(
                    world.actors[index].source,
                    ScriptActorSource::Player | ScriptActorSource::AlternatePlayer
                ) {
                    world.prepare_player_model_resources(world.id(index)?, source.animations)?;
                }
            }
            world.restore_flags(flags.clone())?;
            let mut world = world
                .with_original_world(saved, source, allocations[&world_id], globals_bytes)
                .with_context(|| format!("original session world {world_id}"))?;
            world.initialize_collision_shapes(source.animations, scene)?;
            for (index, actor) in world.actors.iter().enumerate() {
                anyhow::ensure!(
                    actor.update_failure.is_none(),
                    "original session world {world_id} actor {index} {}: {}",
                    actor.name(),
                    actor.update_failure.as_deref().unwrap_or_default()
                );
            }
            world.prepare_model_admission(
                source
                    .collision
                    .model_visibility
                    .as_ref()
                    .context("original session installed visibility absent")?,
                source.collision.placements.len(),
            )?;
            worlds.insert(world_id, world);
        }
        let actor_bindings = self
            .current
            .iter()
            .chain(self.visited.values())
            .flat_map(|old| {
                worlds.get(&old.world).into_iter().flat_map(move |new| {
                    retained_actor_bindings(
                        old.generation,
                        &old.actors,
                        new.generation,
                        &new.actors,
                    )
                })
            })
            .collect::<Vec<_>>();
        let prior = self
            .current
            .as_ref()
            .map_or(&self.globals, |world| &world.globals);
        let mut current = worlds
            .remove(&slot.game.metadata.world_id)
            .context("original current world absent")?;
        current.globals = super::super::GameplayGlobals::from_original_load(
            prior,
            &gameplay,
            &session,
            &sources[&current.world].scripts.dialogue,
            &actor_bindings,
            allocations[&current.world].ambient_channels,
        )?;
        current
            .globals
            .resolve_original_source_strings(sources[&current.world].scripts)?;
        current.globals.group_sync.register_actors(&current.actors);
        current.restore_session_rope_jump_latch(Some(gameplay.rope_jump_latch != 0))?;
        let inventory = parse_save_inventory(
            section(*b"SVIT")?,
            hud.inventory
                .len()
                .checked_sub(1)
                .context("original session installed inventory empty")?,
        )?;
        let text = slot
            .logbook
            .as_deref()
            .map(std::str::from_utf8)
            .transpose()
            .context("original LOGBOOK.TXT is not supported UTF-8/ASCII text")?;
        let hud = super::super::ScriptHud::from_original_load(
            prior_hud,
            hud,
            preferences,
            &inventory,
            &session,
            text,
        )?;
        // A book load resumes the current world-loop iteration. Only a new
        // world-loop entry or an active presentation fade restarts warmup.
        let clock = crate::clock::SimulationClock::from_original(
            &parse_save_clock(section(*b"SVGV")?)?,
            bios_tick,
        )?;
        let actors = ScriptActors {
            restored_generation: Some(current.generation),
            current: Some(current),
            visited: worlds,
            generation,
            requested: None,
            retained_flags: Some(flags),
            retained_health: Some(
                session
                    .player_health
                    .try_into()
                    .context("original session health exceeds byte range")?,
            ),
            discard_current_on_release: false,
            world_loop_outcome: None,
            globals: Default::default(),
            error: None,
        };
        Ok((
            LogicalSessionCandidate {
                actors,
                hud,
                clock,
                random: EngineRandom::from_state(random.state()),
                toggles,
            },
            actor_bindings,
        ))
    }
}

fn retained_allocation_matches(
    old_index: usize,
    old: &ScriptActor,
    new_index: usize,
    new: &ScriptActor,
) -> bool {
    (!matches!(old.source, ScriptActorSource::Map(_)) || old_index == new_index)
        && std::mem::discriminant(&new.source) == std::mem::discriminant(&old.source)
        && new.name() == old.name()
        && new.runtime_identifier == old.runtime_identifier
}

fn retained_actor_bindings(
    old_generation: u64,
    old: &[ScriptActor],
    new_generation: u64,
    new: &[ScriptActor],
) -> Vec<(ScriptActorId, ScriptActorId)> {
    old.iter()
        .enumerate()
        .filter_map(|(index, actor)| {
            let mut candidates = new.iter().enumerate().filter(|(destination, candidate)| {
                retained_allocation_matches(index, actor, *destination, candidate)
            });
            let (destination, candidate) = candidates.next()?;
            if candidates.next().is_some()
                || old
                    .iter()
                    .enumerate()
                    .filter(|(source, prior)| {
                        retained_allocation_matches(*source, prior, destination, candidate)
                    })
                    .count()
                    != 1
            {
                return None;
            }
            Some((
                ScriptActorId {
                    generation: old_generation,
                    index,
                },
                ScriptActorId {
                    generation: new_generation,
                    index: destination,
                },
            ))
        })
        .collect()
}

/// Original document and independently prepared sources for atomic logical admission.
/// Audio and rendered host owners must join the enclosing session publication.
pub struct OriginalSessionImport<'a> {
    pub slot: &'a SaveSlot,
    pub sources: &'a BTreeMap<u32, WorldSnapshotSources<'a>>,
    pub allocations: &'a BTreeMap<u32, OriginalWorldAllocations<'a>>,
    pub hud: &'a cyrus_assets::hud::HudAsset,
    pub preferences: &'a Preferences,
}

impl LogicalSessionCandidate {
    /// Admit every supported original logical owner in one transaction.
    /// All validation and construction use separate allocations. Rejection preserves
    /// every existing interpreter, native task, world, global, HUD, clock and RNG.
    /// The first explicit update belongs to the caller and is never run by import.
    /// This remains an off-live step of the complete runtime session publication.
    #[cfg(feature = "test-support")]
    pub fn import_original(&mut self, inputs: OriginalSessionImport<'_>) -> Result<()> {
        *self = self.prepare_original(inputs)?.0;
        Ok(())
    }

    /// Construct a complete replacement and exact prior-to-saved owner bindings.
    /// Hosts use these bindings to stage external owners before atomic publication.
    pub fn prepare_original(
        &self,
        inputs: OriginalSessionImport<'_>,
    ) -> Result<(Self, Vec<(ScriptActorId, ScriptActorId)>)> {
        self.actors.prepare_original_session(OriginalSessionInputs {
            slot: inputs.slot,
            sources: inputs.sources,
            allocations: inputs.allocations,
            hud: inputs.hud,
            preferences: inputs.preferences,
            prior_hud: &self.hud,
            random: &self.random,
            toggles: self.toggles,
            bios_tick: self.clock.bios_sample(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::activation::NativeSource;

    fn restored_actor(name: &str) -> ScriptActor {
        let mut actor = ScriptActor::shell(1, 0, name, None);
        actor.source = ScriptActorSource::RestoredCreated(name.to_owned());
        actor.runtime_identifier = Some(0);
        actor
    }

    #[test]
    fn repeated_restored_allocations_do_not_collapse_or_invent_identity() {
        for (old_count, new_count) in [(2, 1), (1, 2), (2, 2)] {
            let old = (0..old_count)
                .map(|_| restored_actor("BOLT"))
                .collect::<Vec<_>>();
            let new = (0..new_count)
                .map(|_| restored_actor("BOLT"))
                .collect::<Vec<_>>();
            assert!(retained_actor_bindings(1, &old, 2, &new).is_empty());
        }
    }

    #[test]
    fn unambiguous_allocations_keep_their_bindings_beside_duplicates() {
        let old = [
            restored_actor("BOLT"),
            restored_actor("BOLT"),
            restored_actor("UNIQUE"),
        ];
        let new = [restored_actor("UNIQUE"), restored_actor("BOLT")];
        assert_eq!(
            retained_actor_bindings(1, &old, 2, &new),
            vec![(
                ScriptActorId {
                    generation: 1,
                    index: 2
                },
                ScriptActorId {
                    generation: 2,
                    index: 0
                }
            )]
        );
    }

    #[test]
    fn duplicate_shells_are_not_retained_as_one_owner() {
        let old = [
            ScriptActor::shell(1, 0, "COMMON", None),
            ScriptActor::shell(1, 1, "COMMON", None),
        ];
        let new = [ScriptActor::shell(1, 0, "COMMON", None)];
        assert!(retained_actor_bindings(1, &old, 2, &new).is_empty());
    }

    #[test]
    fn ambiguous_referenced_owner_still_rejects_original_restoration() -> Result<()> {
        let old = [restored_actor("BOLT"), restored_actor("BOLT")];
        let new = [restored_actor("BOLT")];
        let bindings = retained_actor_bindings(1, &old, 2, &new);
        let mut globals = super::super::super::GameplayGlobals::new_session();
        globals.native_source = NativeSource::Actor {
            generation: 1,
            index: 0,
        };
        let settings = cyrus_assets::script::DialogueSettings {
            menu_start: [0; 2],
            max_menu_items: 300,
            max_dialog_lines: 16,
            max_text_width: 150,
            menu_traverse_delay: 1,
            print_text: false,
            use_speech: false,
            max_distance: 0,
            rtx_filename: String::new(),
        };
        let saved = SaveGameplayGlobals::parse(&[0; 1542])?;
        let session = SaveSessionGlobals::parse(&[0; 1666])?;
        let error = super::super::super::GameplayGlobals::from_original_load(
            &globals,
            &saved,
            &session,
            &settings,
            &bindings,
            &BTreeMap::new(),
        )
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("retained native source actor 1/0 replacement absent"),
            "{error:#}"
        );
        Ok(())
    }

    #[test]
    fn allocation_roles_do_not_alias_shared_names() {
        let shell = || {
            let mut actor = ScriptActor::shell(1, 0, "BOLT", None);
            actor.runtime_identifier = Some(0);
            actor
        };
        let old = [shell(), restored_actor("BOLT")];
        let new = [restored_actor("BOLT"), shell()];
        let bindings = retained_actor_bindings(1, &old, 2, &new);
        assert_eq!(bindings.len(), 2);
        assert_eq!(bindings[0].1.index, 1);
        assert_eq!(bindings[1].1.index, 0);
    }

    #[test]
    fn authored_allocations_keep_their_indices_even_with_shared_names() {
        let map_actor = || {
            let mut actor = restored_actor("BOLT");
            actor.source = ScriptActorSource::Map(Instance {
                object_id: 1,
                actor: "BOLT".into(),
                object_type: Default::default(),
                active: 0,
                model_name: String::new(),
                model_mode: 0,
                light_intensity: 0,
                light_radius: 0,
                light_rgb: [0; 3],
                texture: 0,
                map_position: [0; 3],
                angles: [0; 3],
            });
            actor
        };
        let bindings = retained_actor_bindings(
            1,
            &[map_actor(), map_actor()],
            2,
            &[map_actor(), map_actor()],
        );
        assert_eq!(bindings.len(), 2);
        assert!(bindings.iter().all(|(old, new)| old.index == new.index));
    }
}
