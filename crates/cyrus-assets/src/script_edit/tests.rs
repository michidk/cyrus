//! Tests for `script_edit`.
use super::*;

fn definition() -> SoupDef {
    rgpre::import::soup_def::parse_soup_def(
        "[functions]\n\
             function\tNothing\tparms 0\n\
             function\tAddLog\tparms 1\n\
             function\tSetStrength\tparms 1\n\
             function\tHaveItem\tparms 1\n\
             function\tMoveMarker\tparms 2\n\
             [refs]\n[equates]\n\
             [flags]\n\
             bool\tafter_iszara\t0\n\
             bool\tFlagshipStory\t0\n",
    )
    .expect("definition")
}

fn step(operation: Operation, next: u32) -> Step {
    Step { next, operation }
}

fn log(label: i32) -> Operation {
    Operation::Call {
        call: Call {
            function_id: 1,
            kind: CallKind::Function,
            target: Object::Me,
            function: Native::AddLog,
            arguments: vec![Value::Integer { value: label }],
        },
    }
}

/// `0: AddLog(1)  10: AddLog(2)  20: End`
fn program() -> Program {
    Program {
        version: 4,
        entry: 0,
        variables: vec![0; 8],
        strings: vec!["vile".into()],
        steps: BTreeMap::from([
            (0, step(log(1), 10)),
            (10, step(log(2), 20)),
            (20, step(Operation::End { target: 0 }, 21)),
        ]),
    }
}

fn edit(at: u32, action: EditAction) -> ScriptEdit {
    ScriptEdit { at, action }
}

fn never_decodes(_: u32) -> Result<BTreeMap<u32, Step>> {
    bail!("nothing to decode")
}

fn run(program: &mut Program, edits: &[ScriptEdit]) -> Result<usize> {
    apply(
        program,
        &definition(),
        edits,
        &BTreeMap::new(),
        22,
        &never_decodes,
    )
}

/// The operations executed from `from` in order, following jumps, until an `End`.
fn trace(program: &Program, from: u32, flags: &[(usize, i32)]) -> Vec<String> {
    let mut flags: BTreeMap<usize, i32> = flags.iter().copied().collect();
    let mut out = Vec::new();
    let mut at = from;
    for _ in 0..64 {
        let step = &program.steps[&at];
        match &step.operation {
            Operation::Goto { target } => at = *target,
            Operation::End { .. } => return out,
            Operation::If { conditions, target } => {
                let [condition] = &conditions[..] else {
                    panic!("one condition expected");
                };
                let read = |value: &Value| match value {
                    Value::Integer { value } => *value,
                    Value::Read {
                        place: Place::Flag { index },
                    } => flags.get(&usize::from(*index)).copied().unwrap_or(0),
                    other => panic!("{other:?}"),
                };
                at = if read(&condition.lhs) == read(&condition.rhs) {
                    step.next
                } else {
                    *target
                };
            }
            Operation::Assign {
                destination: Place::Flag { index },
                formula,
            } => {
                let Value::Integer { value } = formula.first else {
                    panic!("literal expected");
                };
                flags.insert(usize::from(*index), value);
                out.push(format!("flag{index} = {value}"));
                at = step.next;
            }
            Operation::Call { call } => {
                out.push(format!("{}({:?})", call.function, call.arguments));
                at = step.next;
            }
            other => panic!("{other:?}"),
        }
    }
    panic!("no End reached");
}

#[test]
fn insert_after_runs_between_the_statement_and_its_successor() {
    let mut program = program();
    let edits = [edit(
        0,
        EditAction::InsertAfter(vec!["FlagshipStory = 1".into()]),
    )];
    run(&mut program, &edits).unwrap();
    program.validate().unwrap();
    assert_eq!(
        trace(&program, 0, &[]),
        [
            "AddLog([Integer { value: 1 }])",
            "flag1 = 1",
            "AddLog([Integer { value: 2 }])"
        ]
    );
}

#[test]
fn insert_before_runs_for_every_jump_to_the_statement() {
    let mut program = program();
    let edits = [edit(
        10,
        EditAction::InsertBefore(vec!["after_iszara = 1".into()]),
    )];
    run(&mut program, &edits).unwrap();
    program.validate().unwrap();
    assert_eq!(trace(&program, 0, &[]).len(), 3);
    assert_eq!(
        trace(&program, 10, &[]),
        ["flag0 = 1", "AddLog([Integer { value: 2 }])"],
        "a jump to the offset reaches the inserted statement first"
    );
}

#[test]
fn an_inserted_if_runs_its_body_only_when_the_condition_holds() {
    let mut program = program();
    let edits = [edit(
        0,
        EditAction::InsertAfter(vec![
            "if after_iszara = 1 { AddLog(\"$105\") FlagshipStory = 1 }".into(),
        ]),
    )];
    run(&mut program, &edits).unwrap();
    program.validate().unwrap();
    let label = i32::from_le_bytes(*b"$105");
    assert_eq!(
        trace(&program, 0, &[(0, 1)]),
        [
            "AddLog([Integer { value: 1 }])".to_owned(),
            format!("AddLog([Integer {{ value: {label} }}])"),
            "flag1 = 1".to_owned(),
            "AddLog([Integer { value: 2 }])".to_owned()
        ]
    );
    assert_eq!(trace(&program, 0, &[(0, 0)]).len(), 2);
}

#[test]
fn a_goto_into_code_nothing_reached_decodes_it_and_fresh_offsets_stay_clear_of_it() {
    let mut program = program();
    let decode = |at: u32| -> Result<BTreeMap<u32, Step>> {
        assert_eq!(at, 30);
        Ok(BTreeMap::from([
            (30, step(log(9), 40)),
            (40, step(Operation::End { target: 30 }, 41)),
        ]))
    };
    apply(
        &mut program,
        &definition(),
        &[edit(0, EditAction::InsertAfter(vec!["goto 30".into()]))],
        &BTreeMap::new(),
        45,
        &decode,
    )
    .unwrap();
    program.validate().unwrap();
    assert_eq!(
        trace(&program, 0, &[]),
        [
            "AddLog([Integer { value: 1 }])",
            "AddLog([Integer { value: 9 }])"
        ]
    );
    let inserted: Vec<u32> = program.steps.keys().copied().filter(|&k| k > 40).collect();
    assert!(inserted.iter().all(|&k| k >= 45), "{inserted:?}");
}

#[test]
fn replace_and_delete_keep_the_flow_through_the_offset() {
    let mut program = program();
    run(
        &mut program,
        &[
            edit(0, EditAction::Replace(vec!["FlagshipStory = 1".into()])),
            edit(10, EditAction::Delete(true)),
        ],
    )
    .unwrap();
    program.validate().unwrap();
    assert_eq!(trace(&program, 0, &[]), ["flag1 = 1"]);
}

#[test]
fn several_edits_name_original_offsets() {
    let mut program = program();
    run(
        &mut program,
        &[
            edit(
                10,
                EditAction::InsertBefore(vec!["after_iszara = 1".into()]),
            ),
            edit(
                10,
                EditAction::SetArgument {
                    index: 0,
                    value: "7".into(),
                },
            ),
        ],
    )
    .unwrap();
    assert_eq!(
        trace(&program, 0, &[]),
        [
            "AddLog([Integer { value: 1 }])",
            "flag0 = 1",
            "AddLog([Integer { value: 7 }])"
        ],
        "the argument edit reaches the original statement, not the inserted one"
    );
}

#[test]
fn a_receiver_is_set_and_retargeted_by_name() {
    let mut program = program();
    program.steps.insert(
        0,
        step(
            Operation::ObjectCall {
                call: Call {
                    function_id: 4,
                    kind: CallKind::Task,
                    target: Object::Named { string: 0 },
                    function: Native::MoveMarker,
                    arguments: vec![Value::Integer { value: 1 }, Value::Integer { value: 2 }],
                },
            },
            10,
        ),
    );
    let mut again = program.clone();
    apply(
        &mut program,
        &definition(),
        &[],
        &BTreeMap::from([("VILE".to_owned(), "viledog".to_owned())]),
        22,
        &never_decodes,
    )
    .unwrap();
    assert_eq!(program.strings, ["vile", "viledog"]);
    let Operation::ObjectCall { call } = &program.steps[&0].operation else {
        panic!("an object call");
    };
    assert_eq!(call.target, Object::Named { string: 1 });
    run(
        &mut again,
        &[edit(0, EditAction::SetTarget("Dramball".into()))],
    )
    .unwrap();
    let Operation::ObjectCall { call } = &again.steps[&0].operation else {
        panic!("an object call");
    };
    assert_eq!(call.target, Object::Named { string: 1 });
    assert_eq!(again.strings[1], "Dramball");
}

#[test]
fn branch_to_redirects_an_if_into_code_nothing_reached() {
    let mut program = program();
    program.steps.insert(
        0,
        step(
            Operation::If {
                conditions: vec![Condition {
                    lhs: Value::Read {
                        place: Place::Flag { index: 0 },
                    },
                    comparison: 0,
                    rhs: Value::Integer { value: 1 },
                    conjunction: 0,
                }],
                target: 20,
            },
            10,
        ),
    );
    let decode = |at: u32| -> Result<BTreeMap<u32, Step>> {
        assert_eq!(at, 30);
        Ok(BTreeMap::from([
            (30, step(log(9), 40)),
            (40, step(Operation::End { target: 0 }, 41)),
        ]))
    };
    let edits = [edit(0, EditAction::BranchTo(30))];
    apply(
        &mut program,
        &definition(),
        &edits,
        &BTreeMap::new(),
        45,
        &decode,
    )
    .unwrap();
    program.validate().unwrap();
    assert_eq!(
        trace(&program, 0, &[(0, 1)]).len(),
        1,
        "the true branch is unchanged"
    );
    assert_eq!(
        trace(&program, 0, &[(0, 0)]),
        ["AddLog([Integer { value: 9 }])"],
        "the false branch runs the decoded code"
    );
    let error = format!(
        "{:#}",
        run(&mut self::program(), &[edit(10, EditAction::BranchTo(0))]).unwrap_err()
    );
    assert!(error.contains("neither an if nor a goto"), "{error}");
}

#[test]
fn the_conditions_of_an_if_are_replaced() {
    let mut program = program();
    program.steps.insert(
        0,
        step(
            Operation::If {
                conditions: vec![Condition {
                    lhs: Value::Read {
                        place: Place::Flag { index: 0 },
                    },
                    comparison: 2,
                    rhs: Value::Integer { value: 1 },
                    conjunction: 0,
                }],
                target: 20,
            },
            10,
        ),
    );
    run(
        &mut program,
        &[edit(
            0,
            EditAction::Condition("after_iszara = 1 and var3 >= 2".into()),
        )],
    )
    .unwrap();
    let Operation::If { conditions, target } = &program.steps[&0].operation else {
        panic!("an if");
    };
    assert_eq!(*target, 20);
    let shape: Vec<_> = conditions
        .iter()
        .map(|c| (c.comparison, c.conjunction))
        .collect();
    assert_eq!(shape, [(0, 1), (5, 0)]);
}

#[test]
fn mistakes_name_what_is_wrong() {
    let cases: [(EditAction, &str); 6] = [
        (
            EditAction::InsertAfter(vec!["NoSuchFlag = 1".into()]),
            "neither a script variable",
        ),
        (
            EditAction::InsertAfter(vec!["Nothing(1)".into()]),
            "takes 0 arguments",
        ),
        (
            EditAction::InsertAfter(vec!["AddLog(\"abc\")".into()]),
            "four characters",
        ),
        (
            EditAction::InsertAfter(vec!["after_iszara = ".into()]),
            "expected a value",
        ),
        (EditAction::SetTarget("x".into()), "not a call"),
        (
            EditAction::Condition("after_iszara = 1".into()),
            "not an if",
        ),
    ];
    for (action, expected) in cases {
        // Statement 20 is the End: calls and ifs are not there, and nothing follows it.
        let at = if expected.contains("not a call") || expected.contains("not an if") {
            20
        } else {
            0
        };
        let error = format!(
            "{:#}",
            run(&mut program(), &[edit(at, action)]).unwrap_err()
        );
        assert!(error.contains(expected), "{expected}: {error}");
        assert!(error.contains(&format!("edit at {at}")), "{error}");
    }
    let error = format!(
        "{:#}",
        run(
            &mut program(),
            &[edit(
                20,
                EditAction::InsertAfter(vec!["FlagshipStory = 1".into()])
            )]
        )
        .unwrap_err()
    );
    assert!(error.contains("does not continue"), "{error}");
}

#[test]
fn a_manifest_writes_edits_as_toml() {
    #[derive(Deserialize)]
    struct Manifest {
        edit: Vec<ScriptEdit>,
    }
    let manifest: Manifest = toml::from_str(
        r#"
            [[edit]]
            at = 16
            insert-after = ['Player.SetStrength(250)']
            [[edit]]
            at = 90
            set-argument = { index = 0, value = '"?sec"' }
            [[edit]]
            at = 40
            delete = true
            "#,
    )
    .unwrap();
    assert_eq!(manifest.edit.len(), 3);
    assert_eq!(
        manifest.edit[1].action,
        EditAction::SetArgument {
            index: 0,
            value: "\"?sec\"".into()
        }
    );
}
