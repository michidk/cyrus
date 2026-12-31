//! Combat table lookups, combat and broadcast messages, and map combat maintenance.
use super::*;

impl ScriptWorld {
    /// Resolve a retained zero-based actor attack slot against the shared installed table.
    /// Empty authored slots return `None`; missing initialization or definitions are errors.
    pub fn combat_attack(
        &self,
        id: ScriptActorId,
        slot: usize,
    ) -> Result<Option<&cyrus_assets::script::combat::Attack>> {
        let actor = &self.actors[self.resolve(id)?];
        let context = || format!("world {} actor {} attack slot {slot}", self.world, id.index);
        let combat = actor
            .control
            .as_ref()
            .and_then(|control| control.combat.as_ref())
            .with_context(|| format!("{}: combat uninitialized", context()))?;
        let index = combat
            .attack_indices
            .get(slot)
            .with_context(|| format!("{}: slot outside authored list", context()))?;
        index
            .map(|index| {
                self.combat
                    .attacks
                    .get(usize::from(index))
                    .with_context(|| {
                        format!("{}: attack{index:02} definition unavailable", context())
                    })
            })
            .transpose()
    }

    /// Prepare a defence pick from this receiver's authored attack slot, not its
    /// separate four-entry defence table. Omitted first-motion inputs reject explicitly.
    pub fn combat_defence_candidate(
        &self,
        id: ScriptActorId,
        slot: usize,
    ) -> Result<Option<super::super::decision::DefenceCandidate>> {
        let Some(attack) = self.combat_attack(id, slot)? else {
            return Ok(None);
        };
        let context = || {
            format!(
                "world {} actor {} defence pick attack slot {slot}",
                self.world, id.index
            )
        };
        let motion = attack
            .motions
            .first()
            .with_context(|| format!("{}: first motion unavailable", context()))?;
        Ok(Some(super::super::decision::DefenceCandidate {
            min_range: motion.min_range,
            max_range: motion.max_range,
            near_timing: motion.first_collide_frame,
            counter_attack: motion
                .defense
                .with_context(|| format!("{}: counter-attack reference unavailable", context()))?,
        }))
    }

    /// Send an addressed combat message using the receiver's authored class.
    /// A zero code has no effect; nonzero messages require live logical identities.
    pub fn send_combat_message(
        &mut self,
        sender: ScriptActorId,
        receiver: ScriptActorId,
        code: super::super::CombatMessageCode,
    ) -> Result<()> {
        if code == super::super::CombatMessageCode::NONE {
            return Ok(());
        }
        self.resolve(sender)?;
        let index = self.resolve(receiver)?;
        self.globals.combat_messages.send(
            self.actors[index].attributes[Attribute::MessGroup],
            super::super::CombatMessage {
                sender,
                receiver: Some(receiver),
                code,
            },
        );
        Ok(())
    }

    /// `SendBroadcast`: append an entry with no recipient to channel zero, the queue every
    /// receiver's broadcast selection reads. A zero value has no effect.
    pub fn send_broadcast(
        &mut self,
        sender: ScriptActorId,
        code: super::super::CombatMessageCode,
    ) -> Result<()> {
        if code == super::super::CombatMessageCode::NONE {
            return Ok(());
        }
        self.resolve(sender)?;
        self.globals.combat_messages.send(
            0,
            super::super::CombatMessage {
                sender,
                receiver: None,
                code,
            },
        );
        Ok(())
    }

    /// Peek one addressed message without changing its retained read cursor.
    pub fn peek_combat_message(
        &self,
        actor: ScriptActorId,
    ) -> Result<Option<super::super::CombatMessage>> {
        let index = self.resolve(actor)?;
        let receiver = &self.actors[index];
        self.globals.combat_messages.peek(
            receiver.attributes[Attribute::MessGroup],
            actor,
            receiver.message_read,
        )
    }

    /// The entry the actor's retained class cursor selects; see
    /// [`super::super::CombatMessages::selected_entry`].
    pub fn selected_message_entry(
        &self,
        actor: ScriptActorId,
    ) -> Result<Option<Option<ScriptActorId>>> {
        let index = self.resolve(actor)?;
        let receiver = &self.actors[index];
        self.globals.combat_messages.selected_entry(
            receiver.attributes[Attribute::MessGroup],
            receiver.message_read,
        )
    }

    /// The sender of the message the actor's retained class cursor selects, if any.
    pub fn selected_message_sender(&self, actor: ScriptActorId) -> Result<Option<ScriptActorId>> {
        Ok(self.selected_message_entry(actor)?.flatten())
    }

    /// The broadcast entry the actor's retained selection picks in channel zero. The outer `None`
    /// is no selection; the inner `None` is a selected slot never written (null sender). The
    /// reference is returned as stored, not checked against the live world.
    pub fn selected_broadcast_entry(
        &self,
        actor: ScriptActorId,
    ) -> Result<Option<Option<ScriptActorId>>> {
        let index = self.resolve(actor)?;
        self.globals
            .combat_messages
            .selected_entry(0, self.actors[index].broadcast_index)
    }

    /// The sender of the selected broadcast entry, if any.
    pub fn selected_broadcast_sender(&self, actor: ScriptActorId) -> Result<Option<ScriptActorId>> {
        Ok(self.selected_broadcast_entry(actor)?.flatten())
    }

    /// `ReplySender(value)`: unless the value is zero, nothing is selected, or the selected sender
    /// is null or the receiver itself, write one entry (sender the receiver, recipient the
    /// selected message's sender, the value) on the receiver's own class channel. The receiver's
    /// selection is unchanged.
    pub fn reply_to_message_sender(&mut self, actor: ScriptActorId, value: i32) -> Result<()> {
        if value == 0 {
            return Ok(());
        }
        let Some(Some(sender)) = self.selected_message_entry(actor)? else {
            return Ok(());
        };
        if sender == actor {
            return Ok(());
        }
        let class = self.actors[self.resolve(actor)?].attributes[Attribute::MessGroup];
        self.globals.combat_messages.send(
            class,
            super::super::CombatMessage {
                sender: actor,
                receiver: Some(sender),
                code: value.into(),
            },
        );
        Ok(())
    }

    /// `ReplyBroadcastSender(value)`: unless the value is zero, no broadcast is selected, or the
    /// selected sender is null or the receiver itself, write one entry on channel zero (sender the
    /// receiver, recipient the selected broadcast's sender, the value). The receiver's own
    /// broadcast selection is unchanged.
    pub fn reply_to_broadcast_sender(&mut self, actor: ScriptActorId, value: i32) -> Result<()> {
        if value == 0 {
            return Ok(());
        }
        let Some(Some(sender)) = self.selected_broadcast_entry(actor)? else {
            return Ok(());
        };
        if sender == actor {
            return Ok(());
        }
        self.globals.combat_messages.send(
            0,
            super::super::CombatMessage {
                sender: actor,
                receiver: Some(sender),
                code: value.into(),
            },
        );
        Ok(())
    }

    /// `ReceiveMessage`: see [`super::super::CombatMessages::receive`].
    pub fn receive_message(&mut self, actor: ScriptActorId) -> Result<i32> {
        let index = self.resolve(actor)?;
        let class = self.actors[index].attributes[Attribute::MessGroup];
        let receiver = &mut self.actors[index];
        self.globals
            .combat_messages
            .receive(class, actor, &mut receiver.message_read)
    }

    /// `ReceiveBroadcast`: the `ReceiveMessage` skip and admission rule over channel zero, driven by
    /// the actor's broadcast selection instead of its class-message cursor.
    pub fn receive_broadcast(&mut self, actor: ScriptActorId) -> Result<i32> {
        let index = self.resolve(actor)?;
        let receiver = &mut self.actors[index];
        self.globals
            .combat_messages
            .receive(0, actor, &mut receiver.broadcast_index)
    }

    /// `DeleteMessage`: move the actor's selection to the next entry of its class queue. With no
    /// selection (cursor at the write index) nothing changes. Otherwise the cursor increments and
    /// wraps to zero at the queue's entry count; no entry is released.
    pub fn advance_message_selection(&mut self, actor: ScriptActorId) -> Result<()> {
        let index = self.resolve(actor)?;
        let class = self.actors[index].attributes[Attribute::MessGroup];
        let read = self.actors[index].message_read;
        if self
            .globals
            .combat_messages
            .selected_entry(class, read)?
            .is_none()
        {
            return Ok(());
        }
        self.actors[index].message_read = super::super::CombatMessages::next_selection(read);
        Ok(())
    }

    /// Consume one addressed message using the actor's retained class cursor.
    /// This is message transport; combat effects belong to the maintenance stage.
    pub fn consume_combat_message(
        &mut self,
        actor: ScriptActorId,
    ) -> Result<Option<super::super::CombatMessage>> {
        let index = self.resolve(actor)?;
        let receiver = &mut self.actors[index];
        self.globals.combat_messages.consume(
            receiver.attributes[Attribute::MessGroup],
            actor,
            &mut receiver.message_read,
        )
    }

    /// Maintain an admitted ordinary combat record using shared nominal ticks.
    /// Perception and nonplayer decisions use live query owners and synchronous services.
    /// Damage, selected-player phases and remaining attack maintenance retain guards.
    /// The owner supplies the selected player's drawing/sheathing and shell gates,
    /// and the session random stream for routed point-facing delays.
    pub fn maintain_map_combat(
        &mut self,
        id: ScriptActorId,
        ticks: u32,
        player_weapon_transition: bool,
        inputs: ScriptInputs<'_>,
        mut random: Option<&mut cyrus_game::random::EngineRandom>,
        sounds: &mut dyn FnMut(ScriptActorId, super::super::ScriptSound) -> Result<()>,
    ) -> Result<()> {
        let index = self.resolve(id)?;
        anyhow::ensure!(
            self.actors[index].placement().is_some()
                || self.actors[index].restored_cell_owner()
                || self.selected_player_index() == Some(index),
            "ordinary combat requires a map actor, restored creation or selected player"
        );
        let shell_execution = inputs
            .shell_execution
            .or_else(|| inputs.activation.map(|input| input.shell_execution))
            .unwrap_or(false);
        if shell_execution {
            return Ok(());
        }
        let control = self.actors[index]
            .control
            .as_ref()
            .context("ordinary combat control unavailable")?;
        if control.combat.is_none() {
            return Ok(());
        }
        let inputs = self.recorded_combat_inputs(id, inputs, random.as_deref())?;
        let actor = &self.actors[index];
        let control = actor.control.as_ref().expect("admitted combat control");
        let selected = self.selected_player_index() == Some(index);
        if selected
            && self
                .globals
                .selected_combat_inhibition
                .context("selected-player combat entry inhibition unavailable")?
                != 0
        {
            return Ok(());
        }
        if !selected && control.ai_type == AiType::DEAD {
            return Ok(());
        }
        if !selected
            && actor.attributes[Attribute::NoNodeCombat] == 0
            && control.combat.as_ref().is_some_and(|combat| {
                combat.flags.contains(CombatFlags::STANCE) && combat.target.is_some()
            })
        {
            let player = self
                .selected_player_index()
                .context("perception selected player unavailable")?;
            self.maintain_combat_perception(
                id,
                self.id(player)?,
                ticks,
                inputs,
                random.as_deref_mut(),
                sounds,
            )?;
        }
        self.actors[index].attributes[Attribute::Collide] =
            self.actors[index].attributes[Attribute::ReservedCollide];
        let selected_player = self.selected_player_index().map(|index| ScriptActorId {
            generation: self.generation,
            index,
        });
        self.process_combat_message_with_services(
            id,
            selected_player,
            inputs,
            random.as_deref_mut(),
            sounds,
        )?;
        if !selected
            && self.actors[index]
                .control
                .as_ref()
                .expect("admitted control")
                .ai_type
                == AiType::COMBAT
        {
            self.run_ordinary_combat_decision(
                id,
                selected_player.context("combat decision selected player unavailable")?,
                inputs,
                random
                    .as_deref_mut()
                    .context("combat decision random owner unavailable")?,
                sounds,
            )?;
        }
        if selected {
            let phase = self.actors[index]
                .control
                .as_ref()
                .and_then(|control| control.combat.as_ref())
                .map(|combat| combat.decision.attack_state)
                .expect("admitted combat");
            if phase.is_idle() {
                let combat = self.actors[index]
                    .control
                    .as_mut()
                    .and_then(|control| control.combat.as_mut())
                    .expect("admitted combat");
                if combat.action != CombatControlState::SINGLE_ACTION {
                    combat.action = CombatControlState::NO_ACTION;
                    combat.retained_action_indices = [-1; 2];
                }
                // Both maintenance helpers with action -1 are inert in phase zero.
            } else {
                // The defence executor, then the attack executor, both cleaning up.
                let clock = inputs
                    .clock
                    .combat_clock_sample
                    .context("selected combat BIOS-clock sample unavailable")?
                    as i32;
                let random = random
                    .as_deref_mut()
                    .context("selected combat random owner unavailable")?;
                if !self.execute_combat_defence(id, -1, clock, inputs, random, sounds)? {
                    self.execute_combat_attack(id, -1, inputs, sounds)?;
                }
            }
        }
        let control = self.actors[index]
            .control
            .as_mut()
            .expect("admitted control");
        let combat = control.combat.as_mut().expect("admitted combat");
        if !player_weapon_transition {
            if combat.cooldown != 0 {
                combat.cooldown = combat.cooldown.saturating_sub(ticks);
            } else if combat.action != CombatControlState::NO_ACTION {
                if (0..=6).contains(&combat.action) {
                    if self.combat_attack_window(id)? {
                        self.actors[index]
                            .control
                            .as_mut()
                            .expect("admitted control")
                            .combat
                            .as_mut()
                            .expect("admitted combat")
                            .flags
                            .insert(CombatFlags::CONTACT_TESTED);
                        self.process_combat_attack_candidates(
                            id,
                            inputs,
                            random.context("attack candidate random owner unavailable")?,
                            sounds,
                        )?;
                    }
                } else {
                    combat.action = CombatControlState::NO_ACTION;
                }
            }
        }
        Ok(())
    }
}
