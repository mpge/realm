//! Messages shared by the game server and its clients.
use realm_ecs::Entity;
use realm_network::{Ack, Codec, CodecError, PlayerId, Snapshot};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, time::Duration};

/// World coordinates in game units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Position(
    /// Horizontal and vertical world coordinates.
    pub [f32; 2],
);

/// Generation-aware identity for a positioned entity on the wire.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityKey(
    /// Entity generation in the upper 32 bits and index in the lower 32 bits.
    pub u64,
);

impl From<Entity> for EntityKey {
    fn from(entity: Entity) -> Self {
        Self((u64::from(entity.generation()) << 32) | u64::from(entity.index()))
    }
}

/// Opts a serde component into replication under a stable wire name.
pub trait Replicate: Serialize + DeserializeOwned + 'static {
    /// Unique component name shared by server and client.
    const NAME: &'static str;
}

/// One visible entity, including its registered public components.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntityState {
    /// Authoritative world position.
    pub position: Position,
    /// Player controlling the entity, when present.
    pub player: Option<PlayerId>,
    /// Postcard values by registered component name.
    pub components: BTreeMap<String, Vec<u8>>,
}

impl EntityState {
    /// Reads a registered component from the latest snapshot.
    pub fn component<T: Replicate>(&self) -> Result<Option<T>, CodecError> {
        self.components
            .get(T::NAME)
            .map(|bytes| Codec::default().decode(bytes))
            .transpose()
    }
}

/// Client-to-server application frame after the authenticated handshake.
#[derive(Serialize, Deserialize)]
pub enum Request {
    /// Invokes a named route with exactly one postcard-encoded value.
    Action {
        /// Registered action name.
        name: String,
        /// Encoded typed action payload.
        payload: Vec<u8>,
    },
    /// Confirms the replica baseline retained by this client.
    Ack(Ack),
}

/// Server-to-client application frame.
#[derive(Clone, Serialize, Deserialize)]
pub enum Reply {
    /// Elapsed simulation time and the interest-filtered changes for this player.
    Snapshot(Duration, Snapshot<EntityKey, EntityState>),
    /// Reason the requesting player's action was rejected.
    Error(String),
    /// Public message with its authenticated author.
    Chat(PlayerId, String),
}
