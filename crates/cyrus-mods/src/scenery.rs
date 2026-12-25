//! Placed static scenery mods may tilt about its base, such as swaying plants.
use bevy::prelude::*;
use cyrus_render::hooks::{Scenery as Pieces, SceneryTilts};
use std::collections::HashMap;
use wasvy::prelude::*;

/// The placed static models of the loaded world and the tilts mods wrote this frame.
#[derive(Component, Reflect, Default, WasvyComponent)]
#[reflect(Component)]
pub struct Scenery {
    revision: u64,
    models: Vec<String>,
    bases: Vec<Vec<f32>>,
    tilts: HashMap<u32, Vec<f32>>,
}

// Queried `Mut` for `tilt`, so every method takes `&mut self` (see `api`).
#[wasvy::methods]
impl Scenery {
    pub fn names(&mut self, offset: u32, limit: u32) -> Vec<String> {
        if limit > 256 {
            return vec![];
        }
        self.models
            .iter()
            .skip(offset as usize)
            .take(limit as usize)
            .cloned()
            .collect()
    }
    /// Four values per piece: present flag followed by its scene-space base.
    pub fn bases(&mut self, offset: u32, limit: u32) -> Vec<f32> {
        if limit > 256 {
            return vec![];
        }
        self.models
            .iter()
            .enumerate()
            .skip(offset as usize)
            .take(limit as usize)
            .flat_map(|(i, _)| match self.bases.get(i).map(Vec::as_slice) {
                Some(&[x, y, z]) => [1., x, y, z],
                _ => [0.; 4],
            })
            .collect()
    }
    /// Bounded batch. Structural errors leave the previously submitted tilts intact.
    pub fn tilts(&mut self, indices: Vec<u32>, rotations: Vec<f32>) -> bool {
        if indices.len() > 256 || rotations.len() != indices.len() * 4 {
            return false;
        }
        let requested: HashMap<_, _> = indices
            .into_iter()
            .zip(rotations.as_chunks::<4>().0.iter().map(|q| q.to_vec()))
            .collect();
        let valid = valid_tilts(requested.clone(), self.models.len());
        if valid.len() != requested.len() {
            return false;
        }
        self.tilts.extend(requested);
        true
    }
    pub fn revision(&mut self) -> u64 {
        self.revision
    }
    pub fn count(&mut self) -> u32 {
        self.models.len() as u32
    }
    pub fn model(&mut self, index: u32) -> String {
        self.models.get(index as usize).cloned().unwrap_or_default()
    }
    pub fn base(&mut self, index: u32) -> Vec<f32> {
        self.bases.get(index as usize).cloned().unwrap_or_default()
    }
    pub fn tilt(&mut self, index: u32, rotation: Vec<f32>) {
        self.tilts.insert(index, rotation);
    }
}

/// Publishes the scenery and hands this frame's valid tilts to the presentation.
pub(crate) fn publish(
    mut host: Query<&mut Scenery>,
    pieces: Res<Pieces>,
    mut tilts: ResMut<SceneryTilts>,
) {
    let Ok(mut scenery) = host.single_mut() else {
        return;
    };
    let written = std::mem::take(&mut scenery.tilts);
    // Tilts written for an older list would turn the wrong pieces.
    tilts.0 = if scenery.revision == pieces.revision {
        valid_tilts(written, pieces.pieces.len())
    } else {
        HashMap::new()
    };
    if scenery.revision != pieces.revision {
        scenery.revision = pieces.revision;
        scenery.models = pieces.pieces.iter().map(|p| p.model.clone()).collect();
    }
    scenery.bases = pieces
        .pieces
        .iter()
        .map(|p| p.base.to_array().to_vec())
        .collect();
}

/// Keeps rotations of four finite values for pieces that exist, normalized; a mod's NaN, zero
/// quaternion or stale index never reaches a transform.
fn valid_tilts(written: HashMap<u32, Vec<f32>>, count: usize) -> HashMap<u32, Quat> {
    written
        .into_iter()
        .filter(|(index, _)| (*index as usize) < count)
        .filter_map(|(index, rotation)| match rotation[..] {
            [x, y, z, w] => crate::api::normalized_rotation([x, y, z, w]).map(|q| (index, q)),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_finite_rotations_of_existing_pieces_pass() {
        let written = HashMap::from([
            (0, vec![0.0, 0.0, 0.0, 2.0]),
            (1, vec![f32::NAN, 0.0, 0.0, 1.0]),
            (2, vec![0.0, 0.0, 0.0, 0.0]),
            (3, vec![0.0, 0.0, 1.0]),
            (9, vec![0.0, 0.0, 0.0, 1.0]),
        ]);
        let tilts = valid_tilts(written, 4);
        assert_eq!(tilts.len(), 1);
        assert_eq!(tilts[&0], Quat::IDENTITY);
    }
}

#[cfg(test)]
mod batch_tests {
    use super::*;
    #[test]
    fn pages_and_batches_preserve_indices_and_reject_invalid_updates_atomically() {
        let mut scenery = Scenery {
            models: vec!["TREE".into(), "BARREL".into()],
            bases: vec![vec![1., 2., 3.], vec![4., 5., 6.]],
            ..default()
        };
        assert_eq!(scenery.names(1, 1), vec!["BARREL"]);
        assert_eq!(scenery.bases(1, 1), vec![1., 4., 5., 6.]);
        assert!(scenery.tilts(vec![0], vec![0., 0., 0., 2.]));
        assert!(!scenery.tilts(vec![1], vec![0.; 4]));
        assert!(!scenery.tilts(vec![1], vec![0.; 3]));
        assert_eq!(scenery.tilts.len(), 1);
        assert!(scenery.bases(0, 257).is_empty());
    }
}
