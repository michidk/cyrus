//! Global script flags: reads, snapshots and assignment.
use super::*;

impl ScriptWorld {
    pub fn flags(&self) -> &[i32] {
        &self.flags
    }
    /// Capture ordered global values and latches without running scripts.
    /// The snapshot includes installed definitions for compatibility validation.
    pub fn snapshot_flags(&self) -> super::super::GlobalFlagsSnapshot {
        self.flag_state.snapshot(&self.flags)
    }

    /// Validate all flag definitions before replacing values and latches together.
    /// No native operations, initialization or effects run during restoration.
    /// World/actor restoration and cross-world retention remain host-owned.
    pub fn restore_flags(&mut self, snapshot: super::super::GlobalFlagsSnapshot) -> Result<()> {
        self.flag_state
            .restore(&mut self.flags, snapshot)
            .with_context(|| format!("world {} global flag restoration", self.world))
    }

    /// Read the global flag's latch without applying its native set/reset operation.
    pub fn global_flag_is_set(&self, index: usize) -> Result<bool> {
        anyhow::ensure!(
            index < self.flags.len(),
            "world {}: global flag {index} absent",
            self.world
        );
        Ok(self.flag_state.is_set(index))
    }
    /// Assign a raw value and optionally mark the latch, as the console does.
    /// A false `mark_set` preserves the latch; it does not clear it.
    pub fn assign_global_flag(&mut self, index: usize, value: i32, mark_set: bool) -> Result<()> {
        let slot = self
            .flags
            .get_mut(index)
            .with_context(|| format!("world {}: global flag {index} absent", self.world))?;
        *slot = value;
        if mark_set {
            self.flag_state.mark_set(index);
        }
        Ok(())
    }
}
