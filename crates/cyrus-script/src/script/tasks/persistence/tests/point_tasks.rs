//! Point tasks contracts.
use super::*;

#[test]
fn point_tasks_decode_their_operands_and_complete_when_the_host_step_returns_zero() {
    let invocation = Invocation {
        elapsed: Some(0),
        unpaused_tasks: 0,
        unpaused_blocking_tasks: 0,
    };
    let integers = |values: &[i32]| -> Vec<Argument> {
        values
            .iter()
            .map(|&value| Argument::Integer(value))
            .collect()
    };
    for (task, arguments, expected) in [
        (
            Task::MoveNodeMarker,
            integers(&[7, 300]),
            (PointWrapper::Node, MoveTarget::Marker(7), 300),
        ),
        (
            Task::MoveNodeLocation,
            integers(&[2, -5]),
            (PointWrapper::Node, MoveTarget::Location(2), -5),
        ),
        (
            Task::MoveNodePosition,
            integers(&[256, -512, 1024, 0]),
            (
                PointWrapper::Node,
                MoveTarget::Position([256, -512, 1024]),
                0,
            ),
        ),
        (
            Task::MoveMarker,
            integers(&[7, 300]),
            (PointWrapper::Direct, MoveTarget::Marker(7), 300),
        ),
        (
            Task::MoveLocation,
            integers(&[2, -5]),
            (PointWrapper::Direct, MoveTarget::Location(2), -5),
        ),
        (
            Task::MovePosition,
            integers(&[256, -512, 1024, 0]),
            (
                PointWrapper::Direct,
                MoveTarget::Position([256, -512, 1024]),
                0,
            ),
        ),
    ] {
        for (result, done) in [(1, false), (-3, false), (0, true)] {
            let mut host = RecordingPointHost {
                result,
                ..Default::default()
            };
            let mut task = task;
            let completed = task
                .complete(
                    &arguments,
                    invocation,
                    &mut None,
                    &mut None,
                    NativeServices {
                        point: Some(&mut host),
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(completed, done, "{task:?} result {result}");
            assert_eq!(host.moves, [expected], "{task:?}");
            assert!(host.faces.is_empty());
        }
        let mut wrong = task;
        let error = wrong
            .complete(
                &arguments[1..],
                invocation,
                &mut None,
                &mut None,
                NativeServices {
                    point: Some(&mut RecordingPointHost::default()),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(format!("{error:#}").contains("argument"), "{task:?}");
        let mut absent = task;
        assert!(
            absent
                .complete(
                    &arguments,
                    invocation,
                    &mut None,
                    &mut None,
                    NativeServices::default()
                )
                .is_err()
        );
    }
}

#[test]
fn test_task_follows_the_player_past_131072_and_never_completes() {
    let invocation = Invocation {
        elapsed: Some(0),
        unpaused_tasks: 0,
        unpaused_blocking_tasks: 0,
    };
    let argument = [Argument::Integer(99)];
    // Horizontal distance 131072 is not farther; 131073 is, and the walk request carries the
    // player's position with tolerance zero, whatever it returns.
    for (offset, moves) in [(131_072, 0), (131_073, 1)] {
        for result in [0, 1] {
            let mut host = RecordingPointHost {
                result,
                follow: ([offset, 7, 0], [0, 0, 0]),
                ..Default::default()
            };
            let mut task = Task::FollowPlayer;
            for _ in 0..2 {
                let completed = task
                    .complete(
                        &argument,
                        invocation,
                        &mut None,
                        &mut None,
                        NativeServices {
                            point: Some(&mut host),
                            ..Default::default()
                        },
                    )
                    .unwrap();
                assert!(!completed, "TestTask reports one every poll");
            }
            assert_eq!(host.moves.len(), 2 * moves, "offset {offset}");
            assert!(
                host.moves
                    .iter()
                    .all(|step| *step == (PointWrapper::Node, MoveTarget::Position([0; 3]), 0))
            );
        }
    }
    let error = Task::FollowPlayer
        .complete(
            &[],
            invocation,
            &mut None,
            &mut None,
            NativeServices {
                point: Some(&mut RecordingPointHost::default()),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(format!("{error:#}").contains("one argument"));
}

#[test]
fn dragon_breath_task_runs_the_update_every_invocation_and_completes_when_it_returns_zero() {
    let invocation = Invocation {
        elapsed: Some(0),
        unpaused_tasks: 0,
        unpaused_blocking_tasks: 0,
    };
    let mut host = RecordingPointHost {
        breathing: true,
        ..Default::default()
    };
    let mut task = Task::DragonBreath;
    let mut step = |host: &mut RecordingPointHost, arguments: &[Argument]| {
        task.complete(
            arguments,
            invocation,
            &mut None,
            &mut None,
            NativeServices {
                point: Some(host),
                ..Default::default()
            },
        )
    };
    assert!(!step(&mut host, &[]).unwrap());
    assert!(!step(&mut host, &[]).unwrap());
    assert!(step(&mut host, &[Argument::Integer(1)]).is_err());
    host.breathing = false;
    assert!(step(&mut host, &[]).unwrap());
    assert_eq!(host.breaths, 3);
    assert!(
        task.complete(
            &[],
            invocation,
            &mut None,
            &mut None,
            NativeServices::default()
        )
        .is_err()
    );
}

#[test]
fn projectile_task_flies_every_invocation_and_completes_when_the_flight_ends() {
    let invocation = Invocation {
        elapsed: Some(0),
        unpaused_tasks: 0,
        unpaused_blocking_tasks: 0,
    };
    let mut host = RecordingPointHost {
        breathing: true,
        ..Default::default()
    };
    let mut task = Task::Projectile;
    let mut step = |host: &mut RecordingPointHost, arguments: &[Argument]| {
        task.complete(
            arguments,
            invocation,
            &mut None,
            &mut None,
            NativeServices {
                point: Some(host),
                ..Default::default()
            },
        )
    };
    assert!(!step(&mut host, &[]).unwrap());
    assert!(step(&mut host, &[Argument::Integer(1)]).is_err());
    host.breathing = false;
    assert!(step(&mut host, &[]).unwrap());
    assert_eq!(host.breaths, 2);
}

#[test]
fn player_offset_task_places_the_player_every_invocation_and_never_completes() {
    let invocation = Invocation {
        elapsed: Some(0),
        unpaused_tasks: 0,
        unpaused_blocking_tasks: 0,
    };
    let arguments = [
        Argument::Integer(256),
        Argument::Integer(-512),
        Argument::Integer(1024),
    ];
    let mut host = RecordingPointHost::default();
    let mut task = Task::PlayerOffset;
    for _ in 0..3 {
        let done = task
            .complete(
                &arguments,
                invocation,
                &mut None,
                &mut None,
                NativeServices {
                    point: Some(&mut host),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!done);
    }
    assert_eq!(host.offsets, [[256, -512, 1024]; 3]);
    assert!(
        task.complete(
            &arguments[1..],
            invocation,
            &mut None,
            &mut None,
            NativeServices {
                point: Some(&mut host),
                ..Default::default()
            }
        )
        .is_err()
    );
    assert!(
        task.complete(
            &arguments,
            invocation,
            &mut None,
            &mut None,
            NativeServices::default()
        )
        .is_err()
    );
}
