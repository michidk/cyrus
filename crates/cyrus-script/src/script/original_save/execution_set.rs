//! Combined script record census and current authored-pool cross-reference admission.
use super::{
    OriginalActorExecution, OriginalActorExecutionBinding, OriginalCodeAllocation,
    OriginalCodeBinding, OriginalCodeExecution, OriginalOwnerContinuation,
};
use anyhow::{Context, Result, ensure};
use cyrus_soup::{CodeOrigin, program::Program};
use rgpre::import::savegame::{SaveCodeOwner, SaveObject, SaveScriptLocals};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// One independently retained native actor and its complete execution snapshot.
pub struct OriginalActorCandidate<'a> {
    pub binding: OriginalActorExecutionBinding,
    pub execution: &'a OriginalOwnerContinuation,
}

/// One independently retained native code allocation and current execution.
pub struct OriginalCodeCandidate<'a> {
    pub binding: OriginalCodeBinding,
    /// Retained SVRG byte offset, absent only for an owner without locals.
    pub local_offset: Option<u32>,
    pub execution: &'a OriginalOwnerContinuation,
}

/// Full scripted actor/code population from one native world snapshot.
/// Bindings must come from that snapshot, independently of proposed save records.
pub struct OriginalExecutionPopulation<'a> {
    pub world: u32,
    pub content_id: &'a str,
    /// Complete current pool retained by the native snapshot, independently of
    /// proposed SVRG bytes and dispatch ranges. Gaps and receiverless words remain.
    pub authored_locals: &'a SaveScriptLocals,
    pub actors: Vec<OriginalActorCandidate<'a>>,
    pub codes: Vec<OriginalCodeCandidate<'a>>,
}

/// Immutable combined script-state admission for the enclosing slot assembler.
/// This proves only SMOB/SMCO execution and current SVRG ownership consistency.
/// Shells, other object fields, native services and complete-slot admission remain
/// the enclosing validator's responsibility. Packed partial inverses preserve
/// unvalidated fields; they never admit those fields or a complete slot.
pub struct OriginalExecutionSet {
    world: u32,
    content_id: String,
    authored_locals: Vec<u8>,
    actors: Vec<OriginalActorExecution>,
    codes: Vec<(u32, OriginalCodeExecution)>,
    admitted_codes: Vec<SaveCodeOwner>,
    admitted_objects: Vec<SaveObject>,
}

impl OriginalExecutionSet {
    /// Validate a complete scripted population, installed sources and current
    /// authored pool before returning any staged result. Receiverless authored
    /// allocations remain in the complete pool; dispatch receivers are not its
    /// allocation census. No input mutates and no native task executes.
    pub fn validate(
        scripts: &cyrus_assets::script::Scripts,
        pool: &SaveScriptLocals,
        objects: &[SaveObject],
        codes: &[SaveCodeOwner],
        population: OriginalExecutionPopulation<'_>,
    ) -> Result<Self> {
        let stage = || -> Result<Self> {
            ensure!(
                population.world == scripts.world && population.content_id == scripts.content_id,
                "native world/content identity mismatch"
            );
            ensure!(
                pool == population.authored_locals,
                "native/SVRG complete pool values or census differ"
            );
            let ranges = super::super::registry::execution_ranges(scripts, pool)?;
            let mut sources = BTreeMap::<CodeOrigin, Arc<Program>>::new();
            for definition in scripts.actors.values() {
                let origin = CodeOrigin(definition.code_origin);
                if let Some(prior) = sources.insert(origin, Arc::new(definition.program.clone())) {
                    ensure!(
                        prior.as_ref() == &definition.program,
                        "installed source origin has conflicting programs"
                    );
                }
            }
            let allocations = OriginalCodeAllocation::bind(scripts, codes)?;
            let mut saved_actors = BTreeMap::new();
            for object in objects
                .iter()
                .filter(|object| object.script_continuation().data != 0)
            {
                ensure!(
                    saved_actors
                        .insert((object.object_id, object.runtime_identifier()), object)
                        .is_none(),
                    "duplicate SMOB actor identity"
                );
            }
            ensure!(
                population.actors.len() == saved_actors.len(),
                "native/SMOB scripted population census differs"
            );
            ensure!(
                population.codes.len() == codes.len(),
                "native/SMCO population census differs"
            );
            let check_range =
                |offset: Option<u32>, origin: CodeOrigin, count: usize| -> Result<()> {
                    if count != 0 {
                        let offset = offset.context("authored-local owner range missing")?;
                        ensure!(
                            ranges.get(&offset) == Some(&(origin, count)),
                            "execution source/count differs from authored allocation"
                        );
                    }
                    Ok(())
                };
            let mut execution_owners = BTreeSet::new();
            let mut actors = Vec::new();
            for candidate in population.actors {
                let identity = (
                    candidate.binding.actor.object_id,
                    candidate.binding.actor.runtime_identifier,
                );
                let object = saved_actors
                    .remove(&identity)
                    .context("native actor duplicated or absent from SMOB")?;
                let origin = candidate.binding.actor.origin;
                let count = sources
                    .get(&origin)
                    .context("actor installed source absent")?
                    .variables
                    .len();
                check_range(candidate.binding.local_offset, origin, count)
                    .with_context(|| format!("SMOB actor {} runtime {}", identity.0, identity.1))?;
                if count != 0 {
                    ensure!(
                        execution_owners.insert(
                            candidate
                                .binding
                                .local_offset
                                .context("actor range absent")?
                        ),
                        "authored allocation has multiple native execution owners"
                    );
                }
                actors.push(candidate.execution.export_actor_execution(
                    object,
                    pool,
                    candidate.binding,
                    &sources,
                )?);
            }
            ensure!(
                saved_actors.is_empty(),
                "SMOB scripted owner missing native execution"
            );
            let mut seen = BTreeSet::new();
            let mut staged_codes = Vec::new();
            for candidate in population.codes {
                let id = candidate.binding.owner_id;
                ensure!(seen.insert(id), "native SMCO owner {id} duplicated");
                let owner = codes
                    .iter()
                    .find(|owner| owner.owner_id == id)
                    .context("native code owner absent from SMCO")?;
                let allocation = allocations
                    .iter()
                    .find(|allocation| allocation.owner_id == id)
                    .context("code installed allocation absent")?;
                ensure!(
                    allocation.origin == candidate.binding.origin,
                    "code installed allocation/source mismatch"
                );
                ensure!(
                    owner.script_local_offset() == candidate.local_offset,
                    "SMCO owner {id}: independent authored range mismatch"
                );
                let state = candidate
                    .execution
                    .vm
                    .continuation(candidate.binding.origin, &sources)?;
                check_range(
                    candidate.local_offset,
                    candidate.binding.origin,
                    state.variables.len(),
                )
                .with_context(|| format!("SMCO owner {id}"))?;
                if !state.variables.is_empty() {
                    ensure!(
                        execution_owners
                            .insert(candidate.local_offset.context("code range absent")?),
                        "authored allocation has multiple native execution owners"
                    );
                }
                let current = state
                    .variables
                    .iter()
                    .map(|value| {
                        value
                            .integer()
                            .context("SMCO authored reference unsupported")
                    })
                    .collect::<Result<Vec<_>>>()?;
                let bound = pool.bind_code_owner(owner, current.len())?;
                ensure!(
                    bound.as_ref().map_or(&[][..], |bound| bound.words) == current,
                    "SMCO owner {id}: current SVRG locals disagree with native execution"
                );
                staged_codes.push((
                    id,
                    candidate.execution.export_code_execution(
                        owner,
                        candidate.binding,
                        &sources,
                    )?,
                ));
            }
            Ok(Self {
                world: scripts.world,
                content_id: scripts.content_id.clone(),
                authored_locals: pool.encode(),
                actors,
                codes: staged_codes,
                admitted_codes: codes.to_vec(),
                admitted_objects: objects.to_vec(),
            })
        };
        stage().with_context(|| {
            format!(
                "world {} SMOB/SMCO/SVRG execution population",
                scripts.world
            )
        })
    }

    /// Encode native spatial histories and actual cached model bits over the
    /// exact SMOB population frozen by this execution admission. Native IDs must
    /// belong to the supplied world's generation and preserve saved record order.
    /// The execution set supplies the intended immutable script snapshot; callers
    /// must join all other current components in the enclosing off-live snapshot.
    ///
    /// Complete represented controllers are captured from current native owners;
    /// their shared Anchor must agree with the admitted interpreter continuation.
    /// Other reference/conditional-tail bytes remain unchanged, not certified.
    /// Admitted current SMOB execution is replaced together with spatial/model
    /// state. SMCO execution has its separate supported inverse.
    /// Every check completes on private copies before any bytes are returned.
    pub fn encode_actor_spatial_models(
        &self,
        world: &super::ScriptWorld,
        bindings: &[(super::super::ScriptActorId, &SaveObject)],
    ) -> Result<Vec<u8>> {
        let encode = || -> Result<Vec<u8>> {
            ensure!(
                world.world == self.world && world.content_id == self.content_id,
                "native world/content differs from execution admission"
            );
            ensure!(
                bindings.len() == self.admitted_objects.len()
                    && bindings
                        .iter()
                        .zip(&self.admitted_objects)
                        .all(|((_, actual), admitted)| *actual == admitted),
                "SMOB records or census changed since execution admission"
            );
            let spatial = world.export_original_actor_spatial(bindings)?;
            let supports = world.export_original_actor_supports(bindings)?;
            let position_links = world.export_original_position_link_allocations(bindings)?;
            let initialized: Vec<_> = self
                .admitted_objects
                .iter()
                .map(|object| rgpre::import::savegame::SaveActorBinding {
                    object_id: object.object_id,
                    runtime_identifier: object.runtime_identifier(),
                })
                .collect();
            let owners = rgpre::import::savegame::SaveActorOwners::bind(
                &self.admitted_objects,
                &initialized,
            )?;
            let mut staged = Vec::with_capacity(bindings.len());
            for (((((id, object), (owner, spatial)), admitted), support), position_link) in bindings
                .iter()
                .zip(spatial)
                .zip(&self.admitted_objects)
                .zip(supports)
                .zip(position_links)
            {
                let model = world.export_original_actor_model_transform(*id, owner)?;
                let controller = world.export_original_actor_controller(*id, owner)?;
                let execution = self.actors.iter().find(|execution| {
                    execution.object_id == owner.object_id
                        && execution.runtime_identifier == owner.runtime_identifier
                });
                if let Some(execution) = execution {
                    ensure!(
                        controller.anchor == execution.continuation.anchor,
                        "SMOB actor {} runtime {}: shared controller/interpreter Anchor differs",
                        owner.object_id,
                        owner.runtime_identifier
                    );
                }
                let mut record = admitted.clone();
                record.replace_controller(owner, controller)?;
                record.replace_support(owner, support, &owners)?;
                record.replace_position_link_allocation(owner, position_link, &owners)?;
                if let Some(execution) = execution {
                    record.replace_execution(owner, execution.continuation, execution.tasks)?;
                }
                record
                    .replace_spatial_model(owner, spatial, model)
                    .with_context(|| {
                        format!(
                            "SMOB actor {} runtime {}: packed spatial/model inverse",
                            object.object_id,
                            object.runtime_identifier()
                        )
                    })?;
                staged.push(record);
            }
            Ok(rgpre::import::savegame::encode_save_objects(&staged)?)
        };
        encode().with_context(|| {
            format!(
                "world {} SMOB packed spatial/model execution admission",
                self.world
            )
        })
    }

    /// Encode current SMCO execution over the exact records admitted by this set.
    /// Every retained byte is bound, including opaque fields and native ownership.
    /// Validation and replacement finish on private copies before bytes are returned;
    /// neither input records nor this proof mutate. This does not admit other slot records.
    pub fn encode_code_owners(&self, records: &[SaveCodeOwner]) -> Result<Vec<u8>> {
        let encode = || -> Result<Vec<u8>> {
            ensure!(
                records == self.admitted_codes,
                "SMCO records changed since execution admission"
            );
            let mut staged = records.to_vec();
            for (id, execution) in &self.codes {
                let owner = staged
                    .iter_mut()
                    .find(|owner| owner.owner_id == *id)
                    .context("admitted SMCO owner missing")?;
                owner
                    .replace_execution(execution.continuation, execution.tasks)
                    .with_context(|| format!("SMCO owner {id}: packed execution"))?;
            }
            Ok(rgpre::import::savegame::encode_save_code_owners(&staged))
        };
        encode().with_context(|| format!("world {} SMCO packed execution", self.world))
    }

    /// World identity admitted with this exact installed content.
    pub fn world(&self) -> u32 {
        self.world
    }
    /// Exact installed script content identity.
    pub fn content_id(&self) -> &str {
        &self.content_id
    }
    /// Complete current SVRG payload, including receiverless authored allocations.
    pub fn authored_locals(&self) -> &[u8] {
        &self.authored_locals
    }
    /// Validated scripted actor execution fields; other object fields are unproved.
    pub fn actors(&self) -> &[OriginalActorExecution] {
        &self.actors
    }
    /// Validated code-owner identities and execution fields, not packed records.
    pub fn codes(&self) -> &[(u32, OriginalCodeExecution)] {
        &self.codes
    }
}
