//! Fixed-tick multiplayer games with typed actions, replicated entities and persistent characters.
//!
//! Use the default `server` feature for Laravel Rust, `client` for native rendering,
//! and `testing` for headless feature tests with ordinary `#[test]` functions.

/// Standalone entity component system.
pub use realm_ecs as ecs;
/// Standalone inventory, progression and combat rules.
pub use realm_gameplay as rules;
/// Standalone multiplayer protocol and transports.
pub use realm_network as network;
/// Native renderer, input and window types.
#[cfg(feature = "client")]
pub use realm_render as render;
/// Fixed-tick lifecycle, scheduling and math.
pub use realm_runtime as runtime;

pub mod wire;
pub use wire::{EntityKey, EntityState, Position, Replicate};
#[cfg(feature = "client")]
pub mod client;
#[cfg(any(feature = "testing", feature = "client"))]
pub mod connection;
#[cfg(feature = "server")]
pub mod integration;
#[cfg(feature = "testing")]
pub mod testing;
#[cfg(feature = "server")]
pub use integration::RealmServiceProvider;

#[cfg(any(feature = "server", feature = "testing"))]
mod gameplay;
#[cfg(any(feature = "server", feature = "testing"))]
pub use gameplay::{Health, Inventory, MoveTarget, Npc, ResourceNode, Skills, Spawn};
#[cfg(any(feature = "server", feature = "testing"))]
mod router;
#[cfg(any(feature = "server", feature = "testing"))]
pub use router::{
    ActionContext, ActionError, ActionGuard, ActionResult, ActionRoute, Cooldown, GameRouter,
    MustBeAlive,
};
#[cfg(any(feature = "server", feature = "testing"))]
mod simulation;
#[cfg(any(feature = "server", feature = "testing"))]
pub use simulation::{Game, GameServer};
#[cfg(any(feature = "server", feature = "testing"))]
mod store;
#[cfg(any(feature = "server", feature = "testing"))]
pub use store::{Character, MemoryPlayerStore, PlayerStore, SavedInventory, StoreError};
#[cfg(any(feature = "server", feature = "testing"))]
mod server;
#[cfg(any(feature = "server", feature = "testing"))]
pub use server::RunningServer;

/// Common types for game definitions, actions, clients and feature tests.
pub mod prelude {
    #[cfg(feature = "server")]
    pub use crate::RealmServiceProvider;
    #[cfg(feature = "client")]
    pub use crate::client::{ClientApp, ClientView};
    #[cfg(any(feature = "testing", feature = "client"))]
    pub use crate::connection::{ClientEvent, GameConnection};
    #[cfg(feature = "testing")]
    pub use crate::testing::TestGame;
    #[cfg(any(feature = "server", feature = "testing"))]
    pub use crate::{
        ActionContext, ActionError, ActionGuard, ActionResult, Cooldown, Game, GameRouter,
        GameServer, Health, Inventory, MoveTarget, MustBeAlive, Npc, PlayerStore, ResourceNode,
        Skills, Spawn,
    };
    pub use crate::{
        EntityKey, EntityState, Position, Replicate,
        ecs::{Entity, World},
        network::PlayerId,
        rules::{
            Item, ItemDefinition, ItemId, ItemStack, NpcDefinition, ResourceNodeDefinition, Skill,
        },
        runtime::{DurationExt, GameTime, Plugin, Stage, TickRate},
    };
}
