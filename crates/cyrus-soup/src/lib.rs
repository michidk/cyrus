//! Explicit SOUP invocation, continuations and values from preservation's engine contract.
#![deny(clippy::unwrap_used)]
mod animation_group;
mod attribute;
mod native;
mod property;
pub use animation_group::AnimationGroup;
pub use attribute::{Attribute, Attributes};
pub use native::Native;
pub use property::Property;
pub mod persistence;
pub mod program;
mod routing;
mod tasks;
pub use tasks::{TaskSlotField, TaskSlotProperty};
mod values;
use crate::program::{CallKind, Object, Operation, Place, Program};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A caller selects an eligible stage; this crate supplies no production clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Thread {
    Main,
    Interrupt,
}
impl Thread {
    fn index(self) -> usize {
        match self {
            Self::Main => 0,
            Self::Interrupt => 1,
        }
    }
}

/// Host targets retain semantic identities rather than renderer entities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    Me,
    Player,
    Camera,
    Named(String),
    Actor(ActorReference),
}

/// Host-owned actor identity. These fields are logical allocation identities,
/// never original addresses, runtime object identifiers or renderer handles.
/// Hosts validate liveness on use and explicitly rebind identities on restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActorReference {
    pub generation: u64,
    pub index: usize,
}

/// A stored VM word has numeric or actor-reference semantics. Integer snapshots
/// retain their existing representation; references serialize logical identities.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ScriptValue {
    Integer(i32),
    Actor(ActorReference),
}
impl ScriptValue {
    pub fn integer(self) -> Result<i32> {
        match self {
            Self::Integer(value) => Ok(value),
            Self::Actor(_) => anyhow::bail!("actor reference cannot be used as an integer"),
        }
    }
    pub fn actor(self) -> Result<ActorReference> {
        match self {
            Self::Actor(reference) => Ok(reference),
            Self::Integer(_) => {
                anyhow::bail!("actor reference required; integer is not an actor identity")
            }
        }
    }
}
impl PartialEq<i32> for ScriptValue {
    fn eq(&self, other: &i32) -> bool {
        matches!(self, Self::Integer(value) if value == other)
    }
}
impl From<ScriptValue> for Argument {
    fn from(value: ScriptValue) -> Self {
        match value {
            ScriptValue::Integer(value) => Self::Integer(value),
            ScriptValue::Actor(reference) => Self::Actor(reference),
        }
    }
}
impl Argument {
    pub fn scalar(&self) -> Result<ScriptValue> {
        match self {
            Self::Integer(value) => Ok(ScriptValue::Integer(*value)),
            Self::Actor(reference) => Ok(ScriptValue::Actor(*reference)),
            Self::String(_) => anyhow::bail!("scalar operand required"),
        }
    }
    pub fn actor(&self) -> Result<ActorReference> {
        self.scalar()?.actor()
    }
}

/// Byte offset of a program's base within its world's RASC data, not a runtime pointer.
/// All interacting runtimes must use the same RASC allocation's offset domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CodeOrigin(pub u32);

/// Encoded task identity retains its source when routed to another actor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSource {
    pub origin: CodeOrigin,
    pub instruction: u32,
    pub object_call: bool,
    pub thread: Thread,
}
impl TaskSource {
    /// Task operand offset in the shared RASC code domain, checked for overflow.
    pub fn operand(self) -> Result<u32> {
        self.origin
            .0
            .checked_add(self.instruction)
            .and_then(|value| value.checked_add(if self.object_call { 4 } else { 1 }))
            .context("task operand identity overflow")
    }
}

/// Routing either resolves to this instance or finishes synchronously on another one.
pub enum Route {
    Here,
    /// None preserves a completed effect whose numeric result is unsupported.
    Complete(Option<i32>),
}

/// Numeric bit patterns remain intact until a native handler interprets their units.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Argument {
    Integer(i32),
    Actor(ActorReference),
    String(String),
}
impl Argument {
    pub fn integer(&self) -> Result<i32> {
        match self {
            Self::Integer(value) => Ok(*value),
            _ => anyhow::bail!("integer operand required"),
        }
    }
}

/// Functions complete directly; tasks always retain a token until a later task pass.
/// A token identifies actor-owned native state, never an audio/entity handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallResult {
    Complete(i32),
    /// The effect completed, but no portable numeric result is established.
    /// Statements may discard it; consuming it as a value is unsupported.
    CompleteWithoutValue,
    Pending(u64),
    /// Function-only: complete with the value after cancelling and clearing every task slot of the
    /// calling actor at once, without invoking any task handler (`KillMyTasks`).
    CompleteAfterClearingTasks(i32),
    /// Task or multitask call whose handler returned zero on its first invocation: the call
    /// completes at once and no task slot is retained.
    CompleteTask,
}

/// Native task input follows preservation's counter and unpaused-slot rules.
/// Function calls have no established elapsed input. Scale is supplied explicitly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Invocation {
    pub elapsed: Option<i32>,
    pub unpaused_tasks: usize,
    pub unpaused_blocking_tasks: usize,
}

/// Native dispatch provenance controls the original command scratch setup.
/// Hooks preserve it; object function values retain the point command value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeCallSite {
    Statement(Option<TaskSource>),
    FunctionValue,
    ObjectFunctionValue,
    Hook,
}
impl NativeCallSite {
    pub fn task_source(self) -> Option<TaskSource> {
        match self {
            Self::Statement(source) => source,
            _ => None,
        }
    }
}

/// Immediate state changes occur synchronously. Unsupported services return an error.
/// Task tokens must remain valid only for their owning world/actor generation.
pub trait Host {
    fn call(
        &mut self,
        target: &Target,
        kind: CallKind,
        function: Native,
        arguments: &[Argument],
        invocation: Invocation,
        flags: &mut [i32],
    ) -> Result<CallResult>;
    /// Active task operands are evaluated again on each eligible task invocation.
    fn poll(
        &mut self,
        task: u64,
        arguments: &[Argument],
        invocation: Invocation,
        flags: &mut [i32],
    ) -> Result<bool>;
    /// Normal interpreter entry replaces the session source before entry/task gates.
    /// Hosts sharing actors retain this immutable program with their source identity.
    fn establish_native_source(&mut self, _: CodeOrigin, _: Arc<Program>) {}
    /// The actor reference a function that just completed with [`CallResult::CompleteWithoutValue`]
    /// returned, taken once by the value site that consumed the call. The original returns an
    /// actor pointer; hosts expose it as a typed reference, never as a number.
    fn take_actor_result(&mut self) -> Option<ActorReference> {
        None
    }
    /// Native strings use the retained source, independently of the receiver.
    /// The default supports isolated hosts without a shared actor session.
    fn native_string_parameter(&mut self, index: u32, strings: &[String]) -> Result<String> {
        strings
            .get(index as usize)
            .cloned()
            .context("script string absent")
    }
    /// Applies call-site command setup before evaluating native operands.
    fn prepare_native_command(&mut self, _: NativeCallSite) {}
    /// Restore one of six retained slots and publish its elapsed value before operand evaluation.
    /// `elapsed` is absent when the caller has not supplied a frame scale.
    fn load_native_command(&mut self, _: usize, _: Option<i32>) {}
    /// Retain current command state, including empty and paused slots.
    fn save_native_command(&mut self, _: usize, _: &mut u8) {}
    /// Resolves an object before evaluating its native operands. Routed tasks belong to the receiver.
    fn route(
        &mut self,
        target: &Target,
        call: &crate::program::Call,
        strings: &[String],
        site: NativeCallSite,
        flags: &mut [i32],
    ) -> Result<Route> {
        let _ = (call, strings, site, flags);
        anyhow::ensure!(
            target == &Target::Me,
            "object target {target:?} routing unsupported"
        );
        Ok(Route::Here)
    }
    /// Retrieves the encoded call retained by a foreign task, never receiver instructions.
    fn task_call(&mut self, origin: CodeOrigin, instruction: u32) -> Result<crate::program::Call> {
        anyhow::bail!(
            "task source {} instruction {instruction} unavailable",
            origin.0
        )
    }
    /// Removes task bookkeeping without reversing already issued effects.
    fn cancel(&mut self, task: u64) -> Result<()> {
        anyhow::bail!("task {task} cancellation unsupported")
    }
    /// Typed property boundary. Numeric-only hosts need no reference encoding.
    fn read_value(&mut self, target: &Target, reference: u16) -> Result<ScriptValue> {
        self.read_property(target, reference)
            .map(ScriptValue::Integer)
    }
    /// Names the task slot field a property reference reads or writes, if it is one. The running
    /// runtime serves its own slots itself; the host reaches every other actor's.
    fn task_slot_property(
        &mut self,
        target: &Target,
        reference: u16,
    ) -> Result<Option<tasks::TaskSlotProperty>> {
        let _ = (target, reference);
        Ok(None)
    }
    fn read_property(&mut self, target: &Target, reference: u16) -> Result<i32> {
        anyhow::bail!("property {target:?}.{reference} unsupported")
    }
    fn write_property(&mut self, target: &Target, reference: u16, _: i32) -> Result<()> {
        anyhow::bail!("property {target:?}.{reference} unsupported")
    }
    /// Performs the researched End notifications before the invocation yields.
    fn end(&mut self, _: Thread) -> Result<()>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Continuation {
    cursor: u32,
}
/// Actor-local state is shared by its two continuations. Host tasks are owned separately.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    variables: Vec<ScriptValue>,
    return_to: Option<u32>,
    script_return: u8,
    saved_return: u8,
    anchor: u8,
    threads: [Option<Continuation>; 2],
    tasks: [Option<tasks::Task>; 6],
    /// The slots' `task_status`, `task_pause` and `task_timer` bytes and words.
    #[serde(default)]
    task_status: [u8; 6],
    #[serde(default)]
    task_pause: [u8; 6],
    #[serde(default)]
    task_timer: [u16; 6],
    failure: Option<String>,
}

/// Validated execution core. Invocations continue until a real wait or authored yield.
pub struct Runtime {
    program: Arc<Program>,
    origin: CodeOrigin,
    context: String,
    state: State,
}

impl Runtime {
    pub fn new(program: Program, context: String) -> Result<Self> {
        let variables = program.variables.clone();
        Self::from_shared(Arc::new(program), CodeOrigin(0), variables, context)
    }
    /// Instances share immutable instructions while retaining separate authored locals.
    pub fn from_shared(
        program: Arc<Program>,
        origin: CodeOrigin,
        variables: Vec<i32>,
        context: String,
    ) -> Result<Self> {
        program
            .validate()
            .map_err(|error| anyhow::anyhow!("{context}: {error:#}"))?;
        anyhow::ensure!(
            variables.len() == program.variables.len(),
            "{context}: local variable count mismatch"
        );
        let continuation = |cursor| Some(Continuation { cursor });
        let threads = [
            continuation(program.entry),
            if program.entry != 0 {
                continuation(0)
            } else {
                None
            },
        ];
        let state = State {
            variables: variables.into_iter().map(ScriptValue::Integer).collect(),
            return_to: None,
            script_return: 0,
            saved_return: 0,
            anchor: 0,
            threads,
            tasks: Default::default(),
            task_status: Default::default(),
            task_pause: Default::default(),
            task_timer: Default::default(),
            failure: None,
        };
        Ok(Self {
            program,
            origin,
            context,
            state,
        })
    }
    /// Immutable program identity for retained native-source table ownership.
    pub fn shared_program(&self) -> Arc<Program> {
        Arc::clone(&self.program)
    }
    pub fn script_return(&self) -> u8 {
        self.state.script_return
    }
    pub fn set_script_return(&mut self, value: u8) {
        self.state.script_return = value;
    }
    pub fn anchor(&self) -> u8 {
        self.state.anchor
    }
    pub fn state(&self) -> &State {
        &self.state
    }
    pub fn variables(&self) -> &[ScriptValue] {
        &self.state.variables
    }
    pub fn program_counter(&self, thread: Thread) -> Option<u32> {
        self.state.threads[thread.index()]
            .as_ref()
            .map(|state| state.cursor)
    }
    pub fn waiting(&self, thread: Thread) -> Option<u64> {
        self.state
            .tasks
            .iter()
            .enumerate()
            .find(|&(slot, task)| {
                task.as_ref()
                    .is_some_and(|task| task.source.thread == thread)
                    && self.slot_blocks(slot)
            })
            .and_then(|(_, task)| task.as_ref().map(|task| task.token))
    }
    pub fn failure(&self) -> Option<&str> {
        self.state.failure.as_deref()
    }

    /// Runs an explicitly eligible stage. Budget exhaustion is a sticky failure,
    /// never an implicit yield or a gameplay timing rule.
    pub fn invoke(
        &mut self,
        thread: Thread,
        host: &mut dyn Host,
        flags: &mut [i32],
        budget: usize,
    ) -> Result<()> {
        if let Some(error) = &self.state.failure {
            anyhow::bail!("{error}");
        }
        if thread == Thread::Main {
            self.invoke_tasks(host, flags)?;
        }
        self.invoke_body(thread, host, flags, budget)
    }
    /// Ordinary entry work is suppressed by an unpaused blocking operand at or
    /// before its saved cursor. Direct interrupts deliberately bypass this gate.
    /// A program without a separate entry continuation has no entry work.
    pub fn invoke_entry(
        &mut self,
        host: &mut dyn Host,
        flags: &mut [i32],
        budget: usize,
    ) -> Result<()> {
        host.establish_native_source(self.origin, Arc::clone(&self.program));
        self.invoke_entry_retaining_source(host, flags, budget)
    }
    fn invoke_entry_retaining_source(
        &mut self,
        host: &mut dyn Host,
        flags: &mut [i32],
        budget: usize,
    ) -> Result<()> {
        if let Some(error) = &self.state.failure {
            anyhow::bail!("{error}");
        }
        let Some(cursor) = self.program_counter(Thread::Interrupt) else {
            return Ok(());
        };
        let cursor = self
            .origin
            .0
            .checked_add(cursor)
            .with_context(|| format!("{} entry cursor identity overflow", self.context))?;
        if self.state.tasks.iter().enumerate().any(|(slot, task)| {
            task.as_ref().is_some_and(|task| task.operand <= cursor) && self.slot_blocks(slot)
        }) {
            return Ok(());
        }
        self.invoke_body(Thread::Interrupt, host, flags, budget)
    }
    /// Runs the ordinary entry/main sequence selected by the game wrapper.
    /// Bypassing tasks preserves the entry gate, but skips polling and the main
    /// blocking-slot gate, following preservation's SOUP ordinary update rules.
    pub fn invoke_main_stage(
        &mut self,
        host: &mut dyn Host,
        flags: &mut [i32],
        frame_scale: u32,
        budget: usize,
        bypass_tasks: bool,
    ) -> Result<()> {
        if !bypass_tasks {
            host.establish_native_source(self.origin, Arc::clone(&self.program));
        }
        self.invoke_entry_retaining_source(host, flags, budget)?;
        if !bypass_tasks {
            self.invoke_tasks_timed(host, flags, frame_scale)?;
        }
        // An actor can retain its program for routed calls without an active main thread.
        if self.program_counter(Thread::Main).is_none() {
            return Ok(());
        }
        if bypass_tasks {
            self.invoke_continuation(Thread::Main, host, flags, budget)
        } else {
            self.invoke_body(Thread::Main, host, flags, budget)
        }
    }

    /// Runs a body without an existing-task pass. Main work waits for unpaused blocking slots.
    pub fn invoke_body(
        &mut self,
        thread: Thread,
        host: &mut dyn Host,
        flags: &mut [i32],
        budget: usize,
    ) -> Result<()> {
        if let Some(error) = &self.state.failure {
            anyhow::bail!("{error}");
        }
        if thread == Thread::Main && self.has_blocking_task() {
            return Ok(());
        }
        self.invoke_continuation(thread, host, flags, budget)
    }

    fn invoke_continuation(
        &mut self,
        thread: Thread,
        host: &mut dyn Host,
        flags: &mut [i32],
        budget: usize,
    ) -> Result<()> {
        let instruction = self
            .program_counter(thread)
            .with_context(|| format!("{} thread {thread:?}: continuation absent", self.context))?;
        let result = self.run(thread, host, flags, budget);
        if let Err(error) = result {
            let cursor = self.program_counter(thread).unwrap_or(instruction);
            let error = format!(
                "{} instruction {cursor} thread {thread:?}: {error:#}",
                self.context
            );
            self.state.failure = Some(error.clone());
            anyhow::bail!("{error}");
        }
        Ok(())
    }
    fn run(
        &mut self,
        thread: Thread,
        host: &mut dyn Host,
        flags: &mut [i32],
        budget: usize,
    ) -> Result<()> {
        let index = thread.index();
        let program = Arc::clone(&self.program);
        for _ in 0..budget {
            let cursor = self.state.threads[index]
                .as_ref()
                .with_context(|| format!("script thread {index} absent"))?
                .cursor;
            let step = program.steps.get(&cursor).context("instruction absent")?;
            let mut next = step.next;
            let mut yield_now = false;
            match &step.operation {
                Operation::Assign {
                    destination,
                    formula,
                } => {
                    let value = self.formula(formula, flags, host)?;
                    self.write(destination, value, flags, host)?;
                }
                Operation::Increment { destination, delta } => {
                    let value = self
                        .read(destination, flags, host)?
                        .integer()?
                        .wrapping_add(*delta);
                    self.write(destination, ScriptValue::Integer(value), flags, host)?;
                }
                Operation::If { conditions, target } => {
                    if !self.condition(conditions, flags, host)? {
                        next = *target;
                    }
                }
                Operation::Goto { target } => next = *target,
                Operation::Gosub { target } => {
                    self.state.return_to = Some(next);
                    next = *target;
                }
                Operation::Return => match self.state.return_to {
                    Some(target) => {
                        next = target;
                        self.state.script_return = self.state.saved_return;
                    }
                    // No Gosub has stored a continuation: the run ends at the script base and
                    // the main continuation restarts there, from either continuation.
                    None => {
                        next = 0;
                        yield_now = true;
                        if let Some(main) = self.state.threads[Thread::Main.index()].as_mut() {
                            main.cursor = 0;
                        }
                    }
                },
                Operation::End { target } => {
                    host.end(thread)?;
                    next = *target;
                    yield_now = true;
                }
                Operation::Endint => {
                    next = 0;
                    yield_now = true;
                }
                Operation::Call { call } => {
                    let source = (call.kind != CallKind::Function).then_some(TaskSource {
                        origin: self.origin,
                        instruction: cursor,
                        object_call: false,
                        thread,
                    });
                    yield_now = self
                        .dispatch(call, NativeCallSite::Statement(source), host, flags)?
                        .1;
                }
                Operation::ObjectCall { call } => {
                    let source = (call.kind != CallKind::Function).then_some(TaskSource {
                        origin: self.origin,
                        instruction: cursor,
                        object_call: true,
                        thread,
                    });
                    self.dispatch(call, NativeCallSite::Statement(source), host, flags)?;
                }
                Operation::Anchor { value } => self.state.anchor = *value,
                Operation::Yield => yield_now = true,
                Operation::ScriptRv {
                    expected,
                    target,
                    save_return,
                } => {
                    if self.state.script_return != *expected {
                        next = *target;
                    } else if *save_return {
                        self.state.saved_return = self.state.script_return;
                    }
                }
                Operation::TaskStop { label }
                | Operation::TaskPause { label }
                | Operation::TaskResume { label } => {
                    self.control_tasks(*label, &step.operation, host)?
                }
                Operation::Unsupported { reason } => anyhow::bail!("{reason}"),
            }
            self.state.threads[index]
                .as_mut()
                .with_context(|| format!("script thread {index} ended during its step"))?
                .cursor = next;
            if yield_now {
                return Ok(());
            }
        }
        anyhow::bail!("non-yielding script exceeded execution budget {budget}")
    }
    fn target(&self, object: &Object) -> Result<Target> {
        Ok(match object {
            Object::Me => Target::Me,
            Object::Player => Target::Player,
            Object::Camera => Target::Camera,
            Object::Named { string } => Target::Named(
                self.program
                    .strings
                    .get(*string as usize)
                    .context("object string absent")?
                    .clone(),
            ),
            Object::Local { index } => Target::Actor(
                self.state
                    .variables
                    .get(usize::from(*index))
                    .copied()
                    .context("object local absent")?
                    .actor()?,
            ),
        })
    }
    fn read(&self, place: &Place, flags: &[i32], host: &mut dyn Host) -> Result<ScriptValue> {
        match place {
            Place::Local { index } => self
                .state
                .variables
                .get(usize::from(*index))
                .copied()
                .context("local variable absent"),
            Place::Flag { index } => flags
                .get(usize::from(*index))
                .copied()
                .context("global flag absent")
                .map(ScriptValue::Integer),
            Place::Property { object, reference } => {
                let target = self.target(object)?;
                match host.task_slot_property(&target, *reference)? {
                    Some(slot) if slot.own => Ok(ScriptValue::Integer(
                        self.task_slot_field(slot.slot, slot.field),
                    )),
                    _ => host.read_value(&target, *reference),
                }
            }
        }
    }
    fn write(
        &mut self,
        place: &Place,
        value: ScriptValue,
        flags: &mut [i32],
        host: &mut dyn Host,
    ) -> Result<()> {
        match place {
            Place::Local { index } => {
                *self
                    .state
                    .variables
                    .get_mut(usize::from(*index))
                    .context("local variable absent")? = value
            }
            Place::Flag { index } => {
                *flags
                    .get_mut(usize::from(*index))
                    .context("global flag absent")? = value.integer()?
            }
            Place::Property { object, reference } => {
                let target = self.target(object)?;
                match host.task_slot_property(&target, *reference)? {
                    Some(slot) if slot.own => {
                        self.set_task_slot_field(slot.slot, slot.field, value.integer()?)
                    }
                    _ => host.write_property(&target, *reference, value.integer()?)?,
                }
            }
        }
        Ok(())
    }
}
