//! Tests for `input_schedule`.
use super::*;

fn events() -> Vec<InputBoundary> {
    serde_json::from_value(json!([
        {"after_updates":0,"key":"ArrowUp","action":"press"},
        {"after_updates":2,"key":"ArrowUp","action":"release"}
    ]))
    .unwrap()
}

#[test]
fn boundary_observer_initializes_with_the_shared_simulation_clock() {
    let mut app = App::new();
    app.init_resource::<Assets<cyrus_assets::animation::Animations>>()
        .init_resource::<cyrus_script::script::ScriptActors>()
        .init_resource::<cyrus_game::random::EngineRandom>()
        .insert_resource(
            cyrus_script::clock::SimulationClock::new(cyrus_assets::script::ClockSettings {
                normal_frame_rate: 12,
                min_frame_rate: 6,
                max_frame_rate: 300,
                use_smooth_fps: true,
                use_smooth_divisor: true,
            })
            .unwrap(),
        );
    let before = app
        .world()
        .resource::<cyrus_script::clock::SimulationClock>()
        .bios_sample();
    // A world awaiting model preparation has no admitted boundary. Observing
    // it must still initialize the real system without conflicting borrows.
    assert!(
        app.world_mut()
            .run_system_cached(observe)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        app.world()
            .resource::<cyrus_script::clock::SimulationClock>()
            .bios_sample(),
        before
    );
}

#[test]
fn recorded_host_time_survives_rejected_rebinding_and_retires_with_the_attempt() {
    for elapsed in [
        std::time::Duration::ZERO,
        std::time::Duration::from_millis(7),
    ] {
        let (reply, _) = std::sync::mpsc::channel();
        let mut scheduler = InputScheduler::default();
        let keys = ButtonInput::default();
        scheduler
            .arm(94, reply.clone(), Some(8), events(), &keys, Some(elapsed))
            .unwrap();
        assert_eq!(scheduler.host_step(), Some(elapsed));
        assert!(
            scheduler
                .arm(95, reply, Some(8), events(), &keys, None)
                .is_err()
        );
        assert_eq!(scheduler.host_step(), Some(elapsed));
        // An unavailable boundary retires the attempt instead of leaking its
        // timing into a later schedule.
        scheduler.advance(None, &mut ButtonInput::default());
        assert_eq!(scheduler.host_step(), None);
    }
}

#[test]
fn a_schedule_armed_while_the_replay_hold_pauses_the_world_stays_pending() {
    let (reply, responses) = std::sync::mpsc::channel();
    let mut world = World::new();
    let mut scheduler = InputScheduler::default();
    let keys = ButtonInput::<KeyCode>::default();
    scheduler
        .arm(75, reply, Some(8), events(), &keys, None)
        .unwrap();
    world.insert_resource(scheduler);
    world.insert_resource(keys);
    world.insert_resource(cyrus_script::script::ReplayHold(true));
    apply(&mut world);
    assert!(world.resource::<InputScheduler>().pending());
    assert!(
        responses.try_recv().is_err(),
        "a held frame must not fail the schedule"
    );
    // Without the hold the same frame has no ordinary boundary and fails the schedule.
    world.insert_resource(cyrus_script::script::ReplayHold(false));
    apply(&mut world);
    assert!(!world.resource::<InputScheduler>().pending());
    assert!(responses.try_recv().is_ok());
}

#[test]
fn clock_acquisition_adapts_to_cadence_after_admission() {
    for (scales, expected) in [
        (vec![1000, 1512, 1950, 2334], Some(1334)),
        (vec![1000, 1512, 1950, 2400], None),
    ] {
        let (reply, responses) = std::sync::mpsc::channel();
        let mut scheduler = InputScheduler::default();
        let mut keys = ButtonInput::default();
        scheduler
            .arm_clock(
                81,
                reply,
                Some(8),
                cyrus_control::ClockInput {
                    key: "ArrowUp".into(),
                    endpoints: vec![1024, 1334],
                    normal_frame_rate: 12,
                    max_updates: 8,
                },
                &keys,
            )
            .unwrap();
        for (index, scale) in scales.into_iter().enumerate() {
            scheduler.advance(
                Some(Boundary {
                    generation: 8,
                    update: 20 + index as u64,
                    game_seconds: scale as f64 / 3072.,
                    elapsed_scale: scale,
                    normal_frame_rate: 12,
                    player: json!({}),
                }),
                &mut keys,
            );
            assert_eq!(keys.pressed(KeyCode::ArrowUp), index < 3);
        }
        let response = responses.try_recv().unwrap();
        assert_eq!(response.ok, expected.is_some());
        if let Some(expected) = expected {
            let result = response.result.unwrap();
            assert_eq!(result["boundaries"].as_array().unwrap().len(), 4);
            assert_eq!(result["boundaries"][3]["consumed_scale"], expected);
            assert_eq!(result["boundaries"][3]["action"], "release");
            assert_eq!(result["boundaries"][3]["after_updates"], 3);
        }
    }
}

#[test]
fn clock_acquisition_rejects_invalid_requests_without_taking_input() {
    for (endpoints, max_updates, rate) in [
        (vec![], 8, 12),
        (vec![0], 8, 12),
        (vec![512, 512], 8, 12),
        (vec![1024, 512], 8, 12),
        (vec![512], 0, 12),
        (vec![512], 256, 12),
        (vec![512], 8, 0),
    ] {
        let (reply, _) = std::sync::mpsc::channel();
        let mut scheduler = InputScheduler::default();
        let keys = ButtonInput::default();
        assert!(
            scheduler
                .arm_clock(
                    82,
                    reply,
                    Some(8),
                    cyrus_control::ClockInput {
                        key: "ArrowUp".into(),
                        endpoints,
                        normal_frame_rate: rate,
                        max_updates,
                    },
                    &keys
                )
                .is_err()
        );
        assert!(!scheduler.pending());
        assert!(!keys.pressed(KeyCode::ArrowUp));
    }
}

#[test]
fn clock_acquisition_failure_releases_only_owned_input() {
    for (update, scale, rate) in [(21, 1000, 12), (22, 1512, 12), (21, 1512, 24)] {
        let (reply, responses) = std::sync::mpsc::channel();
        let mut scheduler = InputScheduler::default();
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::KeyW);
        scheduler
            .arm_clock(
                83,
                reply,
                Some(8),
                cyrus_control::ClockInput {
                    key: "ArrowUp".into(),
                    endpoints: vec![1334],
                    normal_frame_rate: 12,
                    max_updates: 8,
                },
                &keys,
            )
            .unwrap();
        for (update, scale, rate) in [(20, 1000, 12), (update, scale, rate)] {
            scheduler.advance(
                Some(Boundary {
                    generation: 8,
                    update,
                    game_seconds: scale as f64 / 3072.,
                    elapsed_scale: scale,
                    normal_frame_rate: rate,
                    player: json!({}),
                }),
                &mut keys,
            );
        }
        assert!(!responses.try_recv().unwrap().ok);
        assert!(!keys.pressed(KeyCode::ArrowUp));
        assert!(keys.pressed(KeyCode::KeyW));
        assert!(!scheduler.pending());
    }
}

#[test]
fn boundary_clock_excludes_the_step_whose_input_has_not_been_sampled() {
    let mut clock =
        cyrus_script::clock::SimulationClock::new(cyrus_assets::script::ClockSettings {
            normal_frame_rate: 12,
            min_frame_rate: 6,
            max_frame_rate: 300,
            use_smooth_fps: false,
            use_smooth_divisor: false,
        })
        .unwrap();
    let mut scales = BTreeSet::new();
    let mut tick = 0;
    for update in 0..40 {
        let before = clock.elapsed_frame_scale();
        tick += if update % 2 == 0 { 1 } else { 36 };
        scales.insert(clock.advance(tick).frame_scale);
        assert_eq!(boundary_scale(&clock), Some(before));
    }
    assert!(scales.len() > 1, "exercise changing update durations");
}

#[test]
fn public_input_contract_samples_press_and_release_at_exact_updates() {
    let (reply, responses) = std::sync::mpsc::channel();
    let mut scheduler = InputScheduler::default();
    let mut keys = ButtonInput::default();
    scheduler
        .arm(71, reply, Some(8), events(), &keys, None)
        .unwrap();
    use cyrus_script::player::input::{Action, Input, PlayerBindings};
    let bindings: PlayerBindings = [(Action::Forward, Input::try_from(72).unwrap())]
        .into_iter()
        .collect();
    for update in 20..=22 {
        scheduler.advance(
            Some(Boundary {
                generation: 8,
                update,
                game_seconds: update as f64 / 12.0,
                elapsed_scale: update * 256,
                normal_frame_rate: 12,
                player: json!({}),
            }),
            &mut keys,
        );
        assert_eq!(bindings.sample(&keys).forward, update < 22);
    }
    let response = responses.try_recv().unwrap();
    assert!(response.ok);
    assert_eq!(response.id, 71);
    let rows = response.result.unwrap()["boundaries"].clone();
    assert_eq!(rows[0]["update"], 20);
    assert_eq!(rows[1]["update"], 22);
}

#[test]
fn observation_only_boundaries_preserve_input_and_report_clock() {
    let (reply, responses) = std::sync::mpsc::channel();
    let mut scheduler = InputScheduler::default();
    let mut keys = ButtonInput::default();
    keys.press(KeyCode::ArrowUp);
    let events = serde_json::from_value(json!([
        {"after_updates":0}, {"after_updates":1}
    ]))
    .unwrap();
    scheduler
        .arm(73, reply, Some(8), events, &keys, None)
        .unwrap();
    for update in 20..=21 {
        scheduler.advance(
            Some(Boundary {
                generation: 8,
                update,
                game_seconds: update as f64 / 12.,
                elapsed_scale: update * 256,
                normal_frame_rate: 12,
                player: json!({}),
            }),
            &mut keys,
        );
        assert!(keys.pressed(KeyCode::ArrowUp));
    }
    let rows = responses.try_recv().unwrap().result.unwrap();
    assert_eq!(rows["boundaries"][1]["game_seconds"], 21. / 12.);
    assert_eq!(rows["boundaries"][1]["elapsed_scale"], 21 * 256);
    assert_eq!(rows["boundaries"][1]["normal_frame_rate"], 12);
}

#[test]
fn invalid_schedule_never_takes_input_ownership() {
    for value in [
        json!([]),
        json!([{"after_updates":1}]),
        json!([{"after_updates":0,"key":"ArrowUp","action":"tap"}]),
        json!([{"after_updates":0,"key":"ArrowUp","action":"press"}]),
        json!([{"after_updates":0,"key":"ArrowUp"}]),
    ] {
        let (reply, _) = std::sync::mpsc::channel();
        let mut scheduler = InputScheduler::default();
        assert!(
            scheduler
                .arm(
                    74,
                    reply,
                    Some(8),
                    serde_json::from_value(value).unwrap(),
                    &ButtonInput::default(),
                    None,
                )
                .is_err()
        );
        assert!(!scheduler.pending());
    }
}

#[test]
fn unavailable_or_skipped_boundary_releases_only_owned_keys_and_rejects() {
    for boundary in [
        None,
        Some(Boundary {
            generation: 9,
            update: 21,
            game_seconds: 2.,
            elapsed_scale: 6144,
            normal_frame_rate: 12,
            player: json!({}),
        }),
        Some(Boundary {
            generation: 8,
            update: 20,
            game_seconds: 2.,
            elapsed_scale: 6144,
            normal_frame_rate: 12,
            player: json!({}),
        }),
        Some(Boundary {
            generation: 8,
            update: 19,
            game_seconds: 2.,
            elapsed_scale: 6144,
            normal_frame_rate: 12,
            player: json!({}),
        }),
        Some(Boundary {
            generation: 8,
            update: 24,
            game_seconds: 2.,
            elapsed_scale: 6144,
            normal_frame_rate: 12,
            player: json!({}),
        }),
    ] {
        let (reply, responses) = std::sync::mpsc::channel();
        let mut scheduler = InputScheduler::default();
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::KeyW);
        scheduler
            .arm(72, reply, Some(8), events(), &keys, None)
            .unwrap();
        scheduler.advance(
            Some(Boundary {
                generation: 8,
                update: 20,
                game_seconds: 1.,
                elapsed_scale: 3072,
                normal_frame_rate: 12,
                player: json!({}),
            }),
            &mut keys,
        );
        scheduler.advance(boundary, &mut keys);
        assert!(!responses.try_recv().unwrap().ok);
        assert!(!keys.pressed(KeyCode::ArrowUp));
        assert!(keys.pressed(KeyCode::KeyW));
    }
}
