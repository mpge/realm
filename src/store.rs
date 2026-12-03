use crate::Position;
use realm_network::PlayerId;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
};

/// A portable inventory save, in display order. Empty slots are compacted on load.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedInventory {
    /// Total slot capacity, including unused slots.
    pub capacity: usize,
    /// Occupied stacks as stable item ID and quantity.
    pub stacks: Vec<(u64, u32)>,
}

/// Durable player state, independent of ECS entity lifetimes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Character {
    /// Last saved world coordinates.
    pub position: Position,
    /// Accumulated XP by persistent skill name.
    pub skills: BTreeMap<String, u64>,
    /// Inventory capacity and contents.
    pub inventory: SavedInventory,
}

/// Persistence errors are propagated to the server owner.
pub type StoreError = Box<dyn std::error::Error + Send + Sync>;

/// Character repository called in order on the dedicated simulation thread.
pub trait PlayerStore: Send + Sync + 'static {
    /// Loads a character, returning None on first join.
    fn load(&self, player: PlayerId) -> Result<Option<Character>, StoreError>;
    /// Atomically creates or replaces the character for this identity.
    fn save(&self, player: PlayerId, character: &Character) -> Result<(), StoreError>;
}

/// Shareable in-process character repository.
#[derive(Default, Clone)]
pub struct MemoryPlayerStore(Arc<Mutex<HashMap<PlayerId, Character>>>);

impl PlayerStore for MemoryPlayerStore {
    fn load(&self, player: PlayerId) -> Result<Option<Character>, StoreError> {
        Ok(self
            .0
            .lock()
            .expect("character store poisoned")
            .get(&player)
            .cloned())
    }
    fn save(&self, player: PlayerId, character: &Character) -> Result<(), StoreError> {
        self.0
            .lock()
            .expect("character store poisoned")
            .insert(player, character.clone());
        Ok(())
    }
}
