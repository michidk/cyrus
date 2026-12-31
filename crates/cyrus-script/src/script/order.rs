//! Ordinary actor membership and cached view-window traversal.
use super::{ScriptActor, ScriptActorId, ScriptActorSource};
use anyhow::Result;
use cyrus_soup::Attribute;
use std::collections::BTreeMap;

pub(super) struct ActorLists {
    cells: BTreeMap<[i32; 2], Vec<usize>>,
    persistent: Vec<usize>,
    separate_cells: BTreeMap<[i32; 2], Vec<usize>>,
    separate_selected: Vec<ScriptActorId>,
    membership: BTreeMap<usize, [i32; 2]>,
    first: Option<[i32; 2]>,
    rope_view: Option<[i32; 3]>,
    traversal_prepared: bool,
    selected: Vec<ScriptActorId>,
}

impl ActorLists {
    pub(super) fn new(actors: &[ScriptActor]) -> Result<Self> {
        let mut cells: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut persistent = Vec::new();
        let mut separate_cells: BTreeMap<[i32; 2], Vec<usize>> = BTreeMap::new();
        let mut membership = BTreeMap::new();
        for (index, actor) in actors.iter().enumerate().rev() {
            match &actor.source {
                ScriptActorSource::Map(placement) => {
                    if placement.object_type.has_separate_record() {
                        let position = [placement.map_position[0], placement.map_position[2]];
                        anyhow::ensure!(
                            position.iter().all(|value| (0..=65535).contains(value)),
                            "instance {index} actor {}: separate cell position {position:?} outside supported map",
                            actor.name()
                        );
                        separate_cells
                            .entry(position.map(|value| (value / 512) as i32))
                            .or_default()
                            .push(index);
                        continue;
                    }
                    if placement.active != 0 {
                        persistent.push(index);
                    } else {
                        let position = [placement.map_position[0], placement.map_position[2]];
                        anyhow::ensure!(
                            position.iter().all(|v| (0..=65535).contains(v)),
                            "instance {index} actor {}: ordinary cell position {position:?} outside supported map",
                            actor.name()
                        );
                        let cell = position.map(|v| (v / 512) as i32);
                        membership.insert(index, cell);
                        cells.entry(cell).or_default().push(index);
                    }
                }
                ScriptActorSource::Shell(_)
                | ScriptActorSource::Created(_)
                | ScriptActorSource::RestoredCreated(_) => {}
                _ => persistent.push(index),
            }
        }
        Ok(Self {
            cells,
            persistent,
            separate_cells,
            separate_selected: Vec::new(),
            membership,
            first: None,
            rope_view: None,
            traversal_prepared: false,
            selected: Vec::new(),
        })
    }

    /// Full load prepends restored ordinary actors in SMOB record order.
    #[cfg(feature = "original-save-import")]
    pub(super) fn from_original_cells(
        actors: &[ScriptActor],
        entries: &[(usize, [i32; 3])],
    ) -> Result<Self> {
        let mut lists = Self::new(actors)?;
        let expected = lists
            .membership
            .keys()
            .copied()
            .chain(
                actors
                    .iter()
                    .enumerate()
                    .filter(|(_, actor)| actor.restored_cell_owner())
                    .map(|(index, _)| index),
            )
            .collect::<std::collections::BTreeSet<_>>();
        lists.cells.clear();
        lists.membership.clear();
        for &(index, position) in entries {
            anyhow::ensure!(
                expected.contains(&index),
                "saved cell actor {index}: wrong membership class"
            );
            let cell = [position[0], position[2]].map(|value| ((value >> 8) & 65535) / 512);
            anyhow::ensure!(
                lists.membership.insert(index, cell).is_none(),
                "duplicate saved cell actor {index}"
            );
            lists.cells.entry(cell).or_default().insert(0, index);
        }
        anyhow::ensure!(
            lists.membership.keys().copied().eq(expected),
            "saved cell actor census differs from installed owners"
        );
        Ok(lists)
    }

    pub(super) fn retained_selected(&self) -> Option<&[ScriptActorId]> {
        self.traversal_prepared.then_some(self.selected.as_slice())
    }

    pub(super) fn separate_selected(&self) -> &[ScriptActorId] {
        &self.separate_selected
    }

    /// A map cell actor missing from the retained view window. Before the first window selection
    /// the load-time list still holds every cell actor, so none is outside it.
    pub(super) fn outside_window(&self, index: usize) -> bool {
        self.traversal_prepared
            && self.membership.contains_key(&index)
            && !self.selected.iter().any(|id| id.index == index)
    }

    pub(super) fn rope_view(&self) -> Option<[i32; 3]> {
        self.rope_view
    }

    pub(super) fn remove(&mut self, index: usize) {
        let Some(cell) = self.membership.remove(&index) else {
            return;
        };
        if let Some(actors) = self.cells.get_mut(&cell) {
            actors.retain(|&actor| actor != index);
        }
        self.selected.retain(|actor| actor.index != index);
        self.first = None;
    }

    /// Complete load-time cell scan for the PVO secondary actor table.
    pub(super) fn secondary_actors(
        &self,
        actors: &[ScriptActor],
        generation: u64,
    ) -> Vec<ScriptActorId> {
        let mut cells: Vec<_> = self.cells.iter().collect();
        cells.sort_by_key(|(cell, _)| [cell[1], cell[0]]);
        cells
            .into_iter()
            .flat_map(|(_, indices)| indices.iter())
            .chain(self.persistent.iter())
            .copied()
            .filter(|&index| actors[index].attributes()[Attribute::NonMoving] != 0)
            .map(|index| ScriptActorId { generation, index })
            .collect()
    }

    /// Deferred relocation retains cached traversal until a distant cell change invalidates it.
    pub(super) fn relocate(
        &mut self,
        index: usize,
        local_position: [i32; 3],
        linked_position: Option<[i32; 3]>,
        view: [i32; 3],
    ) -> Result<()> {
        let Some(previous) = self.membership.get(&index).copied() else {
            return Ok(());
        };
        let position = linked_position.unwrap_or(local_position);
        let cell = [position[0], position[2]].map(|v| ((v >> 8) & 65535) / 512);
        if cell == previous {
            return Ok(());
        }
        let distance = super::spatial::rounded_distance([
            view[0].wrapping_sub(local_position[0]),
            0,
            view[2].wrapping_sub(local_position[2]),
        ])?;
        if let Some(actors) = self.cells.get_mut(&previous) {
            actors.retain(|&actor| actor != index);
        }
        self.cells.entry(cell).or_default().insert(0, index);
        self.membership.insert(index, cell);
        if distance >> 8 > 3584 {
            self.first = None;
        }
        Ok(())
    }

    pub(super) fn select(
        &mut self,
        actors: &[ScriptActor],
        generation: u64,
        view: [i32; 2],
        published_camera: Option<[i32; 3]>,
    ) -> Result<&[ScriptActorId]> {
        let first = view.map(|v| {
            (if v < 4608 {
                0
            } else if v > 65535 - 4608 {
                56319
            } else {
                v - 4608
            }) / 512
        });
        if self.first == Some(first) {
            // The preload has no published camera; sample the first live view even in this cell.
            self.rope_view = self.rope_view.or(published_camera);
            return Ok(&self.selected);
        }
        self.selected.clear();
        self.separate_selected.clear();
        for z in 0..18 {
            for x in 0..18 {
                let border_x = x == 0 || x == 17;
                let border_z = z == 0 || z == 17;
                if border_x && border_z {
                    continue;
                }
                if let Some(cell) = self.separate_cells.get(&[first[0] + x, first[1] + z]) {
                    self.separate_selected.extend(
                        cell.iter()
                            .map(|&index| ScriptActorId { generation, index }),
                    );
                }
                if let Some(cell) = self.cells.get(&[first[0] + x, first[1] + z]) {
                    for &index in cell {
                        if !(border_x || border_z)
                            || actors[index].attributes()[Attribute::ShortMapping] == 0
                        {
                            self.selected.push(ScriptActorId { generation, index });
                        }
                    }
                }
            }
        }
        self.selected.extend(
            self.persistent
                .iter()
                .map(|&index| ScriptActorId { generation, index }),
        );
        self.first = Some(first);
        self.rope_view = published_camera;
        self.traversal_prepared = true;
        Ok(&self.selected)
    }
}

/// Cell maps use ordered entries so the snapshot is portable to JSON documents.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct ActorListsSnapshot {
    cells: Vec<([i32; 2], Vec<usize>)>,
    persistent: Vec<usize>,
    separate_cells: Vec<([i32; 2], Vec<usize>)>,
    membership: Vec<(usize, [i32; 2])>,
    first: Option<[i32; 2]>,
    #[serde(default)]
    rope_view: Option<[i32; 3]>,
    traversal_prepared: bool,
    selected: Vec<(u64, usize)>,
    separate_selected: Vec<(u64, usize)>,
}

impl ActorLists {
    pub(super) fn snapshot(&self) -> ActorListsSnapshot {
        ActorListsSnapshot {
            cells: self
                .cells
                .iter()
                .map(|(&cell, ids)| (cell, ids.clone()))
                .collect(),
            persistent: self.persistent.clone(),
            separate_cells: self
                .separate_cells
                .iter()
                .map(|(&cell, ids)| (cell, ids.clone()))
                .collect(),
            membership: self
                .membership
                .iter()
                .map(|(&index, &cell)| (index, cell))
                .collect(),
            first: self.first,
            rope_view: self.rope_view,
            traversal_prepared: self.traversal_prepared,
            selected: self
                .selected
                .iter()
                .map(|id| (id.generation, id.index))
                .collect(),
            separate_selected: self
                .separate_selected
                .iter()
                .map(|id| (id.generation, id.index))
                .collect(),
        }
    }

    pub(super) fn from_snapshot(
        saved: ActorListsSnapshot,
        actors: &[ScriptActor],
        saved_generation: u64,
        generation: u64,
    ) -> Result<Self> {
        use anyhow::ensure;
        use std::collections::BTreeSet;
        let installed = Self::new(actors)?;
        let expected = installed
            .membership
            .keys()
            .copied()
            .chain(
                actors
                    .iter()
                    .enumerate()
                    .filter(|(_, actor)| actor.restored_cell_owner())
                    .map(|(index, _)| index),
            )
            .collect::<BTreeSet<_>>();
        ensure!(
            saved.persistent == installed.persistent,
            "saved persistent actor order differs"
        );
        let decode_cells =
            |entries: Vec<([i32; 2], Vec<usize>)>| -> Result<BTreeMap<[i32; 2], Vec<usize>>> {
                let mut cells = BTreeMap::new();
                for (cell, indices) in entries {
                    ensure!(
                        cell.iter().all(|v| (0..128).contains(v)),
                        "saved actor cell {cell:?} outside map"
                    );
                    ensure!(
                        cells.insert(cell, indices).is_none(),
                        "duplicate saved actor cell {cell:?}"
                    );
                }
                Ok(cells)
            };
        let cells = decode_cells(saved.cells)?;
        let separate_cells = decode_cells(saved.separate_cells)?;
        ensure!(
            separate_cells == installed.separate_cells,
            "saved separate actor membership differs"
        );
        let mut membership = BTreeMap::new();
        for (cell, indices) in &cells {
            for &index in indices {
                ensure!(
                    expected.contains(&index),
                    "saved cell actor {index} has wrong membership class"
                );
                ensure!(
                    membership.insert(index, *cell).is_none(),
                    "duplicate saved cell actor {index}"
                );
            }
        }
        ensure!(
            membership.keys().copied().eq(expected.iter().copied()),
            "saved cell actor census differs"
        );
        ensure!(
            saved.membership.len() == membership.len(),
            "saved membership census differs"
        );
        let mut seen = BTreeSet::new();
        for (index, cell) in saved.membership {
            ensure!(
                seen.insert(index) && membership.get(&index) == Some(&cell),
                "actor {index}: saved cell membership inconsistent"
            );
        }
        ensure!(
            saved
                .first
                .is_none_or(|cell| cell.iter().all(|v| (0..=109).contains(v))),
            "saved view window outside map"
        );
        ensure!(
            saved.traversal_prepared
                || (saved.first.is_none()
                    && saved.rope_view.is_none()
                    && saved.selected.is_empty()
                    && saved.separate_selected.is_empty()),
            "unprepared saved traversal contains cached state"
        );
        let ordinary: BTreeSet<_> = expected
            .iter()
            .chain(installed.persistent.iter())
            .copied()
            .collect();
        let separate: BTreeSet<_> = installed
            .separate_cells
            .values()
            .flatten()
            .copied()
            .collect();
        let rebind = |ids: Vec<(u64, usize)>,
                      allowed: &BTreeSet<usize>|
         -> Result<Vec<ScriptActorId>> {
            let mut seen = BTreeSet::new();
            ids.into_iter().map(|(old_generation, index)| {
                ensure!(old_generation == saved_generation && allowed.contains(&index) && seen.insert(index),
                    "saved traversal actor {index}: stale identity, duplicate or wrong membership");
                Ok(ScriptActorId { generation, index })
            }).collect()
        };
        let selected = rebind(saved.selected, &ordinary)?;
        let separate_selected = rebind(saved.separate_selected, &separate)?;
        if saved.traversal_prepared {
            let indices: Vec<_> = selected.iter().map(|id| id.index).collect();
            ensure!(
                indices.ends_with(&saved.persistent),
                "saved traversal lost persistent actor tail"
            );
        }
        Ok(Self {
            cells,
            persistent: saved.persistent,
            separate_cells,
            separate_selected,
            membership,
            first: saved.first,
            rope_view: saved.rope_view,
            traversal_prepared: saved.traversal_prepared,
            selected,
        })
    }
}
