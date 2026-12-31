//! Native task continuations validate against saved VM calls without execution.
#[cfg(feature = "original-save-import")]
use super::{Lookup, Speech};
use super::{NativeTasks, Task};
use anyhow::{Context, Result, ensure};
use cyrus_soup::{Native, persistence::Snapshot, program::CallKind};
use cyrus_world::animation::ActorAnimation;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Actor-owned native continuations, separate from the VM's timing and slots.
/// Save only with the matching actor/world and VM snapshot outside the install.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NativeTasksSnapshot {
    version: u32,
    next: u64,
    tasks: Vec<SavedTask>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedTask {
    token: u64,
    state: Task,
}

/// Restored service owners used by native continuations.
///
/// The host must validate actor/world generation and restore matching animation,
/// dialogue and audio state before supplying these references. Channel mappings
/// bind saved sample slots to slots already owned by that restored audio owner.
/// This constructor checks mapping shape, not playback ownership or asset readiness.
#[derive(Default)]
pub struct NativeTaskBindings<'a> {
    pub animation: Option<&'a ActorAnimation>,
    pub dialogue: Option<&'a crate::script::DialogueState>,
    pub ambient_channels: Option<&'a BTreeMap<u8, u8>>,
}

impl NativeTasks {
    pub(in crate::script) fn validate_actor_references(
        &self,
        mut validate: impl FnMut(u32) -> Result<()>,
    ) -> Result<()> {
        for (&token, state) in &self.tasks {
            let (name, index) = match state {
                Task::LineUp {
                    reference: Some(index),
                    ..
                } => (Native::PlayerLineUp, *index),
                Task::ReceiverLineUp {
                    reference: Some(index),
                    ..
                } => (Native::LineUp, *index),
                _ => continue,
            };
            validate(index)
                .with_context(|| format!("native {name} token {token} reference {index}"))?;
        }
        Ok(())
    }

    /// Construct original native task records without starting or polling calls.
    ///
    /// Supports handlers whose persistent state lives entirely in the imported
    /// VM slots, invocation words and separately bound receiver services. No
    /// native baseline is consulted. A handler needing additional native state
    /// rejects the whole candidate until that state has an original binding.
    /// This is not session admission: the host must restore invocation words,
    /// receiver/navigation and shared service owners before publishing anything.
    #[cfg(feature = "original-save-import")]
    pub fn from_original(vm: &Snapshot, bindings: NativeTaskBindings<'_>) -> Result<Self> {
        Self::prepare_original(vm, None, bindings)
    }

    /// Restore spatial, animation-phase and speech continuations from saved words.
    ///
    /// The map must contain exactly one entry for each active VM token, including
    /// paused tasks. Word order follows preservation's published task-slot view.
    /// No receiver pose, service state or live session is changed on failure.
    #[cfg(feature = "original-save-import")]
    pub fn from_original_with_words(
        vm: &Snapshot,
        words: &BTreeMap<u64, [u32; 4]>,
        bindings: NativeTaskBindings<'_>,
    ) -> Result<Self> {
        Self::prepare_original(vm, Some(words), bindings)
    }

    #[cfg(feature = "original-save-import")]
    fn prepare_original(
        vm: &Snapshot,
        words: Option<&BTreeMap<u64, [u32; 4]>>,
        bindings: NativeTaskBindings<'_>,
    ) -> Result<Self> {
        let mut tasks = Vec::new();
        let mut tokens = BTreeMap::new();
        let mut next = 0;
        let calls = vm.task_calls().context("original native task sources")?;
        if let Some(words) = words {
            ensure!(
                words.len() == calls.len(),
                "original native word owner count differs from VM tasks"
            );
        }
        for call in calls {
            let retained = words
                .map(|words| {
                    words.get(&call.token).with_context(|| {
                        format!(
                            "original native {} token {} words absent",
                            call.call.function, call.token
                        )
                    })
                })
                .transpose()?;
            let state = match call.call.function {
                Native::Wait => Task::Duration,
                Native::WaitOnTasks => Task::Tasks,
                Native::WaitNonMulti => Task::Blocking,
                Native::MoveMarker => Task::MoveMarker,
                Native::MoveLocation => Task::MoveLocation,
                Native::MovePosition => Task::MovePosition,
                Native::MoveNodeMarker => Task::MoveNodeMarker,
                Native::MoveNodeLocation => Task::MoveNodeLocation,
                Native::MoveNodePosition => Task::MoveNodePosition,
                Native::MoveToLocation => Task::Location,
                Native::MoveToMarker => Task::Marker,
                Native::FacePlayer => Task::FacePlayer,
                Native::WalkForward => Task::WalkForward,
                Native::ShowObjLoc => {
                    let &[counter, _, _, _] = retained.with_context(|| {
                        format!(
                            "original showObjLoc token {} requires saved words",
                            call.token
                        )
                    })?;
                    Task::ShowLocation {
                        command: crate::script::camera::LocationCommand::ObjectLoc,
                        counter,
                    }
                }
                Native::WanderToLocation => {
                    let &[_, speed, _, phase] = retained.with_context(|| {
                        format!(
                            "original WanderToLocation token {} requires saved words",
                            call.token
                        )
                    })?;
                    Task::WanderLocation {
                        started: phase as u16 != 0,
                        speed: speed as i32,
                    }
                }
                Native::PlayAnimation => Task::AnimationRequest,
                // World load rebuilds group and user channels with zero posts and cleared releases;
                // the save holds no channel tables, so the task posts again when next invoked.
                Native::SyncWithGroup => Task::GroupSync,
                Native::SyncWithUser => Task::UserSync,
                // Each flight step reads only the receiver's pose, attributes and parent.
                Native::ProjectileAI => Task::Projectile,
                Native::PushAnimation | Native::PushControlAnimation => {
                    let &[started, second, third, fourth] = retained.with_context(|| {
                        format!(
                            "original {} token {} requires saved words",
                            call.call.function, call.token
                        )
                    })?;
                    ensure!(
                        started <= 1 && second == 0 && third == 0 && fourth == 0,
                        "original {} token {} has unsupported phase words",
                        call.call.function,
                        call.token
                    );
                    let animation = bindings
                        .animation
                        .context("original animation receiver unavailable")?;
                    // The task re-evaluates its group operand before using this cache.
                    // Its phase belongs to the slot; playback belongs to the receiver.
                    let group = animation
                        .current_group()
                        .map_or(-1, |group| i32::from(group.index() as i16));
                    if call.call.function == Native::PushAnimation {
                        Task::Animation {
                            group,
                            started: started != 0,
                        }
                    } else {
                        Task::ControlAnimation {
                            group,
                            started: started != 0,
                        }
                    }
                }
                Native::Rtx => {
                    let &[record, sample, third, fourth] = retained.with_context(|| {
                        format!("original RTX token {} requires saved words", call.token)
                    })?;
                    ensure!(
                        third == 0 && fourth == 0 && (sample < 16 || sample == u32::MAX),
                        "original RTX token {} has unsupported retained words",
                        call.token
                    );
                    let dialogue = bindings
                        .dialogue
                        .context("original RTX cleared dialogue owner unavailable")?;
                    dialogue.validate_original_load()?;
                    ensure!(
                        record == u32::MAX
                            || (record as usize) < dialogue.settings().max_dialog_lines as usize,
                        "original RTX token {} record {} exceeds installed dialogue table",
                        call.token,
                        record as i32
                    );
                    Task::SpeakerDialogue(Speech {
                        record: record as i32,
                        sample: (sample != u32::MAX).then_some(sample as u8),
                        // Only an unstarted record with zero elapsed may do its first lookup.
                        lookup: if record == 0 {
                            Lookup::Idle
                        } else {
                            Lookup::Done
                        },
                    })
                }
                Native::RtxAnim => {
                    let &[sample, packed, _, _] = retained.with_context(|| {
                        format!("original rtxAnim token {} requires saved words", call.token)
                    })?;
                    ensure!(
                        sample < 16 || sample == u32::MAX,
                        "original rtxAnim token {} has unsupported sample slot",
                        call.token
                    );
                    let dialogue = bindings
                        .dialogue
                        .context("original rtxAnim cleared dialogue owner unavailable")?;
                    dialogue.validate_original_load()?;
                    let record = u32::from(packed as u16);
                    ensure!(
                        record < dialogue.settings().max_dialog_lines,
                        "original rtxAnim token {} record {record} exceeds installed dialogue table",
                        call.token
                    );
                    let index = packed >> u16::BITS;
                    ensure!(
                        index < 3,
                        "original rtxAnim token {} cycle index {index} exceeds three",
                        call.token
                    );
                    Task::SpeakerAnimation {
                        speech: Speech {
                            record: record as i32,
                            sample: (sample != u32::MAX).then_some(sample as u8),
                            lookup: if packed == 0 {
                                Lookup::Idle
                            } else {
                                Lookup::Done
                            },
                        },
                        index: index as u8,
                        player: false,
                    }
                }
                Native::AmbientSound => {
                    let &[sample, second, third, fourth] = retained.with_context(|| {
                        format!(
                            "original AmbientSound token {} requires saved words",
                            call.token
                        )
                    })?;
                    ensure!(
                        second == 0 && third == 0 && fourth == 0,
                        "original AmbientSound token {} has unsupported retained words",
                        call.token
                    );
                    let channel = if sample == u32::MAX {
                        None
                    } else {
                        ensure!(
                            sample < 16,
                            "original AmbientSound token {} sample {sample} exceeds slots",
                            call.token
                        );
                        Some(sample as u8)
                    };
                    Task::Ambient { channel }
                }
                Native::AmbientRtx => {
                    let &[sample, second, third, fourth] = retained.with_context(|| {
                        format!(
                            "original AmbientRtx token {} requires saved words",
                            call.token
                        )
                    })?;
                    ensure!(
                        (sample < 16 || sample == u32::MAX)
                            && second == 0
                            && third == 0
                            && fourth == 0,
                        "original AmbientRtx token {} has unsupported retained words",
                        call.token
                    );
                    bindings
                        .dialogue
                        .context("original AmbientRtx cleared dialogue owner unavailable")?
                        .validate_original_load()?;
                    Task::AmbientRtx {
                        slot: None,
                        lookup: Lookup::Pending,
                    }
                }
                Native::MoveByAxis
                | Native::MoveObjectAxis
                | Native::RotateByAxis
                | Native::RotateToAxis => {
                    let &[first, second, third, fourth] = retained.with_context(|| {
                        format!(
                            "original native {} token {} requires saved words",
                            call.call.function, call.token
                        )
                    })?;
                    ensure!(
                        third == 0
                            && fourth == 0
                            && (call.call.function != Native::MoveByAxis || second == 0),
                        "original native {} token {} has unsupported retained words",
                        call.call.function,
                        call.token
                    );
                    match call.call.function {
                        Native::MoveByAxis => Task::Movement {
                            target: first as i32,
                        },
                        Native::MoveObjectAxis => Task::ObjectMovement {
                            target: first as i32,
                            traveled: second as i32,
                        },
                        Native::RotateByAxis => Task::Rotation {
                            target: first as i32,
                            accumulator: second as i32,
                        },
                        Native::RotateToAxis => Task::AbsoluteRotation {
                            movement: first as i32,
                            accumulator: second as i32,
                        },
                        _ => anyhow::bail!(
                            "unsupported original spatial task {}",
                            call.call.function
                        ),
                    }
                }
                function => anyhow::bail!(
                    "original native task {function} token {} requires an explicit native-state binding",
                    call.token
                ),
            };
            next = next.max(call.token);
            tokens.insert(call.token, call.token);
            tasks.push(SavedTask {
                token: call.token,
                state,
            });
        }
        Self::from_snapshot(
            NativeTasksSnapshot {
                version: 1,
                next,
                tasks,
            },
            vm,
            &tokens,
            bindings,
        )
    }

    /// Capture exact native variants and continuation fields without polling.
    pub fn snapshot(&self) -> NativeTasksSnapshot {
        NativeTasksSnapshot {
            version: 1,
            next: self.next,
            tasks: self
                .tasks
                .iter()
                .map(|(&token, &state)| SavedTask { token, state })
                .collect(),
        }
    }

    /// Validate and return replacement native state without calls, cues or polling.
    ///
    /// `tokens` completely and injectively binds saved tokens to new actor-owned
    /// tokens. The VM must come from the same actor/world capture. Its structure
    /// and native-call contracts are checked here; exact installed-source matching
    /// remains `Runtime::from_snapshot`'s responsibility. Commit the replacement
    /// only with the complete validated actor/VM/world candidate and service owners.
    pub fn from_snapshot(
        snapshot: NativeTasksSnapshot,
        vm: &Snapshot,
        tokens: &BTreeMap<u64, u64>,
        bindings: NativeTaskBindings<'_>,
    ) -> Result<Self> {
        ensure!(
            snapshot.version == 1,
            "native task snapshot version {} is unsupported",
            snapshot.version
        );
        let calls = vm.task_calls().context("native task snapshot VM calls")?;
        ensure!(
            snapshot.tasks.len() == calls.len() && tokens.len() == calls.len(),
            "native task snapshot/binding count differs from VM slot count {}",
            calls.len()
        );
        let calls: BTreeMap<_, _> = calls.into_iter().map(|call| (call.token, call)).collect();
        if let Some(channels) = bindings.ambient_channels {
            let mut destinations = BTreeSet::new();
            for (&saved, &restored) in channels {
                ensure!(
                    saved < 16 && restored < 16,
                    "native task ambient channel binding {saved}->{restored} exceeds sample slots"
                );
                ensure!(
                    destinations.insert(restored),
                    "native task ambient channel binding duplicates slot {restored}"
                );
            }
        }
        let mut saved_tokens = BTreeSet::new();
        let mut tasks = BTreeMap::new();
        let mut next = snapshot.next;
        for saved in snapshot.tasks {
            let mut prepare = || -> Result<(u64, Task)> {
                ensure!(
                    saved.token != 0 && saved.token <= snapshot.next,
                    "token {} exceeds saved allocator {} or is zero",
                    saved.token,
                    snapshot.next
                );
                ensure!(
                    saved_tokens.insert(saved.token),
                    "duplicate saved token {}",
                    saved.token
                );
                let call = calls.get(&saved.token).context("VM task token absent")?;
                let (name, arguments, required_kind) = saved.state.contract();
                ensure!(
                    call.call.function == name,
                    "variant {name} differs from VM call {}",
                    call.call.function
                );
                ensure!(
                    call.call.arguments.len() == arguments,
                    "{name} VM call argument count differs from {arguments}"
                );
                ensure!(
                    call.call.kind != CallKind::Function
                        && required_kind.is_none_or(|kind| kind == call.call.kind),
                    "{name} VM call kind is unsupported"
                );
                let token = *tokens.get(&saved.token).context("token rebinding absent")?;
                ensure!(
                    token != 0 && !tasks.contains_key(&token),
                    "restored token {token} is zero or duplicated"
                );
                let mut state = saved.state;
                match &mut state {
                    Task::Ambient {
                        channel: Some(channel),
                    } => {
                        ensure!(
                            *channel < 16,
                            "ambient saved channel {channel} exceeds sample slots"
                        );
                        *channel = *bindings
                            .ambient_channels
                            .context("ambient channel bindings unavailable")?
                            .get(channel)
                            .context("ambient saved channel has no binding")?;
                    }
                    Task::AmbientRtx {
                        slot: Some(slot), ..
                    } => {
                        ensure!(
                            *slot < 16,
                            "AmbientRtx saved sample slot {slot} exceeds sample slots"
                        );
                        *slot = *bindings
                            .ambient_channels
                            .context("ambient channel bindings unavailable")?
                            .get(slot)
                            .context("AmbientRtx saved sample slot has no binding")?;
                    }
                    Task::Dialogue | Task::PlayerDialogue { .. } | Task::SpeakerDialogue(_) => {
                        ensure!(
                            bindings.dialogue.is_some(),
                            "restored dialogue owner unavailable"
                        );
                    }
                    Task::SpeakerAnimation { index, player, .. } => {
                        ensure!(
                            *index < 3,
                            "rtxAnim saved group index {index} exceeds three"
                        );
                        ensure!(
                            bindings.dialogue.is_some(),
                            "restored dialogue owner unavailable"
                        );
                        // RTXpAnim animates the selected player, not the receiver this binds.
                        ensure!(
                            *player || bindings.animation.is_some(),
                            "restored rtxAnim animation owner unavailable"
                        );
                    }
                    Task::AnimationRequest => {
                        ensure!(
                            bindings.animation.is_some(),
                            "restored PlayAnimation request animation owner unavailable"
                        );
                    }
                    Task::AnimationFrame { player: false } => {
                        ensure!(
                            bindings.animation.is_some(),
                            "restored frame-wait animation owner unavailable"
                        );
                    }
                    Task::Animation { group, .. } | Task::ControlAnimation { group, .. } => {
                        ensure!(
                            i16::try_from(*group).is_ok(),
                            "animation group {group} exceeds supported signed range"
                        );
                        ensure!(
                            bindings.animation.is_some(),
                            "restored animation owner unavailable"
                        );
                    }
                    _ => {}
                }
                Ok((token, state))
            };
            let (token, state) =
                prepare().with_context(|| format!("native task snapshot token {}", saved.token))?;
            next = next.max(token);
            tasks.insert(token, state);
        }
        Ok(Self { next, tasks })
    }
}

impl Task {
    fn contract(self) -> (Native, usize, Option<CallKind>) {
        match self {
            Self::ColorFlicker => (Native::FxFlickerDim, 1, Some(CallKind::Multitask)),
            Self::ColorPhase => (Native::FxPhase, 7, Some(CallKind::Multitask)),
            Self::RadiusFlicker => (Native::FxFlickerOnOff, 1, Some(CallKind::Multitask)),
            Self::AnimationRequest => (Native::PlayAnimation, 2, Some(CallKind::Multitask)),
            Self::Dialogue => (Native::WaitOnDialog, 0, Some(CallKind::Task)),
            Self::Menu => (Native::MenuProc, 0, Some(CallKind::Task)),
            Self::AnimationFrame { player: false } => {
                (Native::WaitAnimFrame, 2, Some(CallKind::Task))
            }
            Self::AnimationFrame { player: true } => {
                (Native::WaitPlayerAnimFrame, 2, Some(CallKind::Task))
            }
            Self::PlayerDialogue { .. } => (Native::RTXp, 1, None),
            Self::GroupSync => (Native::SyncWithGroup, 1, Some(CallKind::Task)),
            Self::UserSync => (Native::SyncWithUser, 1, Some(CallKind::Task)),
            Self::SpeakerDialogue(_) => (Native::Rtx, 1, None),
            Self::SpeakerAnimation { player: false, .. } => {
                (Native::RtxAnim, 4, Some(CallKind::Task))
            }
            Self::SpeakerAnimation { player: true, .. } => {
                (Native::RTXpAnim, 4, Some(CallKind::Task))
            }
            Self::ShowPlayer { .. } => (Native::ShowPlayer, 0, Some(CallKind::Task)),
            Self::ShowPlayerPan { .. } => (Native::ShowPlayerPan, 1, Some(CallKind::Task)),
            Self::ObjectPan { command, .. } => (command.native(), 4, None),
            Self::ShowLocation { command, .. } => (command.native(), 3, None),
            Self::Look { .. } => (Native::LookObj, 1, Some(CallKind::Task)),
            Self::LookCyrus { .. } => (Native::LookCyrus, 1, Some(CallKind::Task)),
            Self::ObjectRotation => (Native::ShowObjRot, 4, Some(CallKind::Task)),
            Self::Ambient { .. } => (Native::AmbientSound, 3, Some(CallKind::Multitask)),
            Self::AmbientRtx { .. } => (Native::AmbientRtx, 3, Some(CallKind::Multitask)),
            Self::Movement { .. } => (Native::MoveByAxis, 3, None),
            Self::ObjectMovement { .. } => (Native::MoveObjectAxis, 3, None),
            Self::ScaledMovement { .. } => (Native::SMoveByAxis, 3, None),
            Self::Rotation { .. } => (Native::RotateByAxis, 3, None),
            Self::AbsoluteRotation { .. } => (Native::RotateToAxis, 3, None),
            Self::ScaledRotation { .. } => (Native::SRotateToAxis, 3, None),
            Self::ScaledRelativeRotation { .. } => (Native::SRotateByAxis, 3, None),
            Self::PlayerFace => (Native::PlayerFaceObj, 0, Some(CallKind::Task)),
            Self::PickupLineUp { .. } => (Native::PlayerPickupLineUp, 3, Some(CallKind::Task)),
            Self::ParallelLineUp => (Native::PlayerParallelLineUp, 3, Some(CallKind::Task)),
            Self::Bounce(_) => (Native::BounceObject, 3, Some(CallKind::Task)),
            Self::LineUp { .. } => (Native::PlayerLineUp, 3, Some(CallKind::Task)),
            Self::PlayerFaceTalk => (Native::PlayerFaceTalk, 1, Some(CallKind::Task)),
            Self::ReceiverLineUp { .. } => (Native::LineUp, 3, Some(CallKind::Task)),
            Self::ObjectLineUp => (Native::ObjectLineUp, 3, Some(CallKind::Task)),
            Self::ObjectParallelLineUp => (Native::ObjectParallelLineUp, 3, Some(CallKind::Task)),
            Self::ObjectPickupLineUp { .. } => {
                (Native::ObjectPickupLineUp, 3, Some(CallKind::Task))
            }
            Self::FacePlayer => (Native::FacePlayer, 1, None),
            Self::FaceLocation => (Native::FaceLocation, 2, None),
            Self::FacePlayerInertia => (Native::FacePlayerInertia, 1, None),
            Self::Move => (Native::Move, 4, None),
            Self::Rotate => (Native::Rotate, 4, None),
            Self::ScaledAxisMovement => (Native::SMoveAlongAxis, 3, None),
            Self::ScaledMove => (Native::SMove, 4, None),
            Self::ScaledRotate => (Native::SRotate, 4, None),
            Self::PlayerTilt => (Native::PlayerTilt, 3, Some(CallKind::Multitask)),
            Self::PlayerTiltRevx => (Native::PlayerTiltRevx, 3, Some(CallKind::Multitask)),
            Self::PlayerOffset => (Native::PlayerOffsettask, 3, Some(CallKind::Multitask)),
            Self::DragonBreath => (Native::DragonBreathTask, 0, Some(CallKind::Multitask)),
            Self::Projectile => (Native::ProjectileAI, 0, None),
            Self::FollowPlayer => (Native::TestTask, 1, None),
            Self::MoveMarker => (Native::MoveMarker, 2, None),
            Self::MoveLocation => (Native::MoveLocation, 2, None),
            Self::GotoLocation => (Native::GotoLocation, 1, Some(CallKind::Task)),
            Self::MovePosition => (Native::MovePosition, 4, None),
            Self::MoveNodeMarker => (Native::MoveNodeMarker, 2, None),
            Self::MoveNodeLocation => (Native::MoveNodeLocation, 2, None),
            Self::MoveNodePosition => (Native::MoveNodePosition, 4, None),
            Self::FaceAngle => (Native::FaceAngle, 1, None),
            Self::FacePos => (Native::FacePos, 2, None),
            Self::FaceObject => (Native::FaceObject, 1, None),
            Self::Backward => (Native::MoveBackward, 1, None),
            Self::WalkBackward => (Native::WalkBackward, 1, None),
            Self::Forward => (Native::MoveForward, 1, None),
            Self::WalkForward => (Native::WalkForward, 1, None),
            // Only created synchronously, never stored; it runs `MoveForward`'s step.
            Self::Lunge => (Native::MoveForward, 1, None),
            Self::Strafe(super::super::locomotion::Strafe::Left) => (Native::MoveLeft, 1, None),
            Self::Strafe(super::super::locomotion::Strafe::Right) => (Native::MoveRight, 1, None),
            Self::Location => (Native::MoveToLocation, 2, None),
            Self::Marker => (Native::MoveToMarker, 2, None),
            Self::AxisMovement { .. } => (Native::MoveAlongAxis, 3, None),
            Self::WanderLocation { .. } => (Native::WanderToLocation, 2, None),
            Self::Duration => (Native::Wait, 1, None),
            Self::ViewGxa => (Native::ViewGXA, 3, None),
            Self::AnimateGxa => (Native::AnimateGXA, 4, None),
            Self::WaitLineUp => (Native::WaitLineUp, 1, None),
            Self::Tasks => (Native::WaitOnTasks, 0, None),
            Self::Blocking => (Native::WaitNonMulti, 0, None),
            Self::Animation { .. } => (Native::PushAnimation, 2, None),
            Self::ControlAnimation { .. } => (Native::PushControlAnimation, 2, None),
        }
    }
}

#[cfg(test)]
mod tests;

impl NativeTasks {
    /// Actors without an executable VM cannot retain native continuations.
    pub(in crate::script) fn from_snapshot_without_vm(
        snapshot: NativeTasksSnapshot,
    ) -> Result<Self> {
        ensure!(
            snapshot.version == 1,
            "native task snapshot version unsupported"
        );
        ensure!(
            snapshot.tasks.is_empty(),
            "saved native tasks have no owning VM"
        );
        Ok(Self {
            next: snapshot.next,
            tasks: BTreeMap::new(),
        })
    }
}
