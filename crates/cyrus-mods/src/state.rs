//! Versioned guest state with explicit session, world and loaded-instance lifetimes.
use crate::ownership::{Owner, Owners};
use bevy::prelude::*;
use std::collections::{BTreeMap, HashMap};
use wasvy::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq, Reflect)]
enum Scope {
    Session,
    World,
    Instance,
}
impl TryFrom<u32> for Scope {
    type Error = ();
    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Session),
            1 => Ok(Self::World),
            2 => Ok(Self::Instance),
            _ => Err(()),
        }
    }
}
impl Scope {
    fn name(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::World => "world",
            Self::Instance => "instance",
        }
    }
}
#[derive(Clone, PartialEq, Eq, Reflect)]
enum Stamp {
    Session,
    World(Option<Owner>, Option<(u32, u64)>),
    Instance(Option<Owner>),
}
#[derive(Reflect)]
struct Entry {
    version: u32,
    stamp: Stamp,
    values: Vec<f32>,
}
/// Session data survives mod reload; other scopes also follow the current owner incarnation.
#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Memory {
    values: HashMap<String, Entry>,
    owners: BTreeMap<String, Owner>,
    world: Option<(u32, u64)>,
}
impl Memory {
    fn stamp(&self, owner: &str, scope: Scope) -> Stamp {
        let incarnation = self.owners.get(owner).copied();
        match scope {
            Scope::Session => Stamp::Session,
            Scope::World => Stamp::World(incarnation, self.world),
            Scope::Instance => Stamp::Instance(incarnation),
        }
    }
    fn key(owner: &str, name: &str, scope: Scope) -> String {
        format!("{owner}/{}/{name}", scope.name())
    }
    fn reconcile(&mut self, owners: BTreeMap<String, Owner>, world: Option<(u32, u64)>) {
        self.owners = owners;
        self.world = world;
        self.values.retain(|key, entry| {
            let owner = key.split('/').next().unwrap_or_default();
            match entry.stamp {
                Stamp::Session => true,
                Stamp::Instance(incarnation) => incarnation == self.owners.get(owner).copied(),
                Stamp::World(incarnation, stamp) => {
                    incarnation == self.owners.get(owner).copied() && stamp == self.world
                }
            }
        });
    }
}
#[wasvy::methods]
impl Memory {
    pub fn read(
        &mut self,
        owner: String,
        key: String,
        scope: u32,
        version: u32,
    ) -> Option<Vec<f32>> {
        let scope = Scope::try_from(scope).ok()?;
        let entry = self.values.get(&Self::key(&owner, &key, scope))?;
        (entry.version == version && entry.stamp == self.stamp(&owner, scope))
            .then(|| entry.values.clone())
    }
    /// None removes a key; an empty list is a valid, distinguishable value.
    pub fn write(
        &mut self,
        owner: String,
        key: String,
        scope: u32,
        version: u32,
        values: Option<Vec<f32>>,
    ) -> bool {
        let Ok(scope) = Scope::try_from(scope) else {
            return false;
        };
        if owner.is_empty() || owner.contains('/') || key.is_empty() || version == 0 {
            return false;
        }
        let name = Self::key(&owner, &key, scope);
        if let Some(values) = values {
            if !values.iter().all(|v| v.is_finite()) {
                return false;
            }
            self.values.insert(
                name,
                Entry {
                    version,
                    stamp: self.stamp(&owner, scope),
                    values,
                },
            );
        } else {
            self.values.remove(&name);
        }
        true
    }
}
pub(crate) fn publish(mut host: Query<&mut Memory>, owners: Res<Owners>) {
    if let Ok(mut memory) = host.single_mut() {
        memory.reconcile(owners.active.clone(), owners.world);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn owner(revision: u64) -> Owner {
        Owner {
            instance: Entity::from_bits(42),
            revision,
        }
    }
    #[test]
    fn scopes_expire_on_world_reload_reactivation_and_schema_changes() {
        let mut memory = Memory::default();
        let owners = BTreeMap::from([("test".into(), owner(1))]);
        memory.reconcile(owners.clone(), Some((1, 1)));
        for scope in 0..3 {
            assert!(memory.write(
                "test".into(),
                "value".into(),
                scope,
                1,
                Some(vec![scope as f32])
            ));
        }
        memory.reconcile(owners.clone(), Some((1, 2)));
        assert!(memory.read("test".into(), "value".into(), 1, 1).is_none());
        assert_eq!(
            memory.read("test".into(), "value".into(), 2, 1),
            Some(vec![2.])
        );
        memory.reconcile(BTreeMap::from([("test".into(), owner(2))]), Some((1, 2)));
        assert!(memory.read("test".into(), "value".into(), 2, 1).is_none());
        assert_eq!(
            memory.read("test".into(), "value".into(), 0, 1),
            Some(vec![0.])
        );
        assert!(memory.read("test".into(), "value".into(), 0, 2).is_none());
        assert!(memory.write("test".into(), "value".into(), 0, 2, Some(vec![])));
        assert_eq!(
            memory.read("test".into(), "value".into(), 0, 2),
            Some(vec![])
        );
        assert!(memory.write("test".into(), "value".into(), 0, 2, None));
        assert!(memory.read("test".into(), "value".into(), 0, 2).is_none());
        assert!(!memory.write("test".into(), "value".into(), 0, 2, Some(vec![f32::NAN])));
    }
}
