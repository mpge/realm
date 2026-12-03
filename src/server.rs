use crate::{
    EntityKey, EntityState, GameServer, Position, StoreError,
    simulation::Simulation,
    wire::{Reply, Request},
};
use realm_network::{
    Authenticator, NetworkError, PlayerId, ReplicationServer, Server, ServerConfig, ServerEvent,
    WebSocketServer,
};
use realm_runtime::{GameTime, TickLoop};
use std::{
    cell::OnceCell,
    collections::HashSet,
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::{net::ToSocketAddrs, runtime::Handle, sync::oneshot, task::JoinHandle};

// Sending this guard transfers stop ownership even if the listen future is cancelled
// between the simulation starting and its caller receiving the server handle.
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// Live listener and simulation. Dropping the handle requests graceful shutdown.
pub struct RunningServer {
    address: SocketAddr,
    stop: StopOnDrop,
    task: JoinHandle<Result<(), StoreError>>,
}
impl RunningServer {
    /// Bound address, including the assigned port when binding to port zero.
    pub fn local_addr(&self) -> SocketAddr {
        self.address
    }
    /// Requests a stop at the next tick boundary.
    pub fn request_stop(&self) {
        self.stop.0.store(true, Ordering::Release);
    }
    /// Waits for termination and the final character saves.
    pub async fn wait(&mut self) -> Result<(), StoreError> {
        (&mut self.task).await?
    }
}

impl GameServer {
    /// Binds a binary WebSocket listener on the current Tokio runtime and starts a simulation thread.
    pub async fn listen(
        self,
        address: impl ToSocketAddrs,
        auth: impl Authenticator,
    ) -> Result<RunningServer, StoreError> {
        let listener = WebSocketServer::bind(address).await?;
        let address = listener.local_addr()?;
        let net = Server::new(Handle::current(), ServerConfig::default(), auth);
        let mut listening = net.listen(listener);
        let (ready, started) = oneshot::channel();
        let mut simulation = spawn_simulation(move || {
            let rate = self.rate;
            let mut sim = self.build();
            let mut network = Multiplayer::new(net);
            let stop = OnceCell::<Arc<AtomicBool>>::new();
            let mut result = Ok(());
            {
                let mut clock = TickLoop::new(rate, 4, |time| {
                    if let Err(error) = network.tick(&mut sim, time) {
                        result = Err(error);
                        stop.get().unwrap().store(true, Ordering::Release);
                    }
                });
                stop.set(clock.stop_handle()).unwrap();
                if ready.send(StopOnDrop(clock.stop_handle())).is_ok() {
                    clock.run();
                }
            }
            let saved = sim.shutdown();
            result.and(saved)
        });
        let stop = started.await?;
        let listener_stop = stop.0.clone();
        let task = tokio::spawn(async move {
            tokio::select! {
                result = &mut simulation => { result??; listening.await??; }
                result = &mut listening => {
                    listener_stop.store(true, Ordering::Release);
                    simulation.await??;
                    result??;
                }
            }
            Ok(())
        });
        Ok(RunningServer {
            address,
            stop,
            task,
        })
    }
}

struct Multiplayer {
    net: Server<Request, Reply>,
    replication: ReplicationServer<EntityKey, EntityState>,
    previous: HashSet<EntityKey>,
}

fn spawn_simulation(
    run: impl FnOnce() -> Result<(), StoreError> + Send + 'static,
) -> JoinHandle<Result<(), StoreError>> {
    #[cfg(feature = "server")]
    if laravel::context::Context::current().is_some() {
        return laravel::task::spawn_blocking(run);
    }
    tokio::task::spawn_blocking(run)
}

impl Multiplayer {
    fn new(net: Server<Request, Reply>) -> Self {
        Self {
            net,
            replication: ReplicationServer::new(16.0).unwrap(),
            previous: HashSet::new(),
        }
    }
    fn send(&self, player: PlayerId, reply: Reply) -> Result<(), StoreError> {
        match self.net.send(player, reply) {
            Ok(()) | Err(NetworkError::Disconnected | NetworkError::Full) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
    fn tick(&mut self, sim: &mut Simulation, time: GameTime) -> Result<(), StoreError> {
        for event in self.net.poll() {
            match event {
                ServerEvent::Connected { player, .. } | ServerEvent::Resumed { player, .. } => {
                    self.replication.forget(player);
                    sim.join(player)?;
                }
                ServerEvent::Disconnected { player, .. } => {
                    sim.leave(player)?;
                    self.replication.forget(player);
                }
                ServerEvent::Message {
                    player,
                    message: Request::Ack(ack),
                } => {
                    self.replication.acknowledge(player, ack);
                }
                ServerEvent::Message {
                    player,
                    message: Request::Action { name, payload },
                } => {
                    if let Err(error) = sim.dispatch(player, &name, &payload) {
                        self.send(player, Reply::Error(error.to_string()))?;
                    }
                }
            }
        }
        sim.tick(time)?;
        for (sender, message) in sim.game.chat.drain(..) {
            for &player in sim.game.players.keys() {
                self.send(player, Reply::Chat(sender, message.clone()))?;
            }
        }
        let world = &mut sim.game.world;
        let positioned: Vec<_> = world
            .query::<&Position>()
            .map(|(entity, pos)| (entity, *pos))
            .collect();
        let mut current = HashSet::with_capacity(positioned.len());
        for (entity, position) in positioned {
            let key = EntityKey::from(entity);
            let mut components = std::collections::BTreeMap::new();
            for (&name, encode) in &sim.encoders {
                if let Some(bytes) = encode(world, entity)? {
                    components.insert(name.into(), bytes);
                }
            }
            let state = EntityState {
                position,
                player: world.get::<PlayerId>(entity).copied(),
                components,
            };
            self.replication.set(key, position.0, state)?;
            current.insert(key);
        }
        for stale in self.previous.difference(&current) {
            self.replication.remove(*stale);
        }
        self.previous = current;
        for (&player, &entity) in &sim.game.players {
            let focus = world
                .get::<Position>(entity)
                .ok_or("missing player position")?
                .0;
            let snapshot = self
                .replication
                .snapshot(player, time.tick.0, focus, 128.0)?;
            self.send(player, Reply::Snapshot(time.elapsed, snapshot))?;
        }
        Ok(())
    }
}
