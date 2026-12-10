//! `Brain`: memories, sensors, activities and behaviors.

/// `MemoryModuleType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Memory {
    IsPanicking,
}

/// `Brain`.
#[derive(Clone, Debug, Default)]
pub struct Brain {
    memories: Vec<(Memory, Option<i64>)>,
}

impl Brain {
    /// `hasMemoryValue`.
    pub fn has_memory(&self, m: Memory) -> bool {
        self.memories.iter().any(|(k, v)| *k == m && v.is_some())
    }
}
