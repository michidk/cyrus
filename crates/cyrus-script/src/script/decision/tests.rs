//! Tests for `decision`.
type DefencePicker<'a> = &'a mut dyn FnMut(&mut CombatDecision, CombatFlags) -> Option<i32>;
type DefenceStarter<'a> = &'a mut dyn FnMut(&mut CombatDecision, &mut CombatFlags, i32);
struct DefencePickers<'a> {
    best: DefencePicker<'a>,
    open: DefencePicker<'a>,
    paced: DefencePicker<'a>,
    in_reach: &'a mut dyn FnMut(i32) -> bool,
    start: DefenceStarter<'a>,
}
impl DefenceSelectionServices for DefencePickers<'_> {
    fn best(&mut self, d: &mut CombatDecision, f: CombatFlags) -> Result<Option<i32>> {
        Ok((self.best)(d, f))
    }
    fn open(&mut self, d: &mut CombatDecision, f: CombatFlags) -> Result<Option<i32>> {
        Ok((self.open)(d, f))
    }
    fn paced(&mut self, d: &mut CombatDecision, f: CombatFlags) -> Result<Option<i32>> {
        Ok((self.paced)(d, f))
    }
    fn in_reach(&mut self, kind: i32) -> Result<bool> {
        Ok((self.in_reach)(kind))
    }
    fn start(&mut self, d: &mut CombatDecision, f: &mut CombatFlags, kind: i32) -> Result<()> {
        (self.start)(d, f, kind);
        Ok(())
    }
}
#[test]
fn defence_geometry_uses_bounds_centres_and_strict_band_edges() {
    assert_eq!(super::combat_bounds_coordinate(101, 3, 1), -205);
    assert_eq!(
        super::combat_bounds_coordinate(i32::MAX, -1, 1),
        -1073741568
    );
    assert!(super::defence_elevation(0, 0, -6400, 25, 25));
    assert!(super::defence_elevation(1, 0, -6401, 25, 25));
    assert!(super::defence_elevation(0, 0, -19200, 25, 25));
    assert!(super::defence_elevation(2, 0, 6401, 25, 25));
    assert!(super::defence_elevation(0, 0, 19200, 25, 25));
    assert!(!super::defence_arc(0, 448, 64, 0));
    assert!(super::defence_arc(0, 449, 64, 0));
    assert!(super::defence_arc(2047, 511, 64, 0));
    assert!(!super::defence_arc(0, 576, 64, 0));
}

#[test]
fn scaled_arc_widens_the_half_width_with_strict_edges() {
    assert!(!super::defence_arc_scaled(0, 128, 64, 0, 6.0));
    assert!(super::defence_arc_scaled(0, 129, 64, 0, 6.0));
    assert!(super::defence_arc_scaled(0, 895, 64, 0, 6.0));
    assert!(!super::defence_arc_scaled(0, 896, 64, 0, 6.0));
    for bearing in [0, 448, 449, 575, 576, 1500] {
        assert_eq!(
            super::defence_arc_scaled(0, bearing, 64, 0, 1.0),
            super::defence_arc(0, bearing, 64, 0)
        );
    }
}

#[test]
fn defence_start_runs_the_executor_before_returning() {
    let mut decision = CombatDecision::default();
    let (mut selected, mut selector, mut flags) = (-1, -1, CombatFlags::from_bits(0x30));
    let input = super::DefenceStartInput {
        slot_present: true,
        selected_player: false,
        cooldown: 0,
        drawing: false,
        sheathing: false,
        fight_lunge_speed: 18,
    };
    let mut effect = None;
    assert!(
        super::start_defence(
            3,
            input,
            &mut selected,
            &mut selector,
            |_, _| panic!("NPC start must not move the player"),
            |selected, selector, requested| {
                assert_eq!((*selected, *selector, requested), (3, 3, 0));
                effect = Some(
                    defence_step(
                        &mut decision,
                        &mut flags,
                        selected,
                        selector,
                        requested,
                        &view(None, None, &|_| Some(97), &|_| false),
                    )?
                    .effect,
                );
                Ok(())
            },
        )
        .unwrap()
    );
    assert_eq!(
        (
            selected,
            selector,
            decision.attack_state,
            decision.aggression,
            flags.bits()
        ),
        (3, 3, ExecutorState::DEFENDING, 40, 1)
    );
    assert_eq!(effect.unwrap().request_group, Some(97));
    assert!(
        !super::start_defence(
            0,
            input,
            &mut selected,
            &mut selector,
            |_, _| panic!("rejected start must not move"),
            |_, _, _| panic!("rejected start must not execute"),
        )
        .unwrap()
    );
}

#[test]
fn player_defence_movement_precedes_executor_and_errors_stop_before_writes() {
    let input = super::DefenceStartInput {
        slot_present: true,
        selected_player: true,
        cooldown: 0,
        drawing: false,
        sheathing: false,
        fight_lunge_speed: 18,
    };
    let (mut selected, mut selector) = (-1, -77);
    let moved = std::cell::Cell::new(false);
    assert!(
        super::start_defence(
            4,
            input,
            &mut selected,
            &mut selector,
            |distance, mode| {
                assert_eq!((distance, mode), (4608, 1));
                moved.set(true);
                Ok(())
            },
            |selected, selector, requested| {
                assert!(moved.get());
                assert_eq!((*selected, *selector, requested), (4, 4, 0));
                *selected = -1;
                Ok(())
            },
        )
        .unwrap()
    );
    assert_eq!((selected, selector), (-1, 4));
    assert!(
        super::start_defence(
            4,
            input,
            &mut selected,
            &mut selector,
            |_, _| anyhow::bail!("movement unavailable"),
            |_, _, _| panic!("unavailable movement must stop before executor"),
        )
        .is_err()
    );
    assert_eq!((selected, selector), (-1, 4));
}

#[test]
fn live_paced_queries_are_lazy_and_retain_counter_writes_on_failure() {
    use super::{PacedDefenceQueries, paced_defence_with_queries};
    struct Queries {
        events: Vec<(usize, &'static str)>,
        arc: bool,
        reach: bool,
        fail_damage: bool,
        fail_timing: bool,
    }
    impl PacedDefenceQueries for Queries {
        fn window(&mut self, slot: usize) -> anyhow::Result<Option<(i32, i32)>> {
            self.events.push((slot, "window"));
            Ok(matches!(slot, 1 | 6).then_some((10, 100)))
        }
        fn in_arc(&mut self, slot: usize) -> anyhow::Result<bool> {
            self.events.push((slot, "arc"));
            Ok(self.arc)
        }
        fn in_reach(&mut self, slot: usize) -> anyhow::Result<bool> {
            self.events.push((slot, "reach"));
            Ok(self.reach)
        }
        fn damage(&mut self, slot: usize) -> anyhow::Result<i32> {
            self.events.push((slot, "damage"));
            anyhow::ensure!(!self.fail_damage, "damage unavailable");
            Ok(3)
        }
        fn near_timing(&mut self, slot: usize) -> anyhow::Result<i32> {
            self.events.push((slot, "timing"));
            anyhow::ensure!(!self.fail_timing, "timing unavailable");
            Ok(7)
        }
    }
    for (distance, arc, reach, alike, fail_damage, fail_timing, expected, counter, fields) in [
        (10, true, true, true, true, true, Some(0), 77, vec![]),
        (100, true, true, true, true, true, Some(0), 77, vec![]),
        (50, false, true, true, true, true, Some(0), 77, vec!["arc"]),
        (
            50,
            true,
            false,
            true,
            true,
            true,
            Some(0),
            77,
            vec!["arc", "reach"],
        ),
        (
            50,
            true,
            true,
            true,
            false,
            true,
            Some(1),
            77,
            vec!["arc", "reach", "damage"],
        ),
        (
            50,
            true,
            true,
            false,
            true,
            false,
            Some(0),
            100,
            vec!["arc", "reach", "timing"],
        ),
        (
            50,
            true,
            true,
            false,
            true,
            true,
            None,
            100,
            vec!["arc", "reach", "timing"],
        ),
        (
            50,
            true,
            true,
            true,
            true,
            false,
            None,
            77,
            vec!["arc", "reach", "damage"],
        ),
    ] {
        let mut queries = Queries {
            events: vec![],
            arc,
            reach,
            fail_damage,
            fail_timing,
        };
        let mut decision = super::CombatDecision {
            defence_pacing: 5,
            defence_counter: 77,
            ..Default::default()
        };
        let result = paced_defence_with_queries(
            &mut decision,
            &mut queries,
            super::PacedDefenceInput {
                distance,
                facing_alike: alike,
                ..paced_input()
            },
        );
        match expected {
            Some(expected) => assert_eq!(result.unwrap(), expected),
            None => assert!(result.is_err()),
        }
        assert_eq!(decision.defence_counter, counter);
        assert_eq!(
            queries
                .events
                .iter()
                .filter(|(_, field)| *field != "window")
                .map(|(slot, field)| {
                    assert_eq!(*slot, 1);
                    *field
                })
                .collect::<Vec<_>>(),
            fields
        );
    }
    let mut queries = Queries {
        events: vec![],
        arc: false,
        reach: true,
        fail_damage: true,
        fail_timing: true,
    };
    let mut decision = super::CombatDecision::default();
    assert_eq!(
        paced_defence_with_queries(
            &mut decision,
            &mut queries,
            super::PacedDefenceInput {
                random_draw: 32767,
                ..paced_input()
            }
        )
        .unwrap(),
        6
    );
    assert_eq!(queries.events.first(), Some(&(6, "window")));
    assert!(!queries.events.contains(&(6, "arc")));
}

fn paced_slot(damage: i32) -> super::PacedDefenceCandidate {
    super::PacedDefenceCandidate {
        defence: super::DefenceCandidate {
            min_range: 0,
            max_range: 100,
            near_timing: 10,
            counter_attack: 0,
        },
        damage,
        in_arc: true,
        in_reach: true,
    }
}

fn paced_input() -> super::PacedDefenceInput {
    super::PacedDefenceInput {
        distance: 50,
        random_draw: 0,
        pacing_sum: 10,
        facing_alike: true,
        target_in_combat_stance: true,
        aggression: 29,
    }
}

#[test]
fn paced_defence_maximum_draw_can_retain_slot_six_without_geometry_admission() {
    let mut slots = [None; 9];
    slots[6] = Some(super::PacedDefenceCandidate {
        in_arc: false,
        in_reach: false,
        ..paced_slot(1)
    });
    let mut decision = super::CombatDecision::default();
    assert_eq!(
        super::paced_defence(
            &mut decision,
            &slots,
            super::PacedDefenceInput {
                random_draw: 32767,
                ..paced_input()
            }
        )
        .unwrap(),
        6
    );
    assert_eq!(decision.defence_counter, 0);
}

#[test]
fn paced_defence_priority_branch_keeps_the_first_highest_positive_priority() {
    let mut slots = [None; 9];
    slots[0] = Some(paced_slot(-1));
    slots[1] = Some(paced_slot(3));
    slots[2] = Some(paced_slot(3));
    slots[3] = Some(paced_slot(2));
    let mut decision = super::CombatDecision {
        defence_pacing: 5,
        ..Default::default()
    };
    assert_eq!(
        super::paced_defence(&mut decision, &slots, paced_input()).unwrap(),
        1
    );
    assert_eq!(
        super::paced_defence(
            &mut decision,
            &slots,
            super::PacedDefenceInput {
                pacing_sum: 9,
                ..paced_input()
            }
        )
        .unwrap(),
        0
    );
}

#[test]
fn paced_defence_armed_branch_changes_counter_but_retains_random_choice() {
    let mut slots = [None; 9];
    slots[1] = Some(paced_slot(3));
    slots[6] = Some(paced_slot(1));
    let mut decision = super::CombatDecision {
        defence_pacing: 5,
        ..Default::default()
    };
    for pacing_sum in [9, 10] {
        assert_eq!(
            super::paced_defence(
                &mut decision,
                &slots,
                super::PacedDefenceInput {
                    random_draw: 32767,
                    facing_alike: false,
                    pacing_sum,
                    ..paced_input()
                }
            )
            .unwrap(),
            6
        );
        assert_eq!(decision.defence_counter, 100);
    }
    assert_eq!(
        super::paced_defence(
            &mut decision,
            &slots,
            super::PacedDefenceInput {
                random_draw: 32767,
                facing_alike: false,
                target_in_combat_stance: false,
                ..paced_input()
            }
        )
        .unwrap(),
        1
    );
}

#[test]
fn paced_defence_checks_only_consumed_divisors_and_rejects_invalid_draws() {
    let mut slots = [None; 9];
    let mut decision = super::CombatDecision::default();
    assert_eq!(
        super::paced_defence(&mut decision, &slots, paced_input()).unwrap(),
        0
    );
    slots[1] = Some(paced_slot(0));
    assert!(super::paced_defence(&mut decision, &slots, paced_input()).is_ok());
    slots[1] = Some(paced_slot(1));
    assert!(super::paced_defence(&mut decision, &slots, paced_input()).is_err());
    decision.defence_pacing = -1;
    assert!(
        super::paced_defence(
            &mut decision,
            &slots,
            super::PacedDefenceInput {
                pacing_sum: i32::MIN,
                ..paced_input()
            }
        )
        .is_err()
    );
    assert!(
        super::paced_defence(
            &mut decision,
            &slots,
            super::PacedDefenceInput {
                random_draw: 32768,
                ..paced_input()
            }
        )
        .is_err()
    );
}

#[test]
fn defence_range_is_strict_and_signed() {
    let candidate = super::DefenceCandidate {
        min_range: -10,
        max_range: 10,
        near_timing: 0,
        counter_attack: 1,
    };
    assert!(!candidate.usable_at(-10));
    assert!(candidate.usable_at(-9));
    assert!(candidate.usable_at(9));
    assert!(!candidate.usable_at(10));
}

#[test]
fn best_and_open_query_only_admitted_metadata_in_original_order() {
    struct Queries {
        calls: Vec<String>,
        fail: &'static str,
    }
    impl DefenceQueries for Queries {
        fn window(&mut self, slot: usize) -> Result<Option<(i32, i32)>> {
            self.calls.push(format!("window{slot}"));
            Ok(match slot {
                0 => Some((100, 200)),
                1 | 2 => Some((0, 100)),
                _ => None,
            })
        }
        fn near_timing(&mut self, slot: usize) -> Result<i32> {
            self.calls.push(format!("timing{slot}"));
            Ok(12)
        }
        fn counter_attack(&mut self, slot: usize) -> Result<i32> {
            self.calls.push(format!("counter{slot}"));
            ensure!(self.fail != "counter", "counter failure");
            Ok(slot as i32)
        }
        fn current_counter_attack(&mut self) -> Result<i32> {
            self.calls.push("current".into());
            ensure!(self.fail != "current", "current failure");
            Ok(0)
        }
    }
    for (open, expected, calls) in [
        (
            false,
            1,
            vec![
                "window0", "window1", "timing1", "window2", "timing2", "window3", "window4",
                "window5", "window6", "window7", "window8",
            ],
        ),
        (
            true,
            2,
            vec![
                "window0", "window1", "counter1", "current", "window2", "counter2", "current",
                "timing2", "window3", "window4", "window5", "window6", "window7", "window8",
            ],
        ),
    ] {
        let mut queries = Queries {
            calls: vec![],
            fail: "",
        };
        assert_eq!(
            pick_defence_with_queries(&mut queries, 50, open).unwrap(),
            Some(expected)
        );
        assert_eq!(queries.calls, calls);
    }
    for (fail, calls) in [
        ("counter", vec!["window0", "window1", "counter1"]),
        ("current", vec!["window0", "window1", "counter1", "current"]),
    ] {
        let mut queries = Queries {
            calls: vec![],
            fail,
        };
        assert!(pick_defence_with_queries(&mut queries, 50, true).is_err());
        assert_eq!(queries.calls, calls);
    }
}

#[test]
fn best_defence_retains_first_tie_and_rejects_timing_ceiling() {
    let candidate = super::DefenceCandidate {
        min_range: 0,
        max_range: 100,
        near_timing: 65536,
        counter_attack: 1,
    };
    let mut slots = [None; 9];
    assert_eq!(super::best_defence(&slots, 50), None);
    slots[0] = Some(candidate);
    assert_eq!(super::best_defence(&slots, 50), None);
    slots[2] = Some(super::DefenceCandidate {
        near_timing: -1,
        ..candidate
    });
    slots[3] = slots[2];
    assert_eq!(super::best_defence(&slots, 50), Some(2));
    assert_eq!(super::best_defence(&slots, 100), None);
}

#[test]
fn extended_defence_slots_map_to_kind_four() {
    for slot in 6..9 {
        let mut slots = [None; 9];
        slots[slot] = Some(super::DefenceCandidate {
            min_range: 0,
            max_range: 100,
            near_timing: 1,
            counter_attack: 2,
        });
        assert_eq!(super::best_defence(&slots, 50), Some(4));
        assert_eq!(super::open_defence(&slots, 50, -1), Some(4));
    }
}

#[test]
fn open_defence_excludes_current_counter_with_wrapping_subtraction() {
    let candidate = super::DefenceCandidate {
        min_range: 0,
        max_range: 100,
        near_timing: 0,
        counter_attack: i32::MIN,
    };
    let mut slots = [None; 9];
    slots[0] = Some(candidate);
    slots[5] = Some(super::DefenceCandidate {
        near_timing: 1,
        counter_attack: 3,
        ..candidate
    });
    assert_eq!(super::open_defence(&slots, 50, i32::MAX), Some(5));
    assert_eq!(super::open_defence(&slots, 50, 2), Some(0));
    slots[5] = None;
    assert_eq!(super::open_defence(&slots, 50, i32::MAX), None);
}

use super::*;

fn run(
    decision: &mut CombatDecision,
    selected: &mut i32,
    pending: &mut i32,
    requested: i32,
    current: Option<i32>,
    group: i32,
) -> AttackStep {
    attack_step(decision, selected, pending, requested, current, || {
        Some(group)
    })
    .unwrap()
}

#[test]
fn an_idle_request_outside_the_move_group_starts_the_attack_and_spends_the_budget() {
    let mut decision = CombatDecision::default();
    let (mut selected, mut pending) = (0, 3);
    let step = run(&mut decision, &mut selected, &mut pending, 0, Some(1), 120);
    assert_eq!(step.effect, AttackEffect::Start { group: 120 });
    assert!(step.active);
    assert_eq!(
        (decision.attack_state, decision.aggression),
        (ExecutorState::ATTACKING, 40)
    );
    assert_eq!((selected, pending), (0, 3));
}

#[test]
fn an_idle_request_already_in_the_move_group_does_nothing() {
    let mut decision = CombatDecision::default();
    let (mut selected, mut pending) = (0, 3);
    let step = run(
        &mut decision,
        &mut selected,
        &mut pending,
        0,
        Some(120),
        120,
    );
    assert_eq!(step.effect, AttackEffect::None);
    assert!(!step.active);
    assert_eq!(
        (decision.attack_state, decision.aggression),
        (ExecutorState::IDLE, 50)
    );
}

#[test]
fn cleanup_without_a_request_never_reads_the_attack_list() {
    let mut decision = CombatDecision::default();
    let (mut selected, mut pending) = (-1, -1);
    let step = attack_step(&mut decision, &mut selected, &mut pending, -1, None, || {
        panic!("no attack record is read")
    })
    .unwrap();
    assert!(!step.active);
}

#[test]
fn an_attack_continues_while_the_actor_stays_in_the_move_group() {
    let mut decision = CombatDecision {
        attack_state: ExecutorState::ATTACKING,
        ..Default::default()
    };
    let (mut selected, mut pending) = (9, 3);
    let step = run(
        &mut decision,
        &mut selected,
        &mut pending,
        -1,
        Some(120),
        120,
    );
    assert!(step.active);
    assert_eq!(
        (decision.attack_state, selected, pending),
        (ExecutorState::ATTACKING, 9, 3)
    );
}

#[test]
fn leaving_the_move_group_ends_the_attack_and_clears_the_selection() {
    let mut decision = CombatDecision {
        attack_state: ExecutorState::ATTACKING,
        ..Default::default()
    };
    let (mut selected, mut pending) = (9, 3);
    let step = run(&mut decision, &mut selected, &mut pending, -1, Some(1), 120);
    assert!(!step.active);
    assert_eq!(
        (decision.attack_state, selected, pending),
        (ExecutorState::IDLE, -1, -1)
    );
    // Another selected index survives the end of the attack.
    let mut decision = CombatDecision {
        attack_state: ExecutorState::ATTACKING,
        ..Default::default()
    };
    let (mut selected, mut pending) = (4, 3);
    run(&mut decision, &mut selected, &mut pending, -1, Some(1), 120);
    assert_eq!((selected, pending), (4, -1));
}

#[test]
fn a_missing_attack_record_is_an_error_not_a_guess() {
    let mut decision = CombatDecision::default();
    let (mut selected, mut pending) = (0, 3);
    assert!(
        attack_step(
            &mut decision,
            &mut selected,
            &mut pending,
            0,
            Some(1),
            || None
        )
        .is_err()
    );
}

fn view<'a>(
    current: Option<i32>,
    pending: Option<i32>,
    groups: &'a dyn Fn(i32) -> Option<i32>,
    chain: &'a dyn Fn(i32) -> bool,
) -> DefenceView<'a> {
    DefenceView {
        current_group: current,
        pending_group: pending,
        defence_group: groups,
        next_motion_populated: chain,
    }
}

#[test]
fn an_idle_defence_request_outside_the_group_starts_it() {
    let mut decision = CombatDecision {
        move_selector: 2,
        ..Default::default()
    };
    let (mut flags, mut selected, mut selector) = (CombatFlags::from_bits(0x13), 0, 0);
    let groups = |_: i32| Some(130);
    let chain = |_: i32| false;
    let step = defence_step(
        &mut decision,
        &mut flags,
        &mut selected,
        &mut selector,
        0,
        &view(Some(1), None, &groups, &chain),
    )
    .unwrap();
    assert_eq!(step.effect.request_group, Some(130));
    assert!(step.effect.mark_animation && step.effect.attack_taunt);
    assert_eq!(decision.attack_state, ExecutorState::DEFENDING);
    assert_eq!(decision.move_selector, 0);
    assert_eq!(decision.aggression, 40);
    // The target mark clears and the intent field gains bit one: 0x13 -> 0x03.
    assert_eq!(flags.bits(), 0x03);
    // The starters set the defence selector before calling, so the defence is active.
    assert!(step.active);
}

#[test]
fn an_idle_request_already_in_the_group_only_resets_the_move_selector() {
    let mut decision = CombatDecision {
        move_selector: 2,
        ..Default::default()
    };
    let (mut flags, mut selected, mut selector) = (CombatFlags::from_bits(0), 0, 0);
    let groups = |_: i32| Some(130);
    let chain = |_: i32| false;
    let step = defence_step(
        &mut decision,
        &mut flags,
        &mut selected,
        &mut selector,
        0,
        &view(Some(130), None, &groups, &chain),
    )
    .unwrap();
    assert_eq!(step.effect, DefenceEffect::default());
    assert_eq!(
        (decision.attack_state, decision.move_selector),
        (ExecutorState::IDLE, 0)
    );
}

#[test]
fn an_active_defence_follows_the_chain_to_the_next_group() {
    let mut decision = CombatDecision {
        attack_state: ExecutorState::DEFENDING,
        move_selector: 0,
        ..Default::default()
    };
    let (mut flags, mut selected, mut selector) = (CombatFlags::from_bits(0), 0, 0);
    let groups = |selector: i32| Some(130 + selector);
    let chain = |_: i32| true;
    let step = defence_step(
        &mut decision,
        &mut flags,
        &mut selected,
        &mut selector,
        -1,
        &view(Some(7), None, &groups, &chain),
    )
    .unwrap();
    assert_eq!(decision.move_selector, 1);
    assert_eq!(step.effect.request_group, Some(131));
    assert!(!step.effect.attack_taunt);
    assert_eq!(flags.bits(), 0x01);
    assert!(step.active);
}

#[test]
fn being_attacked_in_the_last_chain_groups_ends_the_defence() {
    let mut decision = CombatDecision {
        attack_state: ExecutorState::DEFENDING,
        move_selector: 0,
        ..Default::default()
    };
    let (mut flags, mut selected, mut selector) = (CombatFlags::from_bits(0x10), 4, 2);
    let groups = |selector: i32| Some(if selector == 0 { 130 } else { 0x6b });
    let chain = |_: i32| true;
    let step = defence_step(
        &mut decision,
        &mut flags,
        &mut selected,
        &mut selector,
        -1,
        &view(Some(7), None, &groups, &chain),
    )
    .unwrap();
    assert!(!step.active);
    assert_eq!(
        (decision.attack_state, selector, selected),
        (ExecutorState::IDLE, -1, -1)
    );
    assert_eq!(step.effect.request_group, None);
}

#[test]
fn a_defence_without_a_chain_ends_when_the_pending_group_differs() {
    for (pending, ends) in [(Some(130), false), (Some(5), true)] {
        let mut decision = CombatDecision {
            attack_state: ExecutorState::DEFENDING,
            move_selector: 2,
            ..Default::default()
        };
        let (mut flags, mut selected, mut selector) = (CombatFlags::from_bits(0), 9, 3);
        let groups = |_: i32| Some(130);
        let chain = |_: i32| true;
        let step = defence_step(
            &mut decision,
            &mut flags,
            &mut selected,
            &mut selector,
            -1,
            &view(Some(7), pending, &groups, &chain),
        )
        .unwrap();
        assert_eq!(decision.attack_state.is_idle(), ends);
        // A selected index of 9 is never reset by ending a defence.
        assert_eq!(selected, 9);
        assert!(!step.active);
    }
}

fn counter_input() -> CounterAttackInput {
    CounterAttackInput {
        armed: true,
        distance: 500,
        target_window: (100, 900),
        facing_ok: true,
        target_selected: 2,
        own_selected: -1,
        has_defense: true,
        target_marked: false,
        gap_near: 6,
        gap_far: 12,
        counter_index: 3,
        counter_start: 4,
        counter_duration: 20,
        pacing_sum: 10,
        attack_pacing: 10,
        target_selector: 0,
    }
}

fn never() -> i32 {
    panic!("no random draw expected")
}

#[test]
fn counter_pacing_overflow_is_an_error_after_admission() {
    let input = CounterAttackInput {
        pacing_sum: i32::MIN,
        attack_pacing: -1,
        ..counter_input()
    };
    assert!(
        counter_attack(&input, never)
            .unwrap_err()
            .to_string()
            .contains("pacing remainder overflows")
    );
    assert_eq!(
        counter_attack(
            &CounterAttackInput {
                armed: false,
                ..input
            },
            never
        )
        .unwrap(),
        CounterAttack::Idle
    );
}

#[test]
fn the_counter_attack_needs_every_admission_gate() {
    let base = counter_input();
    for blocked in [
        CounterAttackInput {
            armed: false,
            ..base
        },
        CounterAttackInput {
            distance: 100,
            ..base
        },
        CounterAttackInput {
            distance: 900,
            ..base
        },
        CounterAttackInput {
            facing_ok: false,
            ..base
        },
        CounterAttackInput {
            target_selected: -1,
            ..base
        },
        CounterAttackInput {
            target_selected: 9,
            ..base
        },
        CounterAttackInput {
            own_selected: 0,
            ..base
        },
        CounterAttackInput {
            has_defense: false,
            ..base
        },
        CounterAttackInput {
            target_marked: true,
            ..base
        },
    ] {
        assert_eq!(
            counter_attack(&blocked, never).unwrap(),
            CounterAttack::Idle
        );
    }
    assert!(
        counter_attack(
            &CounterAttackInput {
                attack_pacing: 0,
                ..base
            },
            never
        )
        .is_err()
    );
}

#[test]
fn a_fitting_window_attacks_with_the_counter_index() {
    // Remainder 0: min 4 < far 12, reach 24 beyond both gaps, min below the near gap.
    assert_eq!(
        counter_attack(&counter_input(), never).unwrap(),
        CounterAttack::Attack { index: 3 }
    );
    // A far gap that is not positive also satisfies the first test.
    assert_eq!(
        counter_attack(
            &CounterAttackInput {
                gap_far: -2,
                counter_start: 9,
                gap_near: 20,
                ..counter_input()
            },
            never
        )
        .unwrap(),
        CounterAttack::Attack { index: 3 }
    );
}

#[test]
fn a_missed_window_sidesteps_by_the_targets_selector_and_pacing_parity() {
    let miss = CounterAttackInput {
        counter_start: 30,
        ..counter_input()
    };
    assert_eq!(
        counter_attack(&miss, never).unwrap(),
        CounterAttack::Sidestep(Sidestep::Back)
    );
    for (sum, selector, expected) in [
        (10, 3, Sidestep::Right),
        (10, 4, Sidestep::Right),
        (11, 3, Sidestep::Left),
        (11, 4, Sidestep::Left),
    ] {
        // Remainder 0 (sum 10) and 1 (sum 11) both take the first branch.
        let input = CounterAttackInput {
            pacing_sum: sum,
            target_selector: selector,
            ..miss
        };
        assert_eq!(
            counter_attack(&input, never).unwrap(),
            CounterAttack::Sidestep(expected)
        );
    }
}

#[test]
fn a_larger_remainder_uses_two_bounded_random_extensions() {
    let base = CounterAttackInput {
        pacing_sum: 12,
        ..counter_input()
    };
    // Remainder 2: both draws zero give extensions of zero: 4 < 6 and 6 + 0 < 24.
    let mut zeros = [0, 0].into_iter();
    assert_eq!(
        counter_attack(&base, || zeros.next().unwrap()).unwrap(),
        CounterAttack::Attack { index: 3 }
    );
    // The largest draw gives an extension of four: 4 + 4 = 8 is not below the near gap 6.
    assert_eq!(
        counter_attack(&base, || 0x7fff).unwrap(),
        CounterAttack::Idle
    );
    // A reach no larger than the near gap plus the second extension idles.
    let short = CounterAttackInput {
        counter_duration: 1,
        ..base
    };
    let mut zeros = [0, 0].into_iter();
    assert_eq!(
        counter_attack(&short, || zeros.next().unwrap()).unwrap(),
        CounterAttack::Idle
    );
}

#[test]
fn heading_differences_wrap_into_a_half_turn() {
    assert_eq!(heading_difference(10, 2), 8);
    assert_eq!(heading_difference(2, 10), -8);
    assert_eq!(heading_difference(2040, 8), -16);
    assert_eq!(heading_difference(8, 2040), 16);
    assert_eq!(heading_difference(0x400, 0), 0x400);
    assert_eq!(heading_difference(0x401, 0), -0x3ff);
    // Values outside 0..2047 are masked first.
    assert_eq!(heading_difference(2048 + 5, 5), 0);
}

#[test]
fn facing_tests_use_the_original_bands() {
    assert!(facing_each_other(0, 0x400));
    assert!(facing_each_other(0x301, 0));
    assert!(!facing_each_other(0x300, 0));
    assert!(!facing_each_other(0, 0));
    assert!(facing_alike(100, 100 + 0xff));
    assert!(!facing_alike(100, 100 + 0x100));
    assert!(facing_alike(2040, 8));
}

fn defence_input() -> DefenceSelectionInput {
    DefenceSelectionInput {
        armed: true,
        lockout_clear: true,
        own_selected: -1,
        target_in_arc: true,
        distance: 50,
        own_window_far: 400,
        facing_alike: false,
        target_in_combat_stance: true,
        aggression: 29,
        pacing_sum: 10,
        defence_pacing: 5,
        target_selected: 2,
        target_frame: 20,
        target_near: 6,
        target_third: 8,
        own_selector: 0,
    }
}

fn pick(
    decision: &mut CombatDecision,
    flags: &mut CombatFlags,
    input: &DefenceSelectionInput,
    best: Option<i32>,
    open: Option<i32>,
    paced: Option<i32>,
    reach: bool,
) -> Vec<i32> {
    let mut started = Vec::new();
    defence_selection(
        decision,
        flags,
        input,
        &mut DefencePickers {
            best: &mut |_, _| best,
            open: &mut |_, _| open,
            paced: &mut |_, _| paced,
            in_reach: &mut |_| reach,
            start: &mut |_, _, kind| started.push(kind),
        },
    )
    .unwrap();
    started
}

#[test]
fn the_defence_selection_needs_arming_and_a_free_actor_in_range() {
    let base = defence_input();
    for blocked in [
        DefenceSelectionInput {
            armed: false,
            ..base
        },
        DefenceSelectionInput {
            lockout_clear: false,
            ..base
        },
        DefenceSelectionInput {
            target_in_arc: false,
            ..base
        },
        DefenceSelectionInput {
            distance: 400,
            ..base
        },
    ] {
        let mut decision = CombatDecision::default();
        let mut flags = CombatFlags::from_bits(0);
        let started = pick(
            &mut decision,
            &mut flags,
            &blocked,
            Some(1),
            Some(1),
            Some(1),
            true,
        );
        assert!(started.is_empty());
        assert_eq!((flags.bits(), decision.defence_counter), (0, 0));
    }
}

#[test]
fn a_swing_past_the_ranges_starts_the_best_defence_and_the_counter_follows_the_facing() {
    let mut decision = CombatDecision::default();
    let mut flags = CombatFlags::from_bits(0);
    // Pacing 10 % 5 == 0 and frame 20 > 6 + 8; the counter is 129 - 29 = 100 (10 % 100 != 0).
    let started = pick(
        &mut decision,
        &mut flags,
        &defence_input(),
        Some(3),
        None,
        Some(4),
        true,
    );
    assert_eq!(started, vec![3]);
    assert_eq!(decision.defence_counter, 100);
    assert_eq!(flags.bits(), 1);
    // Facing alike sets the counter to one, so the paced pick also starts.
    let mut decision = CombatDecision::default();
    let mut flags = CombatFlags::from_bits(0);
    let alike = DefenceSelectionInput {
        facing_alike: true,
        ..defence_input()
    };
    let started = pick(
        &mut decision,
        &mut flags,
        &alike,
        Some(3),
        None,
        Some(4),
        true,
    );
    assert_eq!((started, decision.defence_counter), (vec![3, 4], 1));
    // A pick out of reach starts nothing but the intent still rises.
    let mut decision = CombatDecision::default();
    let mut flags = CombatFlags::from_bits(0);
    let started = pick(
        &mut decision,
        &mut flags,
        &defence_input(),
        Some(3),
        None,
        Some(4),
        false,
    );
    assert!(started.is_empty());
    assert_eq!(flags.bits(), 1);
}

#[test]
fn a_target_on_move_nine_gets_the_open_pick_and_an_idle_target_none() {
    let nine = DefenceSelectionInput {
        target_selected: 9,
        ..defence_input()
    };
    let mut decision = CombatDecision::default();
    let mut flags = CombatFlags::from_bits(0);
    assert_eq!(
        pick(
            &mut decision,
            &mut flags,
            &nine,
            Some(3),
            Some(5),
            None,
            true
        ),
        vec![5]
    );
    let idle = DefenceSelectionInput {
        target_selected: -1,
        ..defence_input()
    };
    let mut decision = CombatDecision::default();
    let mut flags = CombatFlags::from_bits(0);
    assert!(
        pick(
            &mut decision,
            &mut flags,
            &idle,
            Some(3),
            Some(5),
            None,
            true
        )
        .is_empty()
    );
}

#[test]
fn with_a_move_already_selected_the_selector_chains_to_the_next_kind() {
    for (selector, expected) in [(0, vec![1]), (1, vec![2]), (2, vec![])] {
        let mut decision = CombatDecision {
            defence_counter: 5,
            ..Default::default()
        };
        let mut flags = CombatFlags::from_bits(0);
        let input = DefenceSelectionInput {
            own_selected: 0,
            own_selector: selector,
            ..defence_input()
        };
        let started = pick(&mut decision, &mut flags, &input, None, None, None, true);
        assert_eq!(started, expected);
        assert_eq!(flags.bits(), u8::from(!expected.is_empty()));
    }
    // A nonzero counter remainder does nothing.
    let mut decision = CombatDecision {
        defence_counter: 3,
        ..Default::default()
    };
    let mut flags = CombatFlags::from_bits(0);
    let input = DefenceSelectionInput {
        own_selected: 0,
        ..defence_input()
    };
    assert!(pick(&mut decision, &mut flags, &input, None, None, None, true).is_empty());
}

#[test]
fn defence_counter_uses_facing_or_a_target_outside_combat_stance() {
    for (alike, stance, counter) in [
        (false, false, 1),
        (false, true, 100),
        (true, false, 1),
        (true, true, 1),
    ] {
        let input = DefenceSelectionInput {
            facing_alike: alike,
            target_in_combat_stance: stance,
            ..defence_input()
        };
        let mut decision = CombatDecision::default();
        let mut flags = CombatFlags::from_bits(0xa2);
        pick(&mut decision, &mut flags, &input, None, None, None, true);
        assert_eq!(decision.defence_counter, counter);
        assert_eq!(flags.bits(), 0xa3);
    }
}

#[test]
fn defence_selection_applies_a_start_before_the_next_picker_reads_state() {
    let input = DefenceSelectionInput {
        facing_alike: true,
        ..defence_input()
    };
    let mut decision = CombatDecision::default();
    let mut flags = CombatFlags::from_bits(0xa0);
    let mut starts = Vec::new();
    defence_selection(
        &mut decision,
        &mut flags,
        &input,
        &mut DefencePickers {
            best: &mut |_, flags| {
                assert_eq!(flags.bits(), 0xa1);
                Some(3)
            },
            open: &mut |_, _| panic!("open pick is not admitted"),
            paced: &mut |decision, flags| {
                assert_eq!(
                    (decision.attack_state, flags.bits()),
                    (ExecutorState::DEFENDING, 0xb1)
                );
                Some(4)
            },
            in_reach: &mut |_| true,
            start: &mut |decision, flags, kind| {
                decision.attack_state = ExecutorState::DEFENDING;
                flags.insert(CombatFlags::ATTACKED);
                starts.push(kind);
            },
        },
    )
    .unwrap();
    assert_eq!(starts, [3, 4]);
    assert_eq!(flags.bits(), 0xb1);
}

#[test]
fn defence_selection_checks_only_divisors_used_by_the_admitted_branch() {
    for input in [
        DefenceSelectionInput {
            armed: false,
            ..defence_input()
        },
        DefenceSelectionInput {
            target_in_arc: false,
            ..defence_input()
        },
        DefenceSelectionInput {
            own_selected: 0,
            ..defence_input()
        },
    ] {
        let input = DefenceSelectionInput {
            defence_pacing: 0,
            ..input
        };
        let mut decision = CombatDecision {
            defence_counter: 5,
            ..Default::default()
        };
        let mut flags = CombatFlags::from_bits(0);
        let starts = pick(&mut decision, &mut flags, &input, None, None, None, true);
        assert_eq!(
            starts,
            if input.own_selected == 0 {
                vec![1]
            } else {
                vec![]
            }
        );
    }
    for (sum, pacing, selected, counter) in [
        (10, 0, -1, 5),
        (i32::MIN, -1, -1, 5),
        (10, 5, 0, 0),
        (i32::MIN, 5, 0, -1),
    ] {
        let input = DefenceSelectionInput {
            pacing_sum: sum,
            defence_pacing: pacing,
            own_selected: selected,
            ..defence_input()
        };
        let mut decision = CombatDecision {
            defence_counter: counter,
            ..Default::default()
        };
        let mut flags = CombatFlags::from_bits(0);
        let result = defence_selection(
            &mut decision,
            &mut flags,
            &input,
            &mut DefencePickers {
                best: &mut |_, _| panic!("invalid division must not pick"),
                open: &mut |_, _| panic!("invalid division must not pick"),
                paced: &mut |_, _| panic!("invalid division must not pick"),
                in_reach: &mut |_| panic!("invalid division must not test reach"),
                start: &mut |_, _, _| panic!("invalid division must not start"),
            },
        );
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("defence selection")
        );
    }
}

#[test]
fn defence_selection_requires_a_strictly_later_frame_and_keeps_independent_pacing() {
    for (frame, sum, expected, flags) in [
        (14, 10, vec![], 0xa0),
        (15, 10, vec![3], 0xa1),
        (14, 100, vec![4], 0xa1),
        (20, 3, vec![], 0xa0),
    ] {
        let input = DefenceSelectionInput {
            target_frame: frame,
            pacing_sum: sum,
            ..defence_input()
        };
        let mut decision = CombatDecision::default();
        let mut actual_flags = CombatFlags::from_bits(0xa0);
        assert_eq!(
            pick(
                &mut decision,
                &mut actual_flags,
                &input,
                Some(3),
                Some(5),
                Some(4),
                true
            ),
            expected
        );
        assert_eq!(actual_flags.bits(), flags);
    }
}
#[derive(Default)]
struct FallibleSelectionServices {
    fail: &'static str,
    events: Vec<String>,
}
impl FallibleSelectionServices {
    fn visit(&mut self, name: String) -> Result<()> {
        self.events.push(name.clone());
        anyhow::ensure!(name != self.fail, "injected {name}");
        Ok(())
    }
}
impl DefenceSelectionServices for FallibleSelectionServices {
    fn best(&mut self, d: &mut CombatDecision, flags: CombatFlags) -> Result<Option<i32>> {
        assert_eq!(flags.bits(), 0xa1);
        d.aggression = 11;
        self.visit("best".into())?;
        Ok(Some(3))
    }
    fn open(&mut self, _: &mut CombatDecision, _: CombatFlags) -> Result<Option<i32>> {
        anyhow::bail!("unadmitted open")
    }
    fn paced(&mut self, d: &mut CombatDecision, flags: CombatFlags) -> Result<Option<i32>> {
        assert_eq!(
            (d.attack_state, flags.bits()),
            (ExecutorState::DEFENDING, 0xb1)
        );
        d.defence_counter = 7;
        self.visit("paced".into())?;
        Ok(Some(4))
    }
    fn in_reach(&mut self, kind: i32) -> Result<bool> {
        self.visit(format!("reach{kind}"))?;
        Ok(true)
    }
    fn start(&mut self, d: &mut CombatDecision, flags: &mut CombatFlags, kind: i32) -> Result<()> {
        if kind == 4 {
            assert_eq!(d.defence_counter, 7);
        }
        d.attack_state = ExecutorState::DEFENDING;
        flags.insert(CombatFlags::ATTACKED);
        self.visit(format!("start{kind}"))
    }
}
fn fallible_selection_input() -> DefenceSelectionInput {
    DefenceSelectionInput {
        armed: true,
        lockout_clear: true,
        own_selected: -1,
        target_in_arc: true,
        distance: 50,
        own_window_far: 400,
        facing_alike: true,
        target_in_combat_stance: true,
        aggression: 29,
        pacing_sum: 10,
        defence_pacing: 5,
        target_selected: 2,
        target_frame: 20,
        target_near: 6,
        target_third: 8,
        own_selector: 0,
    }
}
#[test]
fn synchronous_starts_and_paced_mutations_are_visible() {
    let (mut d, mut flags, mut owner) = (
        CombatDecision::default(),
        CombatFlags::from_bits(0xa0),
        FallibleSelectionServices::default(),
    );
    defence_selection(&mut d, &mut flags, &fallible_selection_input(), &mut owner).unwrap();
    assert_eq!(
        owner.events,
        ["best", "reach3", "start3", "paced", "reach4", "start4"]
    );
    assert_eq!(
        (
            d.attack_state,
            d.defence_counter,
            d.aggression,
            flags.bits()
        ),
        (ExecutorState::DEFENDING, 7, 11, 0xb1)
    );
}
#[test]
fn each_service_error_stops_later_work_without_rollback() {
    let all = ["best", "reach3", "start3", "paced", "reach4", "start4"];
    for (index, fail) in all.iter().enumerate() {
        let (mut d, mut flags) = (CombatDecision::default(), CombatFlags::from_bits(0xa0));
        let mut owner = FallibleSelectionServices {
            fail,
            ..Default::default()
        };
        assert!(
            defence_selection(&mut d, &mut flags, &fallible_selection_input(), &mut owner)
                .unwrap_err()
                .to_string()
                .contains(fail)
        );
        assert_eq!(owner.events, all[..=index]);
        assert_eq!(d.aggression, 11);
        assert_eq!(d.defence_counter, if index >= 3 { 7 } else { 1 });
        assert_eq!(flags.bits(), if index >= 2 { 0xb1 } else { 0xa1 });
        assert_eq!(
            d.attack_state,
            if index >= 2 {
                ExecutorState::DEFENDING
            } else {
                ExecutorState::IDLE
            }
        );
    }
}
#[test]
fn selected_move_uses_the_same_fallible_starter() {
    let (mut d, mut flags) = (
        CombatDecision {
            defence_counter: 5,
            ..Default::default()
        },
        CombatFlags::from_bits(0xa0),
    );
    let mut owner = FallibleSelectionServices {
        fail: "start2",
        ..Default::default()
    };
    assert!(
        defence_selection(
            &mut d,
            &mut flags,
            &DefenceSelectionInput {
                own_selected: 2,
                own_selector: 1,
                ..fallible_selection_input()
            },
            &mut owner
        )
        .is_err()
    );
    assert_eq!(owner.events, ["start2"]);
    assert_eq!(
        (d.attack_state, flags.bits()),
        (ExecutorState::DEFENDING, 0xb1)
    );
}
