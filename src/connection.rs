//! Authenticated client connection usable with or without a window.
use crate::{
    EntityKey, EntityState, Position,
    wire::{Reply, Request},
};
use realm_network::{
    Client, Codec, Interpolator, NetworkError, PlayerId, ReplicationClient, WebSocketClient,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    num::NonZeroUsize,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

/// A client-visible update.
#[derive(Debug, PartialEq)]
pub enum ClientEvent {
    /// An authoritative replica is available, at the given tick.
    Snapshot(u64),
    /// An action was rejected by the game.
    Error(String),
    /// A public chat message and its authenticated sender.
    Chat(PlayerId, String),
}

/// A connected player, authoritative replica and positional interpolation buffers.
pub struct GameConnection {
    player: PlayerId,
    outbound: mpsc::Sender<Request>,
    inbound: mpsc::Receiver<Result<Reply, NetworkError>>,
    replica: ReplicationClient<EntityKey, EntityState>,
    buffers: HashMap<EntityKey, Interpolator<[f32; 2]>>,
    clock: Option<(Duration, Instant)>,
}

const DELAY: Duration = Duration::from_millis(100);

impl GameConnection {
    /// Connects and completes the protocol and token handshake on the current Tokio runtime.
    pub async fn connect(url: &str, token: impl Into<String>) -> Result<Self, NetworkError> {
        let codec = Codec::default();
        let socket = WebSocketClient::connect(url, codec.max_frame_size).await?;
        let mut client = Client::connect(socket, codec, token, Duration::from_secs(10)).await?;
        let player = client.welcome().player;
        let (outbound, mut requests) = mpsc::channel(64);
        let (events, inbound) = mpsc::channel(64);
        tokio::spawn(async move {
            let result: Result<(), NetworkError> = async {
                loop {
                    tokio::select! {
                        request = requests.recv() => match request {
                            Some(request) => client.send(&request).await?,
                            None => return client.close().await,
                        },
                        reply = client.recv() => {
                            let reply = reply?.ok_or(NetworkError::Disconnected)?;
                            if events.send(Ok(reply)).await.is_err() { return Ok(()); }
                        }
                    }
                }
            }
            .await;
            if let Err(error) = result {
                let _ = events.send(Err(error)).await;
            }
        });
        Ok(Self {
            player,
            outbound,
            inbound,
            replica: Default::default(),
            buffers: HashMap::new(),
            clock: None,
        })
    }
    /// Authenticated player identity.
    pub fn player(&self) -> PlayerId {
        self.player
    }
    /// All visible entities at the most recently applied tick.
    pub fn entities(&self) -> &HashMap<EntityKey, EntityState> {
        self.replica.states()
    }
    /// Samples a position 100 ms behind the advancing server clock.
    pub fn position(&self, entity: EntityKey) -> Option<Position> {
        let (time, received) = self.clock?;
        self.buffers
            .get(&entity)?
            .sample_at((time + received.elapsed()).saturating_sub(DELAY))
            .map(Position)
    }
    /// Enqueues an action without blocking the render thread. Reports a full queue to the caller.
    pub fn action(&self, name: &str, payload: impl Serialize) -> Result<(), NetworkError> {
        self.enqueue(Request::Action {
            name: name.into(),
            payload: Codec::default().encode(&payload)?.to_vec(),
        })
    }
    fn enqueue(&self, request: Request) -> Result<(), NetworkError> {
        self.outbound.try_send(request).map_err(|err| match err {
            mpsc::error::TrySendError::Full(_) => NetworkError::Full,
            mpsc::error::TrySendError::Closed(_) => NetworkError::Disconnected,
        })
    }
    /// Waits for the next server event and applies any replica changes.
    pub async fn next_event(&mut self) -> Result<ClientEvent, NetworkError> {
        let reply = self
            .inbound
            .recv()
            .await
            .ok_or(NetworkError::Disconnected)??;
        self.apply(reply)
    }
    /// Applies one queued event without waiting.
    pub fn poll(&mut self) -> Result<Option<ClientEvent>, NetworkError> {
        match self.inbound.try_recv() {
            Ok(reply) => self.apply(reply?).map(Some),
            Err(mpsc::error::TryRecvError::Empty) => Ok(None),
            Err(mpsc::error::TryRecvError::Disconnected) => Err(NetworkError::Disconnected),
        }
    }
    fn apply(&mut self, reply: Reply) -> Result<ClientEvent, NetworkError> {
        match reply {
            Reply::Chat(player, text) => Ok(ClientEvent::Chat(player, text)),
            Reply::Error(error) => Ok(ClientEvent::Error(error)),
            Reply::Snapshot(time, snapshot) => {
                if let Some(ack) = self.replica.apply(snapshot) {
                    // A later cumulative ack also covers a full outbound queue.
                    if let Err(NetworkError::Disconnected) = self.enqueue(Request::Ack(ack)) {
                        return Err(NetworkError::Disconnected);
                    }
                    self.clock = Some((time, Instant::now()));
                    self.buffers
                        .retain(|key, _| self.replica.states().contains_key(key));
                    for (&key, state) in self.replica.states() {
                        self.buffers
                            .entry(key)
                            .or_insert_with(|| {
                                Interpolator::new(DELAY, NonZeroUsize::new(32).unwrap())
                            })
                            .push(time, state.position.0);
                    }
                }
                Ok(ClientEvent::Snapshot(
                    self.replica.tick().unwrap_or_default(),
                ))
            }
        }
    }
}
