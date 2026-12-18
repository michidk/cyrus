//! Native continuations resume through VM calls and explicit restored service bindings.
use super::*;
use crate::script::LivingState;
use crate::script::MotionDirection;
use crate::script::tasks::{
    FaceTarget, Lookup, MoveTarget, NativeServices, PlayerFaceCall, PlayerFaceOutcome,
    PlayerFaceState, PointHost, PointWrapper, SpatialCall, Speech,
};
use cyrus_assets::surface::Surface;
use cyrus_soup::Native;
use cyrus_soup::{
    AnimationGroup, Argument, CallResult, CodeOrigin, Host, Invocation, Runtime, Target, Thread,
    program::*,
};
use cyrus_world::transform::Matrix;
use serde_json::json;
use std::sync::Arc;

#[derive(Default)]
enum HostMode {
    #[default]
    Execute,
    DescriptorOnly,
}

#[derive(Default)]
struct NativeHost {
    mode: HostMode,
    native: NativeTasks,
    position: [i32; 3],
    angles: [i32; 3],
    updates: crate::script::map_updates::MapUpdates,
    calls: usize,
    polls: usize,
    frame_progress: u8,
    animation: Option<ActorAnimation>,
    animation_frame: Option<u32>,
}
impl Host for NativeHost {
    fn call(
        &mut self,
        _: &Target,
        kind: CallKind,
        function: Native,
        arguments: &[Argument],
        invocation: Invocation,
        _: &mut [i32],
    ) -> Result<CallResult> {
        if matches!(self.mode, HostMode::DescriptorOnly) {
            return Ok(CallResult::Pending(1));
        }
        self.calls += 1;
        let spatial = SpatialCall {
            tick: None,
            position: &mut self.position,
            angles: &mut self.angles,
            frame_scale: 256,
            turn: 0,
            nominal_ticks: 1,
            matrix: Matrix::IDENTITY,
            slave: false,
            locations: &[[100, 200, 300]],
            markers: None,
            effective_position: None,
            player_position: None,
            actor_index: 0,
            map_updates: &mut self.updates,
        };
        self.native
            .call(
                (function, kind),
                arguments,
                invocation,
                &mut self
                    .animation
                    .as_mut()
                    .map(|animation| crate::script::tasks::AnimationCall {
                        animation,
                        ticks: 1,
                        frame: &mut self.animation_frame,
                        sounds: None,
                    }),
                &mut Some(spatial),
                NativeServices {
                    animation_requests_enabled: true,
                    frame_wait: Some(crate::script::tasks::FrameWaitCall {
                        receiver: Ok((7, -1, self.frame_progress)),
                        player: Ok(Some((7, -1, self.frame_progress))),
                    }),
                    ..Default::default()
                },
            )?
            .context("test native call absent")
    }
    fn poll(
        &mut self,
        token: u64,
        arguments: &[Argument],
        invocation: Invocation,
        _: &mut [i32],
    ) -> Result<bool> {
        if matches!(self.mode, HostMode::DescriptorOnly) {
            return Ok(false);
        }
        self.polls += 1;
        let spatial = SpatialCall {
            tick: None,
            position: &mut self.position,
            angles: &mut self.angles,
            frame_scale: 256,
            turn: 0,
            nominal_ticks: 1,
            matrix: Matrix::IDENTITY,
            slave: false,
            locations: &[[100, 200, 300]],
            markers: None,
            effective_position: None,
            player_position: None,
            actor_index: 0,
            map_updates: &mut self.updates,
        };
        self.native.poll(
            token,
            arguments,
            invocation,
            &mut self
                .animation
                .as_mut()
                .map(|animation| crate::script::tasks::AnimationCall {
                    animation,
                    ticks: 1,
                    frame: &mut self.animation_frame,
                    sounds: None,
                }),
            &mut Some(spatial),
            NativeServices {
                animation_requests_enabled: true,
                frame_wait: Some(crate::script::tasks::FrameWaitCall {
                    receiver: Ok((7, -1, self.frame_progress)),
                    player: Ok(Some((7, -1, self.frame_progress))),
                }),
                ..Default::default()
            },
        )
    }
    fn end(&mut self, _: Thread) -> Result<()> {
        Ok(())
    }
}

fn code(name: Native, kind: CallKind, arguments: &[i32]) -> Arc<Program> {
    Arc::new(Program {
        version: 4,
        entry: 0,
        variables: vec![],
        strings: vec![],
        steps: BTreeMap::from([
            (
                0,
                Step {
                    next: 1,
                    operation: Operation::Call {
                        call: Call {
                            function_id: 0,
                            function: name,
                            kind,
                            target: Object::Me,
                            arguments: arguments
                                .iter()
                                .map(|&value| Value::Integer { value })
                                .collect(),
                        },
                    },
                },
            ),
            (
                1,
                Step {
                    next: 2,
                    operation: Operation::End { target: 0 },
                },
            ),
        ]),
    })
}
fn begin(
    name: Native,
    arguments: &[i32],
) -> (Runtime, NativeHost, BTreeMap<CodeOrigin, Arc<Program>>) {
    let program = code(name, CallKind::Task, arguments);
    let sources = BTreeMap::from([(CodeOrigin(10), Arc::clone(&program))]);
    let mut runtime =
        Runtime::from_shared(program, CodeOrigin(10), vec![], "task TEST".into()).unwrap();
    let mut host = NativeHost {
        position: [1000, 2000, 3000],
        ..Default::default()
    };
    runtime
        .invoke_body(Thread::Main, &mut host, &mut [], 20)
        .unwrap();
    (runtime, host, sources)
}
fn resume(
    vm: &Snapshot,
    native: NativeTasksSnapshot,
    sources: &BTreeMap<CodeOrigin, Arc<Program>>,
    host: &NativeHost,
) -> (Runtime, NativeHost) {
    let tokens = BTreeMap::from([(1, 100)]);
    let native = NativeTasks::from_snapshot(
        serde_json::from_slice(&serde_json::to_vec(&native).unwrap()).unwrap(),
        vm,
        &tokens,
        NativeTaskBindings::default(),
    )
    .unwrap();
    let runtime = Runtime::from_snapshot(
        CodeOrigin(10),
        vm.clone(),
        sources,
        &tokens,
        "restored task TEST".into(),
    )
    .unwrap();
    (
        runtime,
        NativeHost {
            native,
            position: host.position,
            angles: host.angles,
            updates: host.updates.clone(),
            ..Default::default()
        },
    )
}

fn contract_vm(name: Native, kind: CallKind, args: &[i32]) -> Snapshot {
    let program = code(name, kind, args);
    let sources = BTreeMap::from([(CodeOrigin(10), Arc::clone(&program))]);
    let mut vm =
        Runtime::from_shared(program, CodeOrigin(10), vec![], "contract TEST".into()).unwrap();
    let mut host = NativeHost {
        mode: HostMode::DescriptorOnly,
        ..Default::default()
    };
    vm.invoke_body(Thread::Main, &mut host, &mut [], 20)
        .unwrap();
    vm.snapshot(&sources).unwrap()
}
fn one(state: Task) -> NativeTasksSnapshot {
    NativeTasksSnapshot {
        version: 1,
        next: 1,
        tasks: vec![SavedTask { token: 1, state }],
    }
}
fn dialogue() -> crate::script::DialogueState {
    crate::script::DialogueState::new(&cyrus_assets::script::DialogueSettings {
        menu_start: [35, 25],
        max_menu_items: 300,
        max_dialog_lines: 20,
        max_text_width: 500,
        menu_traverse_delay: 4,
        print_text: true,
        use_speech: true,
        max_distance: 1600,
        rtx_filename: "ENGLISH.RTX".into(),
    })
    .unwrap()
}

fn player_face(receiver: [i32; 3], player: PlayerFaceState) -> PlayerFaceOutcome {
    let mut tasks = NativeTasks::default();
    let mut position = receiver;
    let mut angles = [0; 3];
    let mut updates = crate::script::map_updates::MapUpdates::default();
    let mut spatial = Some(SpatialCall {
        tick: None,
        position: &mut position,
        angles: &mut angles,
        frame_scale: 256,
        turn: 0,
        nominal_ticks: 8,
        matrix: Matrix::IDENTITY,
        slave: false,
        locations: &[],
        markers: None,
        effective_position: None,
        player_position: None,
        actor_index: 5,
        map_updates: &mut updates,
    });
    let mut outcome = PlayerFaceOutcome::default();
    let result = tasks
        .call(
            (Native::PlayerFaceObj, CallKind::Task),
            &[],
            Invocation {
                elapsed: Some(0),
                unpaused_tasks: 0,
                unpaused_blocking_tasks: 0,
            },
            &mut None,
            &mut spatial,
            NativeServices {
                player_face: Some(PlayerFaceCall {
                    state: Ok(player),
                    outcome: &mut outcome,
                }),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(result, Some(CallResult::Pending(1)));
    outcome
}

fn face_state() -> PlayerFaceState {
    PlayerFaceState {
        position: [256, 77, 0],
        angles: [0, 1024, 600],
        speed: 0,
        rate_attribute: 12,
        holding_weapon: false,
        torch: false,
        response_present: false,
        response_age: 0,
    }
}

#[derive(Default)]
struct RecordingPointHost {
    moves: Vec<(PointWrapper, MoveTarget, i32)>,
    faces: Vec<FaceTarget>,
    offsets: Vec<[i32; 3]>,
    result: i32,
    breaths: u32,
    breathing: bool,
    follow: ([i32; 3], [i32; 3]),
}
impl PointHost for RecordingPointHost {
    fn player_tilt(&mut self, _: i32, _: i32, _: i32, _: bool) -> Result<()> {
        anyhow::bail!("recording host does not provide PlayerTilt")
    }
    fn goto_location(&mut self, _: i32) -> Result<i32> {
        anyhow::bail!("recording host does not provide GotoLocation")
    }
    fn dragon_breath(&mut self) -> Result<bool> {
        self.breaths += 1;
        Ok(self.breathing)
    }
    fn projectile(&mut self) -> Result<bool> {
        self.breaths += 1;
        Ok(self.breathing)
    }
    fn move_to(
        &mut self,
        wrapper: PointWrapper,
        target: MoveTarget,
        tolerance: i32,
    ) -> Result<i32> {
        self.moves.push((wrapper, target, tolerance));
        Ok(self.result)
    }
    fn face(&mut self, target: FaceTarget) -> Result<i32> {
        self.faces.push(target);
        Ok(self.result)
    }
    fn follow_positions(&mut self) -> Result<([i32; 3], [i32; 3])> {
        Ok(self.follow)
    }
    fn player_offset(&mut self, offset: [i32; 3]) -> Result<()> {
        self.offsets.push(offset);
        Ok(())
    }
}

/// A lineup owner that logs the helpers the movers call; the path check, facing and every other
/// answer come from the fields.
struct LineupLog {
    reference: ([i32; 3], u16),
    path_clear: bool,
    log: Vec<String>,
}

impl crate::script::lineup::LineupPort for LineupLog {
    fn stale_response(&self) -> bool {
        false
    }
    fn level_roll(&mut self) {}
    fn slave_player(&self) -> bool {
        false
    }
    fn path_clear(&mut self, target: [i32; 3]) -> bool {
        self.log.push(format!("path {target:?}"));
        self.path_clear
    }
    fn face_point(&mut self, x: i32, z: i32) -> bool {
        self.log.push(format!("face {x} {z}"));
        true
    }
    fn arrival(&mut self, _: i32, _: i32) -> bool {
        false
    }
    fn permitted(&mut self, _: i32, _: i32) -> bool {
        false
    }
    fn step(&mut self, _: crate::script::alignment::CloseStep, _: i32, _: i32) -> bool {
        true
    }
    fn turn_to(&mut self, heading: u16) -> bool {
        self.log.push(format!("turn {heading}"));
        true
    }
    fn heading(&self) -> u16 {
        0
    }
    fn relative_bearing(&self, _: i32, _: i32) -> u16 {
        0
    }
    fn default_animation(&mut self) -> bool {
        true
    }
    fn set_called_flags(&mut self, _: bool) {}
    fn abandon(&mut self, _: bool) {}
    fn response_masked(&self) -> bool {
        false
    }
    fn response_age_over(&self) -> bool {
        false
    }
    fn set_hook_flag(&mut self) {}
    fn clear_hook_flag(&mut self) {}
}

impl crate::script::lineup::LineupHost for LineupLog {
    fn source_reference(&mut self, _: &str) -> anyhow::Result<crate::script::lineup::Reference> {
        Ok(crate::script::lineup::Reference {
            position: [0; 3],
            heading: 0,
        })
    }
    fn source_index(&mut self, _: &str) -> anyhow::Result<u32> {
        Ok(0)
    }
    fn talk_target(&mut self, _: i32) -> anyhow::Result<([i32; 2], u16)> {
        anyhow::bail!("recording lineup host does not provide PlayerFaceTalk")
    }
    fn reference(
        &mut self,
        _: Option<u32>,
    ) -> anyhow::Result<(u32, crate::script::lineup::Reference)> {
        Ok((
            0,
            crate::script::lineup::Reference {
                position: self.reference.0,
                heading: self.reference.1,
            },
        ))
    }
    fn receiver_distance(&mut self) -> anyhow::Result<i32> {
        Ok(0)
    }
    fn lineup_distance(&mut self) -> anyhow::Result<i32> {
        Ok(0)
    }
    fn set_lineup_result(&mut self, _: i32) {}
    fn failure(&mut self) -> Option<anyhow::Error> {
        None
    }
}

mod axis_and_facing;
mod continuations;
mod facing_and_movement;
mod lineup_tasks;
mod movement;
mod multitask;
#[cfg(feature = "original-save-import")]
mod original_words;
mod point_tasks;
mod restore;
mod speech;
mod walking;
