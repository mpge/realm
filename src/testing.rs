//! Headless feature tests and a two-client localhost WebSocket fixture.
//!
//! ```
//! use realm::prelude::*;
//!
//! let mut game = TestGame::new();
//! let player = game.player().spawn();
//! player.action("player.move", Position([1.0, 0.0])).unwrap();
//! game.advance_ticks(5);
//! game.with_game(|game| {
//!     assert_eq!(game.world.get::<Position>(player.entity()), Some(&Position([1.0, 0.0])));
//! });
//! ```
use crate::{
    ActionError, ActionResult, EntityKey, Game, GameServer, Inventory, Position, RunningServer,
    Skills, Spawn, StoreError, connection::GameConnection, simulation::Simulation,
};
use realm_ecs::Entity;
use realm_gameplay::{Item, ItemId, Skill, xp_for_level};
use realm_network::{AuthenticationError, Authenticator, Codec, PlayerId, async_trait};
use realm_runtime::{DurationExt, GameTime, Tick, TickRate};
use serde::Serialize;
use std::{cell::RefCell, rc::Rc};

/// A game stepped by the test thread, with the same routes, store hooks and systems as a live server.
pub struct TestGame {
    sim: Rc<RefCell<Simulation>>,
    next_player: u64,
    rate: TickRate,
}
impl Default for TestGame {
    fn default() -> Self {
        Self::new()
    }
}
impl TestGame {
    /// Starts a headless game backed by an in-memory character store.
    pub fn new() -> Self {
        Self::with_server(GameServer::new())
    }
    /// Starts a headless game using the supplied application's setup.
    pub fn with_server(server: GameServer) -> Self {
        let rate = server.rate;
        Self {
            sim: Rc::new(RefCell::new(server.build())),
            next_player: 1,
            rate,
        }
    }
    /// Begins a character fixture using the next player ID.
    pub fn player(&mut self) -> TestPlayerBuilder<'_> {
        while self
            .sim
            .borrow()
            .game
            .player_entity(PlayerId(self.next_player))
            .is_some()
        {
            self.next_player += 1;
        }
        let player = PlayerId(self.next_player);
        self.next_player += 1;
        TestPlayerBuilder {
            game: self,
            player,
            setup: vec![],
        }
    }
    /// Spawns a game-defined fixture.
    pub fn spawn<T: Spawn>(&self) -> Entity {
        T::spawn(&mut self.sim.borrow_mut().game)
    }
    /// Inspects or changes game state on the simulation thread.
    pub fn with_game<T>(&self, f: impl FnOnce(&mut Game) -> T) -> T {
        f(&mut self.sim.borrow_mut().game)
    }
    /// Advances exactly the requested number of fixed ticks without sleeping.
    pub fn advance_ticks(&self, n: u64) {
        let mut sim = self.sim.borrow_mut();
        for _ in 0..n {
            let prior = sim.game.time;
            let tick = Tick(prior.tick.0 + 1);
            let elapsed = tick.0.ticks(self.rate);
            sim.tick(GameTime {
                tick,
                elapsed,
                delta: elapsed - prior.elapsed,
            })
            .expect("test tick failed");
        }
    }
    /// Takes public chat messages in dispatch order.
    pub fn drain_chat(&self) -> Vec<(PlayerId, String)> {
        std::mem::take(&mut self.sim.borrow_mut().game.chat)
    }
    /// Starts a real loopback server and authenticates two independent WebSocket clients.
    pub async fn networked() -> Result<NetworkGame, StoreError> {
        NetworkGame::start(GameServer::new()).await
    }
    /// Saves and removes a player, as on disconnect.
    pub fn disconnect(&self, player: PlayerId) -> Result<(), StoreError> {
        self.sim.borrow_mut().leave(player)
    }
    /// Rejoins using the same durable identity.
    pub fn reconnect(&self, player: PlayerId) -> Result<TestPlayer, StoreError> {
        let entity = self.sim.borrow_mut().join(player)?;
        Ok(TestPlayer {
            sim: self.sim.clone(),
            player,
            entity,
        })
    }
}
impl Drop for TestGame {
    fn drop(&mut self) {
        if let Err(error) = self.sim.borrow_mut().shutdown()
            && !std::thread::panicking()
        {
            panic!("test game shutdown failed: {error}");
        }
    }
}

type ConfigurePlayer = Box<dyn FnOnce(&mut Game, Entity)>;
/// Fluent character setup for a feature test.
pub struct TestPlayerBuilder<'a> {
    game: &'a TestGame,
    player: PlayerId,
    setup: Vec<ConfigurePlayer>,
}
impl TestPlayerBuilder<'_> {
    /// Grants the XP needed for a starting skill level.
    pub fn skill<S: Skill + 'static>(mut self, level: u8) -> Self {
        self.setup.push(Box::new(move |game, entity| {
            game.world
                .get_mut::<Skills>(entity)
                .unwrap()
                .gain::<S>(xp_for_level(level));
        }));
        self
    }
    /// Registers the item and puts the quantity into the player's inventory.
    pub fn give<I: Item>(mut self, quantity: u32) -> Self {
        self.setup.push(Box::new(move |game, entity| {
            let item = game.items.register::<I>().unwrap();
            game.world
                .get_mut::<Inventory>(entity)
                .unwrap()
                .0
                .add(item, quantity, &game.items)
                .unwrap();
        }));
        self
    }
    /// Joins the game and applies the requested fixture state.
    pub fn spawn(self) -> TestPlayer {
        let player = self
            .game
            .reconnect(self.player)
            .expect("failed to join test game");
        self.game.with_game(|game| {
            for setup in self.setup {
                setup(game, player.entity);
            }
        });
        player
    }
}

/// Handle for dispatching actions as one authenticated test player.
pub struct TestPlayer {
    sim: Rc<RefCell<Simulation>>,
    player: PlayerId,
    entity: Entity,
}
impl TestPlayer {
    /// Durable player identity.
    pub fn id(&self) -> PlayerId {
        self.player
    }
    /// ECS handle for this join.
    pub fn entity(&self) -> Entity {
        self.entity
    }
    /// Places the character within interaction distance of a fixture.
    pub fn move_near(&self, target: Entity) {
        let mut sim = self.sim.borrow_mut();
        let pos = *sim
            .game
            .world
            .get::<Position>(target)
            .expect("target has no position");
        assert!(
            sim.game.world.insert(self.entity, pos),
            "player is disconnected"
        );
        sim.game.world.remove::<crate::MoveTarget>(self.entity);
    }
    /// Uses the game's ordinary interaction route.
    pub fn interact(&self, entity: Entity) -> ActionResult {
        self.action("player.interact", EntityKey::from(entity))
    }
    /// Encodes a typed payload and dispatches through the game's router and guards.
    pub fn action(&self, name: &str, payload: impl Serialize) -> ActionResult {
        let bytes = Codec::default()
            .encode(&payload)
            .map_err(|e| ActionError(e.to_string()))?;
        let mut sim = self.sim.borrow_mut();
        if sim.game.player_entity(self.player) != Some(self.entity) {
            return Err(ActionError("player is disconnected".into()));
        }
        sim.dispatch(self.player, name, &bytes)
    }
    /// Asserts that at least the requested number of units is present.
    pub fn assert_has_item<I: Item>(&self, quantity: u32) {
        let sim = self.sim.borrow();
        let actual = sim
            .game
            .world
            .get::<Inventory>(self.entity)
            .unwrap()
            .0
            .count(ItemId::of::<I>());
        assert!(
            actual >= u64::from(quantity),
            "expected {quantity} of {}, found {actual}",
            I::definition().name
        );
    }
}

struct FixtureAuth;
#[async_trait]
impl Authenticator for FixtureAuth {
    async fn authenticate(&self, token: &str) -> Result<PlayerId, AuthenticationError> {
        match token {
            "fixture-one" => Ok(PlayerId(1)),
            "fixture-two" => Ok(PlayerId(2)),
            _ => Err(AuthenticationError),
        }
    }
}

/// A real, ephemeral loopback game with two authenticated clients.
pub struct NetworkGame {
    /// The first connected player.
    pub first: GameConnection,
    /// The second connected player.
    pub second: GameConnection,
    /// Listener and simulation handle.
    pub server: RunningServer,
}
impl NetworkGame {
    /// Starts the supplied game on an OS-assigned localhost port.
    pub async fn start(server: GameServer) -> Result<Self, StoreError> {
        let server = server.listen(("127.0.0.1", 0), FixtureAuth).await?;
        let url = format!("ws://{}", server.local_addr());
        let first = GameConnection::connect(&url, "fixture-one").await?;
        let second = GameConnection::connect(&url, "fixture-two").await?;
        Ok(Self {
            first,
            second,
            server,
        })
    }
    /// Stops the simulation and waits for cleanup.
    pub async fn shutdown(mut self) -> Result<(), StoreError> {
        self.server.request_stop();
        self.server.wait().await
    }
}
