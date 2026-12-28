//! Read-only inspection of the script world for the control port and tests.
use super::*;

impl ScriptWorld {
    /// Bounded diagnostics carry logical state, never installed bytecode.
    pub fn inspect(&self, offset: usize, limit: usize) -> serde_json::Value {
        serde_json::json!({
            "world": self.world, "generation": self.generation, "content_id": self.content_id, "total": self.actors.len(),
            "activation": self.activation, "globals": self.globals,
            "actors": self.actors.iter().enumerate().skip(offset).take(limit.min(64)).map(|(index, actor)| serde_json::json!({
                "id": ScriptActorId { generation: self.generation, index }, "name": actor.name(),
                "source": actor.source.label(), "runtime_identifier": actor.runtime_identifier, "broadcast_index": actor.broadcast_index,
                "object_id": actor.placement().map(|placement| placement.object_id), "unavailable": actor.unavailable,
                "main": actor.runtime.as_ref().and_then(|runtime| runtime.program_counter(Thread::Main)),
                "interrupt": actor.runtime.as_ref().and_then(|runtime| runtime.program_counter(Thread::Interrupt)),
                "locals": actor.runtime.as_ref().map(|runtime| runtime.variables()),
                "attributes": actor.attributes,
                "control": actor.control, "surface": actor.surface,
                "combat_pacing": self.observed.defence_pacing.get(&index),
                "spatial": self.spatial.as_ref().and_then(|spatial| spatial.actor(index).ok()),
                "animation": actor.animation.as_ref().map(|animation| serde_json::json!({
                    "current_group": animation.playback.current_group(),
                    "default_group": animation.playback.default_group(),
                    "command_frame": animation.playback.record_field(cyrus_world::animation::PlaybackField::Frame).ok(),
                    "speed_count": animation.playback.record_field(cyrus_world::animation::PlaybackField::SpeedCount).ok(),
                    "real_frame": animation.playback.record_field(cyrus_world::animation::PlaybackField::RealFrame).ok(),
                    "pending_group": animation.playback.pending_group(),
                    "frame": animation.frame,
                })),
                "weapon": actor.model.weapon.as_ref().map(|weapon| serde_json::json!({
                    "item": weapon.item, "model": weapon.model, "position": weapon.geometry.position,
                    "retained_point": weapon.geometry.retained_point,
                    "retained_angles": weapon.geometry.retained_angles, "endpoints": weapon.endpoints,
                })),
                "tasks": actor.runtime.as_ref().map(|runtime| runtime.active_tasks()),
                "task_slots": actor.runtime.as_ref().map(|runtime| {
                    runtime
                        .task_slots()
                        .into_iter()
                        .map(|(instruction, object_call, blocking, paused, counter)| {
                            serde_json::json!({
                                "instruction": instruction,
                                "object_call": object_call,
                                "blocking": blocking,
                                "paused": paused,
                                "counter": counter,
                            })
                        })
                        .collect::<Vec<_>>()
                }),
                "failure": actor.failure(),
            })).collect::<Vec<_>>()
        })
    }
    /// Bounded identity, health and position diagnostics without VM/task serialization.
    pub fn inspect_summary(&self, offset: usize, limit: usize) -> serde_json::Value {
        serde_json::json!({
            "world": self.world,
            "generation": self.generation,
            "total": self.actors.len(),
            "actors": self.actors.iter().enumerate().skip(offset).take(limit.min(64)).map(|(index, actor)| {
                let position = self.spatial.as_ref().and_then(|spatial| spatial.actor(index).ok()).map(|pose| pose.local.position);
                serde_json::json!({
                    "id": ScriptActorId { generation: self.generation, index },
                    "name": actor.name(),
                    "object_id": actor.placement().map(|placement| placement.object_id),
                    "health": actor.attributes[Attribute::Health],
                    "position": position,
                })
            }).collect::<Vec<_>>()
        })
    }
    /// What a read-only observer such as a mod may know of each actor, in actor order.
    pub fn actor_facts(&self) -> impl Iterator<Item = ActorFact<'_>> + '_ {
        self.actors
            .iter()
            .enumerate()
            .map(|(index, actor)| ActorFact {
                name: actor.name(),
                position: self
                    .spatial
                    .as_ref()
                    .and_then(|spatial| spatial.actor(index).ok())
                    .map(|pose| pose.local.position),
                health: actor.attributes[Attribute::Health],
                hidden: actor.control.as_ref().is_some_and(|control| control.hidden),
            })
    }
}
