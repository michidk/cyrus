//! Prepared combat moves with authored omissions retained explicitly.
use serde::{Deserialize, Serialize};

/// One attack's ordered motions and constructor range accumulators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attack {
    /// Distinguishes an authored combo even when its motion list has zero or one entry.
    pub is_combo: bool,
    pub motions: Vec<Motion>,
    pub min_range: i32,
    pub max_range: i32,
}

/// One prepared COMBAT.INI motion. Preservation's numeric loading rules turn
/// authored omissions into zero. Optional fields let runtime queries reject
/// incomplete synthetic or stale captures instead of guessing values there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Motion {
    pub section: u32,
    pub kind: i32,
    pub animation_group: i32,
    pub min_range: i32,
    pub max_range: i32,
    pub first_collide_frame: i32,
    pub collide_duration: i32,
    pub arc: Option<i32>,
    pub arc_center: Option<i32>,
    pub elevation: Option<i32>,
    pub damage: Option<i32>,
    pub force: Option<i32>,
    pub defense: Option<i32>,
    pub first_defend_frame: Option<i32>,
    pub defend_duration: Option<i32>,
    pub col_vertex: Option<i32>,
    pub col_sphere_size: Option<i32>,
}

/// Prepare the contiguous attack table described in preservation's COMBAT.INI rules.
/// Combo references select motion sections directly, in authored order.
#[cfg(feature = "parsers")]
pub fn prepare(ini: &rgpre::import::combat_ini::CombatIni) -> anyhow::Result<Vec<Attack>> {
    use anyhow::{Context, ensure};
    use rgpre::import::combat_ini::AttackType;
    let mut attacks = Vec::new();
    for index in 0.. {
        let Some(record) = ini.attacks.get(&index) else {
            break;
        };
        if record.attack_type.is_none() && record.damage.is_none() {
            break;
        }
        let context = format!("COMBAT.INI attack{index:02}");
        let combo = record.attack_type.unwrap_or(AttackType::Melee) == AttackType::Combo;
        let sections = if combo {
            let count = record
                .num_attacks
                .context(format!("{context}: num_attacks absent"))?;
            let children = [record.attack00, record.attack01, record.attack02];
            ensure!(
                count <= children.len() as u32,
                "{context}: num_attacks {count} exceeds supported reference fields"
            );
            children[..count as usize]
                .iter()
                .enumerate()
                .map(|(slot, child)| child.context(format!("{context}: attack{slot:02} absent")))
                .collect::<anyhow::Result<Vec<_>>>()?
        } else {
            vec![index]
        };
        let motions = sections
            .into_iter()
            .map(|section| {
                let source = ini
                    .attacks
                    .get(&section)
                    .with_context(|| format!("{context}: referenced attack{section:02} absent"))?;
                Ok(Motion::prepare(section, source))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let (min_range, max_range) = if combo {
            motions.iter().fold((65535, -1), |(min, max), motion| {
                (min.min(motion.min_range), max.max(motion.max_range))
            })
        } else {
            (motions[0].min_range, motions[0].max_range)
        };
        attacks.push(Attack {
            is_combo: combo,
            motions,
            min_range,
            max_range,
        });
    }
    Ok(attacks)
}

#[cfg(feature = "parsers")]
impl Motion {
    fn prepare(section: u32, source: &rgpre::import::combat_ini::Attack) -> Self {
        use rgpre::import::combat_ini::{AttackType, Elevation};
        let kind = match source.attack_type.unwrap_or(AttackType::Melee) {
            AttackType::Melee => 0,
            AttackType::Missile => 1,
            AttackType::Combo => 2,
            AttackType::Stab => 3,
            AttackType::Finishing => 4,
            AttackType::Unknown(value) => value,
        };
        Self {
            section,
            kind,
            animation_group: source.animation.unwrap_or(0).wrapping_add(97),
            min_range: source.min_range.unwrap_or(0),
            max_range: source.max_range.unwrap_or(0),
            first_collide_frame: source.first_collide_frame.unwrap_or(0),
            collide_duration: source.collide_duration.unwrap_or(0),
            arc: Some(source.arc.unwrap_or(0)),
            arc_center: Some(source.arc_center.unwrap_or(0)),
            elevation: Some(match source.elevation.unwrap_or(Elevation::Regular) {
                Elevation::Regular => 0,
                Elevation::Above => 1,
                Elevation::Below => 2,
                Elevation::Unknown(value) => value,
            }),
            damage: Some(source.damage.unwrap_or(0)),
            force: Some(source.force.unwrap_or(0)),
            defense: Some(source.defense.unwrap_or(0)),
            first_defend_frame: Some(source.first_defend_frame.unwrap_or(0)),
            defend_duration: Some(source.defend_duration.unwrap_or(0)),
            col_vertex: Some(source.col_vertex.unwrap_or(0)),
            col_sphere_size: Some(source.col_sphere_size.unwrap_or(0)),
        }
    }
}

#[cfg(test)]
#[cfg(feature = "parsers")]
mod tests {
    use super::*;
    use rgpre::import::combat_ini::CombatIni;

    fn motion(section: u32, minimum: i32, maximum: i32) -> String {
        format!(
            "[attack{section:02}]\ntype=0\nmin_range={minimum}\nmax_range={maximum}\nanimation=5\nfirst_collide_frame=3\ncollide_duration=2\n"
        )
    }

    #[test]
    fn combo_keeps_order_and_original_range_accumulator_bounds() {
        let text = format!(
            "[misc]\n[attack00]\ntype=2\nnum_attacks=2\nattack00=8\nattack01=7\n{}{}",
            motion(7, 80000, -4),
            motion(8, 90000, -2)
        );
        let attacks = prepare(&CombatIni::parse(&text).unwrap()).unwrap();
        assert_eq!(attacks.len(), 1);
        assert_eq!(
            attacks[0]
                .motions
                .iter()
                .map(|motion| motion.section)
                .collect::<Vec<_>>(),
            [8, 7]
        );
        assert_eq!((attacks[0].min_range, attacks[0].max_range), (65535, -1));
        assert_eq!(attacks[0].motions[0].animation_group, 102);
        assert_eq!(attacks[0].motions[0].arc_center, Some(0));
    }

    #[test]
    fn single_preserves_ranges_and_empty_record_ends_table() {
        let text = format!(
            "[misc]\n{}[attack01]\narc=4\n{}",
            motion(0, 80000, -4),
            motion(2, 1, 2)
        );
        let attacks = prepare(&CombatIni::parse(&text).unwrap()).unwrap();
        assert_eq!(attacks.len(), 1);
        assert_eq!((attacks[0].min_range, attacks[0].max_range), (80000, -4));
    }

    #[test]
    fn admitted_motion_omissions_load_as_zero_without_changing_raw_fields() {
        let ini = CombatIni::parse("[misc]\n[attack00]\ndamage=1\n").unwrap();
        assert_eq!(ini.attacks[&0].animation, None);
        assert_eq!(ini.attacks[&0].col_sphere_size, None);
        let attacks = prepare(&ini).unwrap();
        let motion = &attacks[0].motions[0];
        assert_eq!(
            (
                motion.kind,
                motion.animation_group,
                motion.min_range,
                motion.max_range
            ),
            (0, 97, 0, 0)
        );
        assert_eq!(
            (motion.first_collide_frame, motion.collide_duration),
            (0, 0)
        );
        assert_eq!(
            [
                motion.arc,
                motion.arc_center,
                motion.elevation,
                motion.force,
                motion.defense,
                motion.first_defend_frame,
                motion.defend_duration,
                motion.col_vertex,
                motion.col_sphere_size
            ],
            [Some(0); 9]
        );
        assert_eq!(motion.damage, Some(1));
        let ini = CombatIni::parse("[misc]\n[attack00]\ntype=0\nanimation=2147483647\n").unwrap();
        assert_eq!(
            prepare(&ini).unwrap()[0].motions[0].animation_group,
            -2147483552
        );
    }
    #[test]
    fn invalid_combo_references_report_the_owning_section() {
        for (fields, expected) in [
            ("num_attacks=4", "num_attacks 4 exceeds"),
            ("num_attacks=1", "attack00: attack00 absent"),
            (
                "num_attacks=1\nattack00=9",
                "attack00: referenced attack09 absent",
            ),
        ] {
            let text = format!("[misc]\n[attack00]\ntype=2\n{fields}\n");
            let error = prepare(&CombatIni::parse(&text).unwrap()).unwrap_err();
            assert!(format!("{error:#}").contains(expected), "{error:#}");
        }
    }
}

/// One defense move. Omitted geometry and timing remain explicitly unavailable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Defense {
    pub animation_group: i32,
    pub min_range: Option<i32>,
    pub max_range: i32,
    pub first_collide_frame: Option<i32>,
    pub collide_duration: Option<i32>,
    pub arc: Option<i32>,
}

/// Prepare the numbered defense prefix ending at the first zero maximum range.
/// Admission and animation conversion follow preservation's runtime defense loading rules.
#[cfg(feature = "parsers")]
pub fn prepare_defenses(
    ini: &rgpre::import::combat_ini::CombatIni,
) -> anyhow::Result<Vec<Defense>> {
    use anyhow::Context;
    let mut defenses = Vec::new();
    for section in 0.. {
        let Some(source) = ini.defenses.get(&section) else {
            break;
        };
        let max_range = source.max_range.unwrap_or(0);
        if max_range == 0 {
            break;
        }
        let animation_group = source
            .animation
            .with_context(|| format!("COMBAT.INI defend{section:02}: animation absent"))?
            .wrapping_add(97);
        defenses.push(Defense {
            animation_group,
            min_range: source.min_range,
            max_range,
            first_collide_frame: source.first_collide_frame,
            collide_duration: source.collide_duration,
            arc: source.arc,
        });
    }
    Ok(defenses)
}

#[cfg(test)]
#[cfg(feature = "parsers")]
mod defense_tests {
    use super::*;
    use rgpre::import::combat_ini::CombatIni;

    #[test]
    fn defense_prefix_uses_nonzero_maximum_and_preserves_omissions() {
        let ini = CombatIni::parse("[misc]\n[defend00]\nmax_range=-1\nanimation=5\n[defend01]\nmax_range=0\nanimation=6\n[defend02]\nmax_range=10\nanimation=7\n").unwrap();
        assert_eq!(
            prepare_defenses(&ini).unwrap(),
            vec![Defense {
                animation_group: 102,
                min_range: None,
                max_range: -1,
                first_collide_frame: None,
                collide_duration: None,
                arc: None,
            }]
        );
    }

    #[test]
    fn absent_section_ends_scan_and_missing_animation_is_contextual() {
        let ini = CombatIni::parse("[misc]\n[defend01]\nmax_range=1\nanimation=5\n").unwrap();
        assert!(prepare_defenses(&ini).unwrap().is_empty());
        let ini = CombatIni::parse("[misc]\n[defend00]\nmax_range=1\n").unwrap();
        assert!(
            prepare_defenses(&ini)
                .unwrap_err()
                .to_string()
                .contains("defend00: animation absent")
        );
    }
}
