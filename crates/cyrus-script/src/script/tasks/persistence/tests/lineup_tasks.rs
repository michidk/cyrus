//! Lineup tasks contracts.
use super::*;

#[test]
fn the_lineup_natives_target_the_receiver_with_unrotated_offsets_and_retain_the_fallback() {
    let args = [
        Argument::Integer(100),
        Argument::Integer(-30),
        Argument::Integer(40),
    ];
    let invocation = |elapsed| Invocation {
        elapsed: Some(elapsed),
        unpaused_tasks: 0,
        unpaused_blocking_tasks: 0,
    };
    let mut owner = LineupLog {
        reference: ([1000, 77, 2000], 2000),
        path_clear: false,
        log: vec![],
    };
    let mut tasks = NativeTasks::default();
    // A blocked path at elapsed zero selects the plain mover for the rest of the task: with the
    // player's heading 0 and the final heading (2000 + 100 + 1024) & 2047 = 1076, the turn target
    // is (1076 + 1024) & 2047 = 52.
    fn services(owner: &mut LineupLog) -> NativeServices<'_> {
        NativeServices {
            lineup: Some(owner),
            ..Default::default()
        }
    }
    let Some(CallResult::Pending(token)) = tasks
        .call(
            (Native::PlayerPickupLineUp, CallKind::Task),
            &args,
            invocation(0),
            &mut None,
            &mut None,
            services(&mut owner),
        )
        .unwrap()
    else {
        panic!("a lineup task allocates a continuation")
    };
    assert_eq!(owner.log, ["path [970, 77, 2040]", "turn 52"]);
    owner.log.clear();
    // The fallback is retained: later polls do not test the path again.
    owner.path_clear = true;
    tasks
        .poll(
            token,
            &args,
            invocation(1),
            &mut None,
            &mut None,
            services(&mut owner),
        )
        .unwrap();
    assert_eq!(owner.log, ["turn 52"]);
    // The retained fallback survives a snapshot; the contract names the native with three arguments.
    let snapshot = serde_json::to_value(tasks.snapshot()).unwrap();
    assert!(snapshot.to_string().contains("\"fallback\":true"));
    // The parallel native always runs the plain mover.
    owner.log.clear();
    let mut parallel = NativeTasks::default();
    parallel
        .call(
            (Native::PlayerParallelLineUp, CallKind::Task),
            &args,
            invocation(0),
            &mut None,
            &mut None,
            services(&mut owner),
        )
        .unwrap();
    assert_eq!(owner.log, ["turn 52"]);
    // A clear path keeps the pickup mover: it faces the target position.
    owner.log.clear();
    let mut pickup = NativeTasks::default();
    pickup
        .call(
            (Native::PlayerPickupLineUp, CallKind::Task),
            &args,
            invocation(0),
            &mut None,
            &mut None,
            services(&mut owner),
        )
        .unwrap();
    assert_eq!(owner.log, ["path [970, 77, 2040]", "face 970 2040"]);
}

#[test]
fn line_up_retains_its_source_reference_across_a_snapshot() {
    let args = [
        Argument::Integer(0),
        Argument::Integer(0),
        Argument::Integer(0),
    ];
    let mut owner = LineupLog {
        reference: ([0; 3], 0),
        path_clear: true,
        log: vec![],
    };
    let mut tasks = NativeTasks::default();
    tasks
        .call(
            (Native::LineUp, CallKind::Task),
            &args,
            Invocation {
                elapsed: Some(0),
                unpaused_tasks: 0,
                unpaused_blocking_tasks: 0,
            },
            &mut None,
            &mut None,
            NativeServices {
                lineup: Some(&mut owner),
                ..Default::default()
            },
        )
        .unwrap();
    let snapshot = serde_json::to_value(tasks.snapshot()).unwrap().to_string();
    assert!(snapshot.contains("ReceiverLineUp") && snapshot.contains("\"reference\":0"));
}
