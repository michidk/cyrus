//! Construct a fresh registry from validated script definitions and shell templates.
use super::*;

impl ScriptWorld {
    /// Build logical actors in authored order under a caller-assigned generation.
    pub fn prepare(scripts: &Scripts, generation: u64) -> Result<Self> {
        Self::prepare_with_shells(scripts, generation, &scripts.shells)
    }

    pub(super) fn prepare_with_shells(
        scripts: &Scripts,
        generation: u64,
        shells: &[String],
    ) -> Result<Self> {
        scripts.validate()?;
        let programs: BTreeMap<_, _> = scripts
            .actors
            .iter()
            .map(|(name, actor)| (name.as_str(), Arc::new(actor.program.clone())))
            .collect();
        let mut task_calls = BTreeMap::new();
        for actor in scripts.actors.values() {
            for (&instruction, step) in &actor.program.steps {
                if let Operation::Call { call } | Operation::ObjectCall { call } = &step.operation {
                    let key = (CodeOrigin(actor.code_origin), instruction);
                    if let Some(existing) = task_calls.insert(key, call.clone()) {
                        anyhow::ensure!(
                            existing == *call,
                            "world {}: aliased script call differs at origin {} instruction {instruction}",
                            scripts.world,
                            actor.code_origin
                        );
                    }
                }
            }
        }
        let shell_templates: BTreeMap<String, ShellTemplate> = scripts
            .actors
            .iter()
            .filter_map(|(name, actor)| {
                Some((
                    name.clone(),
                    ShellTemplate {
                        program: Arc::clone(&programs[name.as_str()]),
                        code_origin: actor.code_origin,
                        locals: actor.instance_variables.first()?.clone(),
                        namespace: actor.namespace.clone(),
                        native_hook: actor.native_hook.clone(),
                        combat_taunts: actor.combat_taunts.clone(),
                        location_offsets: actor.location_offsets.clone(),
                        attributes: actor.attributes.clone(),
                    },
                ))
            })
            .collect();
        let mut allocations = BTreeMap::<String, usize>::new();
        let mut allocate = |source: ScriptActorSource,
                            runtime_identifier: Option<i16>,
                            index: usize|
         -> Result<ScriptActor> {
            let name = source.name();
            let context = format!(
                "world {} instance {index} actor {name} script",
                scripts.world
            );
            let metadata = scripts.actors.get(name);
            let result = (|| {
                let actor = metadata.context("program absent")?;
                let allocated = allocations.entry(name.to_owned()).or_default();
                let locals = actor
                    .instance_variables
                    .get(*allocated)
                    .context("authored instance allocation exceeded")?
                    .clone();
                *allocated += 1;
                Runtime::from_shared(
                    Arc::clone(&programs[name]),
                    CodeOrigin(actor.code_origin),
                    locals,
                    context.clone(),
                )
            })();
            let (runtime, unavailable) = match result {
                Ok(runtime) => (Some(runtime), None),
                Err(error) => (None, Some(format!("{context}: {error:#}"))),
            };
            let control = match &source {
                ScriptActorSource::Map(placement)
                    if !placement.object_type.has_separate_record() =>
                {
                    Some(ActorControlState::default())
                }
                ScriptActorSource::Player
                | ScriptActorSource::AlternatePlayer
                | ScriptActorSource::Camera => Some(ActorControlState::default()),
                _ => None,
            };
            let separate = matches!(&source, ScriptActorSource::Map(placement) if placement.object_type.has_separate_record());
            let light = match &source {
                ScriptActorSource::Map(placement)
                    if placement.object_type == PlacementType::COLOURED_LIGHT =>
                {
                    Some(light::LightState::authored(placement))
                }
                // A type-four object gets the same record with the placement's intensity and
                // radius; its starting colour is unavailable to scripted dimming.
                ScriptActorSource::Map(placement)
                    if placement.object_type == PlacementType::LIGHT =>
                {
                    Some(light::LightState {
                        rgb: [0; 3],
                        ..light::LightState::authored(placement)
                    })
                }
                _ => None,
            };
            // A type-three placement gets an enabled flat record showing the placement's texture.
            let flat = match &source {
                ScriptActorSource::Map(placement)
                    if placement.object_type == PlacementType::FLAT =>
                {
                    Some(flat::FlatState::placed(placement.texture as u16))
                }
                _ => None,
            };
            let pool_offsets = metadata
                .and_then(|actor| actor.pool_offsets)
                .map(|offsets| {
                    let ordinal = allocations
                        .get(name)
                        .copied()
                        .and_then(|n| n.checked_sub(1))
                        .context("script pool instance allocation unavailable")?;
                    offsets.for_instance(
                        ordinal,
                        metadata.map_or(0, |actor| actor.program.variables.len()),
                    )
                })
                .transpose()
                .with_context(|| format!("{context}: pool binding"))?;
            Ok(ScriptActor {
                light,
                flat,
                message_read: 0,
                broadcast_index: 0,
                surface: (control.is_some()
                    || matches!(
                        &source,
                        ScriptActorSource::Player | ScriptActorSource::AlternatePlayer
                    ))
                .then_some(Surface::UNKNOWN),
                source,
                control,
                runtime_identifier,
                namespace: metadata.and_then(|actor| actor.namespace.clone()),
                native_hook: metadata.and_then(|actor| actor.native_hook.clone()),
                combat_taunts: metadata
                    .map(|actor| actor.combat_taunts.clone())
                    .unwrap_or_default(),
                runtime,
                pool_offsets,
                created_retired: false,
                unavailable,
                location_offsets: metadata
                    .map(|actor| actor.location_offsets.clone())
                    .unwrap_or_default(),
                tasks: Default::default(),
                native_commands: Default::default(),
                unprepared_animation_default: 0,
                animation: None,
                model: Default::default(),
                collision: None,
                player_movement: None,
                animation_failure: None,
                update_failure: None,
                attributes: (!separate)
                    .then_some(metadata)
                    .flatten()
                    .map(|actor| actor.attributes.clone())
                    .unwrap_or_default(),
            })
        };
        let mut counter = scripts.actor_pool_capacity.wrapping_add(3);
        let mut actors = Vec::new();
        for (index, placement) in scripts.instances.iter().enumerate() {
            let identifier = if placement.object_type.has_separate_record() {
                None
            } else {
                if placement.active != 0 {
                    counter = counter.wrapping_add(1);
                }
                counter = counter.wrapping_add(1);
                Some(counter as i16)
            };
            actors.push(allocate(
                ScriptActorSource::Map(placement.clone()),
                identifier,
                index,
            )?);
        }
        // Shell scripts exist before the standalone roles; the original prepends each record to its
        // list, so they run newest first (see `update_shells`).
        for name in shells {
            let index = actors.len();
            actors.push(ScriptActor::shell(
                scripts.world,
                index,
                name,
                shell_templates.get(name),
            ));
        }
        for (name, source, identifier) in [
            ("CYRUS", ScriptActorSource::Player, 1),
            ("GREMLIN", ScriptActorSource::AlternatePlayer, 1),
            ("CAMERA", ScriptActorSource::Camera, 2),
        ] {
            if scripts.actors.contains_key(name) {
                let index = actors.len();
                actors.push(allocate(source, Some(identifier), index)?);
            }
        }
        let mut names = BTreeMap::new();
        for (index, actor) in actors.iter().enumerate() {
            if let Some(identifier) = actor
                .runtime_identifier
                .filter(|_| actor.namespace.is_some())
            {
                names.entry(identifier).or_insert(index);
            }
        }
        let mut globals = super::super::GameplayGlobals::default();
        globals.prepare_dialogue(&scripts.dialogue)?;
        globals.group_sync.register_actors(&actors);
        let actor_id = |source: fn(&ScriptActorSource) -> bool| {
            actors
                .iter()
                .position(|actor| source(&actor.source))
                .map(|index| ScriptActorId { generation, index })
        };
        let camera = actor_id(|source| matches!(source, ScriptActorSource::Player))
            .zip(actor_id(|source| {
                matches!(source, ScriptActorSource::Camera)
            }))
            .map(|(player, camera)| {
                super::super::camera::CameraState::new(
                    &scripts.camera,
                    player,
                    camera,
                    actors[player.index].attributes[Attribute::PlayerType],
                )
                .with_context(|| format!("world {} camera initialization", scripts.world))
            })
            .transpose()?;
        Ok(Self {
            authored_pool: authored_pool::AuthoredPool::initialized(scripts).ok(),
            map_updates: Default::default(),
            updates: scripts.updates,
            animation_strict: None,
            player_distance_override: scripts.player_distance_override,
            world: scripts.world,
            content_id: scripts.content_id.clone(),
            generation,
            flag_state: super::super::flags::Flags::prepare(&scripts.definition)
                .with_context(|| format!("world {} global flag initialization", scripts.world))?,
            flags: scripts
                .definition
                .flags
                .iter()
                .map(|flag| flag.initial_value)
                .collect(),
            actors,
            shell_templates,
            task_calls,
            routed_caller: None,
            player_tuning: Default::default(),
            player_requests: Default::default(),
            player_tempo: (1.0, 0.0),
            native_watch: BTreeSet::new(),
            native_calls: Vec::new(),
            damage: Default::default(),
            defence_pacing: Default::default(),
            lifecycle: Default::default(),
            weapons: scripts.weapons.clone(),
            torches: scripts.torches.clone(),
            combat_attacks: scripts.combat_attacks.clone(),
            combat_defenses: scripts.combat_defenses.clone(),
            in_combat_threshold: scripts.in_combat_threshold,
            lineup_distance: scripts.lineup_distance,
            view_distance: scripts.view_distance,
            consumed_letters: 0,
            texture_frames: scripts.texture_frames.clone(),
            non_engaged_spacing: scripts.non_engaged_spacing,
            combat_clank_effects: scripts.combat_clank_effects,
            node_timer: scripts.node_timer,
            references: scripts.definition.references.clone(),
            names,
            actor_lists: None,
            markers: None,
            walk_nodes: None,
            next_combat_index: 0,
            ordinary_prepared: false,
            ordinary_updates: 0,
            selected_wall_contacts: Default::default(),
            actor_prelighting: None,
            retained_candidates: Default::default(),
            display_attachments: Vec::new(),
            surface_veto: None,
            pending_surface_transitions: Vec::new(),
            rolled_back: false,
            ground_bypass_toggle: false,
            camera: camera::WorldCamera {
                state: camera,
                glide: scripts.camera.glide.into(),
                limits: scripts.camera.limits,
                settings: scripts.camera.clone(),
                insert_flag: false,
                follow_heading: None,
            },
            standing_height: None,
            gxa_overlay: None,
            pending_player_placement: None,
            effects: None,
            ropes: Vec::new(),
            player_rope: Default::default(),
            model_admission: None,
            spatial: None,
            activation: Default::default(),
            globals,
        })
    }
}
