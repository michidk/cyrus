//! Continuations contracts.
use super::*;

#[test]
fn wait_resumes_elapsed_without_reissuing_and_allocates_after_rebound_tokens() {
    let (mut vm, mut host, sources) = begin(Native::Wait, &[4]);
    vm.invoke_tasks_timed(&mut host, &mut [], 256).unwrap();
    let saved = vm.snapshot(&sources).unwrap();
    let (mut restored, mut restored_host) = resume(&saved, host.native.snapshot(), &sources, &host);
    assert_eq!(restored_host.calls, 0);
    for active in [1, 0, 0] {
        restored
            .invoke_tasks_timed(&mut restored_host, &mut [], 256)
            .unwrap();
        vm.invoke_tasks_timed(&mut host, &mut [], 256).unwrap();
        assert_eq!(restored.active_tasks(), active);
        assert_eq!(vm.active_tasks(), active);
    }
    assert_eq!(restored_host.calls, 0);
    restored
        .invoke_body(Thread::Main, &mut restored_host, &mut [], 20)
        .unwrap();
    assert_eq!(restored_host.calls, 0);
    restored
        .invoke_body(Thread::Main, &mut restored_host, &mut [], 20)
        .unwrap();
    assert_eq!(
        restored
            .snapshot(&sources)
            .unwrap()
            .task_tokens()
            .collect::<Vec<_>>(),
        [101]
    );
    assert_eq!(restored_host.calls, 1);
}

#[test]
fn motion_and_rotation_continuations_resume_at_the_same_pose() {
    for (name, args) in [
        (Native::MoveByAxis, [0, 2560, 10]),
        (Native::MoveObjectAxis, [0, 2560, 10]),
        (Native::SMoveByAxis, [0, 2560, 10]),
        (Native::RotateByAxis, [1, 80, 10]),
        (Native::RotateToAxis, [1, 80, 10]),
        (Native::SRotateToAxis, [1, 80, 10]),
        (Native::SRotateByAxis, [1, 80, 10]),
    ] {
        let (mut vm, mut host, sources) = begin(name, &args);
        for _ in 0..3 {
            vm.invoke_tasks_timed(&mut host, &mut [], 256).unwrap();
        }
        let (mut restored, mut restored_host) = resume(
            &vm.snapshot(&sources).unwrap(),
            host.native.snapshot(),
            &sources,
            &host,
        );
        assert_eq!(restored_host.calls, 0);
        for _ in 0..12 {
            vm.invoke_tasks_timed(&mut host, &mut [], 256).unwrap();
            restored
                .invoke_tasks_timed(&mut restored_host, &mut [], 256)
                .unwrap();
            assert_eq!(
                (
                    restored_host.position,
                    restored_host.angles,
                    restored.active_tasks()
                ),
                (host.position, host.angles, vm.active_tasks()),
                "{name}"
            );
        }
        assert_eq!(restored_host.calls, 0);
    }
}

#[test]
fn restored_relative_motion_keeps_its_literal_destination() {
    let (mut vm, mut host, sources) = begin(Native::MoveByAxis, &[0, 2560, 10]);
    for _ in 0..3 {
        vm.invoke_tasks_timed(&mut host, &mut [], 256).unwrap();
    }
    assert_eq!(host.position, [2024, 2000, 3000]);
    let (mut restored, mut restored_host) = resume(
        &vm.snapshot(&sources).unwrap(),
        host.native.snapshot(),
        &sources,
        &host,
    );
    for _ in 0..12 {
        restored
            .invoke_tasks_timed(&mut restored_host, &mut [], 256)
            .unwrap();
    }
    assert_eq!(restored_host.position, [3560, 2000, 3000]);
    assert_eq!(restored.active_tasks(), 0);
}

#[test]
fn invalid_census_tokens_allocator_and_variant_are_rejected_before_replacement() {
    let (vm, host, sources) = begin(Native::Wait, &[4]);
    let saved = vm.snapshot(&sources).unwrap();
    let value = serde_json::to_value(host.native.snapshot()).unwrap();
    let mut cases = vec![];
    let mut changed = value.clone();
    changed["version"] = json!(2);
    cases.push(changed);
    let mut changed = value.clone();
    changed["next"] = json!(0);
    cases.push(changed);
    let mut changed = value.clone();
    changed["tasks"][0]["token"] = json!(0);
    cases.push(changed);
    let mut changed = value.clone();
    changed["tasks"][0]["token"] = json!(2);
    cases.push(changed);
    let mut changed = value.clone();
    changed["tasks"][0]["token"] = json!(2);
    changed["next"] = json!(2);
    cases.push(changed);
    let mut changed = value.clone();
    changed["tasks"][0]["state"] = json!("Tasks");
    cases.push(changed);
    let mut changed = value.clone();
    changed["tasks"].as_array_mut().unwrap().clear();
    cases.push(changed);
    let mut changed = value.clone();
    changed["tasks"]
        .as_array_mut()
        .unwrap()
        .push(value["tasks"][0].clone());
    cases.push(changed);
    for corrupt in cases {
        assert!(
            NativeTasks::from_snapshot(
                serde_json::from_value(corrupt).unwrap(),
                &saved,
                &BTreeMap::from([(1, 100)]),
                NativeTaskBindings::default()
            )
            .is_err()
        );
        assert_eq!(serde_json::to_value(host.native.snapshot()).unwrap(), value);
    }
    for tokens in [
        BTreeMap::new(),
        BTreeMap::from([(2, 100)]),
        BTreeMap::from([(1, 0)]),
        BTreeMap::from([(1, 100), (2, 200)]),
    ] {
        assert!(
            NativeTasks::from_snapshot(
                host.native.snapshot(),
                &saved,
                &tokens,
                NativeTaskBindings::default()
            )
            .is_err()
        );
    }
}
