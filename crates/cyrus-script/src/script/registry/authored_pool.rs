//! Authored allocations outlive the presence of a dispatch receiver.
use anyhow::{Context, Result, ensure};
use cyrus_assets::script::Scripts;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Owner {
    name: String,
    instance: usize,
    base: u32,
    count: usize,
}

#[derive(Clone, Serialize, Deserialize)]
struct Receiver {
    index: usize,
    name: String,
    base: u32,
    runtime_identifier: Option<i16>,
}

#[derive(Clone, Serialize, Deserialize)]
enum RuntimeAuthority {
    Initialized,
    Restored(Vec<Receiver>),
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct AuthoredPool {
    world: u32,
    content_id: String,
    owners: Vec<Owner>,
    words: Vec<Option<i32>>,
    word_count: usize,
    authority: RuntimeAuthority,
    receiver_count: usize,
}

impl AuthoredPool {
    fn layout(scripts: &Scripts) -> Result<Vec<Owner>> {
        let mut owners = Vec::new();
        for (name, definition) in &scripts.actors {
            let count = definition.program.variables.len();
            if count == 0 {
                continue;
            }
            let offsets = definition
                .pool_offsets
                .with_context(|| format!("actor {name}: installed pool metadata missing"))?;
            for instance in 0..usize::from(definition.instances) {
                let base = offsets
                    .for_instance(instance, count)?
                    .locals
                    .with_context(|| format!("actor {name}: local offset missing"))?;
                owners.push(Owner {
                    name: name.clone(),
                    instance,
                    base,
                    count,
                });
            }
        }
        owners.sort_by_key(|owner| owner.base);
        let mut end = 0usize;
        for owner in &owners {
            let base = usize::try_from(owner.base)?;
            ensure!(
                base >= end,
                "actor {}: overlapping authored ownership",
                owner.name
            );
            end = base
                .checked_add(owner.count.checked_mul(4).context("pool size overflow")?)
                .context("pool size overflow")?;
        }
        Ok(owners)
    }

    pub(super) fn initialized(scripts: &Scripts) -> Result<Self> {
        let owners = Self::layout(scripts)?;
        let mut words = Vec::new();
        for owner in &owners {
            ensure!(
                owner.base as usize == words.len() * 4,
                "actor {}: unowned authored pool words before offset {}",
                owner.name,
                owner.base
            );
            let definition = &scripts.actors[&owner.name];
            let values = definition
                .instance_variables
                .get(owner.instance)
                .with_context(|| {
                    format!(
                        "actor {} instance {}: authored initialization missing",
                        owner.name, owner.instance
                    )
                })?;
            ensure!(
                values.len() == owner.count,
                "actor {}: authored initialization count differs",
                owner.name
            );
            words.extend(values.iter().copied().map(Some));
        }
        Ok(Self {
            world: scripts.world,
            content_id: scripts.content_id.clone(),
            word_count: words.len(),
            authority: RuntimeAuthority::Initialized,
            receiver_count: 0,
            owners,
            words,
        })
    }

    pub(super) fn validate(&self, scripts: &Scripts) -> Result<()> {
        ensure!(
            self.world == scripts.world && self.content_id == scripts.content_id,
            "authored pool source identity differs"
        );
        ensure!(
            self.owners == Self::layout(scripts)?,
            "authored pool owner/range identity differs"
        );
        ensure!(
            self.words.len() == self.word_count
                && self.owners.iter().all(|o| (o.base as usize / 4)
                    .checked_add(o.count)
                    .is_some_and(|end| end <= self.word_count)),
            "authored pool retained word count differs"
        );
        if let RuntimeAuthority::Restored(receivers) = &self.authority {
            ensure!(
                receivers.len() == self.receiver_count,
                "restored authored receiver census differs"
            );
            let mut indices = std::collections::BTreeSet::new();
            let mut ranges = std::collections::BTreeSet::new();
            for receiver in receivers {
                ensure!(
                    indices.insert(receiver.index)
                        && ranges.insert((&receiver.name, receiver.base)),
                    "duplicate restored authored pool owner"
                );
                ensure!(
                    self.owners
                        .iter()
                        .any(|o| o.name == receiver.name && o.base == receiver.base),
                    "restored authored receiver range differs"
                );
            }
        }
        Ok(())
    }

    pub(super) fn refresh(
        &mut self,
        index: usize,
        name: &str,
        base: u32,
        variables: &[cyrus_soup::ScriptValue],
    ) {
        let base = match &self.authority {
            RuntimeAuthority::Initialized => base,
            RuntimeAuthority::Restored(receivers) => {
                let Some(receiver) = receivers
                    .iter()
                    .find(|r| r.index == index && r.name == name)
                else {
                    return;
                };
                receiver.base
            }
        };
        let Some(owner) = self.owners.iter().find(|owner| {
            owner.name == name && owner.base == base && owner.count == variables.len()
        }) else {
            return;
        };
        for (index, value) in variables.iter().enumerate() {
            self.words[owner.base as usize / 4 + index] = value.integer().ok();
        }
    }

    #[cfg(feature = "original-save-import")]
    pub(super) fn imported(
        scripts: &Scripts,
        saved: &rgpre::import::savegame::SaveScriptLocals,
    ) -> Result<Self> {
        let owners = Self::layout(scripts)?;
        let count = saved.encode().len() / 4;
        for owner in &owners {
            saved
                .bind_offset(owner.base, owner.count)
                .with_context(|| {
                    format!(
                        "actor {} instance {}: saved authored range missing",
                        owner.name, owner.instance
                    )
                })?;
        }
        let words: Vec<_> = saved
            .bind_offset(0, count)?
            .iter()
            .copied()
            .map(Some)
            .collect();
        Ok(Self {
            world: scripts.world,
            content_id: scripts.content_id.clone(),
            word_count: words.len(),
            authority: RuntimeAuthority::Restored(Vec::new()),
            receiver_count: 0,
            owners,
            words,
        })
    }

    #[cfg(feature = "original-save-import")]
    pub(super) fn bind_restored_receivers(
        &mut self,
        bindings: Vec<(usize, String, Option<u32>)>,
        scripts: &Scripts,
        actors: &[super::ScriptActor],
    ) -> Result<()> {
        let mut receivers = Vec::new();
        let mut ranges = std::collections::BTreeSet::new();
        for (index, name, base) in bindings {
            if scripts.actors[&name].program.variables.is_empty() {
                continue;
            }
            let base =
                base.with_context(|| format!("actor {name}: restored local allocation missing"))?;
            ensure!(
                self.owners.iter().any(|o| o.name == name && o.base == base),
                "actor {name}: restored authored range differs"
            );
            ensure!(
                ranges.insert((name.clone(), base)),
                "actor {name}: duplicate restored authored pool owner"
            );
            receivers.push(Receiver {
                index,
                name,
                base,
                runtime_identifier: actors[index].runtime_identifier,
            });
        }
        self.receiver_count = receivers.len();
        self.authority = RuntimeAuthority::Restored(receivers);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyrus_soup::{ActorReference, ScriptValue};

    #[test]
    fn restored_contexts_cannot_redirect_retained_word_writes() {
        let mut pool = AuthoredPool {
            world: 7,
            content_id: "fixture".into(),
            owners: vec![Owner {
                name: "LOGIC".into(),
                instance: 0,
                base: 0,
                count: 1,
            }],
            words: vec![Some(-17)],
            word_count: 1,
            authority: RuntimeAuthority::Restored(vec![Receiver {
                index: 4,
                name: "LOGIC".into(),
                base: 0,
                runtime_identifier: Some(9),
            }]),
            receiver_count: 1,
        };
        let mut unknown = pool.clone();
        unknown.refresh(0, "LOGIC", 0, &[ScriptValue::Integer(999)]);
        assert_eq!(
            unknown.words,
            [Some(-17)],
            "an initialization alias must not replace retained saved values"
        );
        let restored: AuthoredPool =
            serde_json::from_slice(&serde_json::to_vec(&unknown).unwrap()).unwrap();
        assert_eq!(restored.words, unknown.words);
        pool.refresh(4, "LOGIC", 16, &[ScriptValue::Integer(23)]);
        assert_eq!(
            pool.words,
            [Some(23)],
            "restored receiver uses its retained binding rather than a fresh allocation offset"
        );
    }

    #[test]
    fn completed_receiver_writes_retain_values_without_creating_owners() {
        let mut pool = AuthoredPool {
            world: 7,
            content_id: "fixture".into(),
            owners: vec![Owner {
                name: "LOGIC".into(),
                instance: 0,
                base: 0,
                count: 1,
            }],
            words: vec![Some(4)],
            word_count: 1,
            authority: RuntimeAuthority::Initialized,
            receiver_count: 0,
        };
        pool.refresh(0, "OTHER", 0, &[ScriptValue::Integer(99)]);
        pool.refresh(0, "LOGIC", 4, &[ScriptValue::Integer(99)]);
        pool.refresh(0, "LOGIC", 0, &[]);
        assert_eq!(
            pool.words,
            [Some(4)],
            "name/range/count mismatches must not redirect storage"
        );
        pool.refresh(0, "LOGIC", 0, &[ScriptValue::Integer(-123)]);
        let restored: AuthoredPool =
            serde_json::from_slice(&serde_json::to_vec(&pool).unwrap()).unwrap();
        assert_eq!(restored.words, [Some(-123)]);
        assert_eq!(restored.owners, pool.owners);
        pool.refresh(
            0,
            "LOGIC",
            0,
            &[ScriptValue::Actor(ActorReference {
                generation: 1,
                index: 2,
            })],
        );
        assert_eq!(
            pool.words,
            [None],
            "unsupported references cannot retain a stale integer"
        );
    }
}
