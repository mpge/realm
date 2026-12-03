use crate::{
    ActionContext, ActionError, ActionResult, Character, GameRouter, Health, Inventory,
    MemoryPlayerStore, MustBeAlive, PlayerStore, Position, Replicate, SavedInventory, Skills,
    StoreError, gameplay,
};
use realm_ecs::{Entity, World};
use realm_gameplay::{CombatStats, ItemId, ItemRegistry};
use realm_network::{Codec, PlayerId};
use realm_runtime::{Builder, DetRng, GameTime, Lifecycle, Plugin, Scheduler, Stage, TickRate};
use std::{collections::HashMap, num::NonZeroU64};

/// State passed to world setup, plugins and game actions.
pub struct Game {
    /// Authoritative entities, components and application resources.
    pub world: World,
    /// Registered item definitions used by gathering and inventory restoration.
    pub items: ItemRegistry,
    /// Time at the current simulation boundary.
    pub time: GameTime,
    /// Deterministic random stream for game systems.
    pub rng: DetRng,
    pub(crate) players: HashMap<PlayerId, Entity>,
    pub(crate) chat: Vec<(PlayerId, String)>,
    pub(crate) move_speed: f64,
    pub(crate) reach: f64,
}

impl Game {
    /// Resolves an authenticated player to the current live character.
    pub fn player_entity(&self, player: PlayerId) -> Option<Entity> {
        self.players.get(&player).copied()
    }
}

type Setup = Box<dyn FnOnce(&mut Game) + Send>;
type Install = Box<dyn FnOnce(&mut Builder<Game>) + Send>;
type Hook = Box<dyn FnMut(&mut Game, PlayerId, Entity) + Send>;
pub(crate) type Encoder = fn(&World, Entity) -> Result<Option<Vec<u8>>, realm_network::CodecError>;

/// Assembles a fixed-tick game. Setup and plugin installation run on the world-owning thread.
pub struct GameServer {
    pub(crate) rate: TickRate,
    setups: Vec<Setup>,
    plugins: Vec<Install>,
    router: GameRouter,
    join: Vec<Hook>,
    leave: Vec<Hook>,
    encoders: std::collections::BTreeMap<&'static str, Encoder>,
    store: Box<dyn PlayerStore>,
    save_interval: NonZeroU64,
    seed: u64,
}

impl Default for GameServer {
    fn default() -> Self {
        let mut router = GameRouter::new();
        router
            .action("player.move", gameplay::move_to)
            .guard(MustBeAlive);
        router
            .action("player.interact", gameplay::interact)
            .guard(MustBeAlive);
        router.action("chat.send", |ctx, message: String| {
            let message = message.trim();
            if message.is_empty() || message.len() > 512 {
                return Err(ActionError("chat requires 1 to 512 bytes".into()));
            }
            ctx.game.chat.push((ctx.player, message.into()));
            Ok(())
        });
        Self {
            rate: TickRate::new(20).unwrap(),
            setups: vec![],
            plugins: vec![],
            router,
            join: vec![],
            leave: vec![],
            encoders: Default::default(),
            store: Box::new(MemoryPlayerStore::default()),
            save_interval: NonZeroU64::new(100).unwrap(),
            seed: 0,
        }
    }
}
impl GameServer {
    /// Creates a 20 Hz server with movement, interaction and chat routes.
    pub fn new() -> Self {
        Self::default()
    }
    /// Changes the fixed update frequency.
    pub fn tick_rate(mut self, rate: TickRate) -> Self {
        self.rate = rate;
        self
    }
    /// Seeds the deterministic gameplay stream.
    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }
    /// Registers world construction code, executed before the Boot event.
    pub fn setup(mut self, setup: impl FnOnce(&mut Game) + Send + 'static) -> Self {
        self.setups.push(Box::new(setup));
        self
    }
    /// Installs a runtime scheduler plugin after the standard gameplay systems.
    pub fn plugin(mut self, plugin: impl Plugin<Game> + Send + 'static) -> Self {
        self.plugins
            .push(Box::new(move |builder| builder.add_plugin(plugin)));
        self
    }
    /// Configures application routes alongside the built-in routes.
    pub fn router(mut self, configure: impl FnOnce(&mut GameRouter)) -> Self {
        configure(&mut self.router);
        self
    }
    /// Replicates a component of positioned entities under its stable wire name.
    pub fn replicate<T: Replicate>(mut self) -> Self {
        assert!(
            !self.encoders.contains_key(T::NAME),
            "duplicate replicated component name: {}",
            T::NAME
        );
        self.encoders.insert(T::NAME, |world, entity| {
            world
                .get::<T>(entity)
                .map(|value| Codec::default().encode(value).map(|bytes| bytes.to_vec()))
                .transpose()
        });
        self
    }
    /// Adds a hook that runs after a player's character is loaded.
    pub fn on_join(
        mut self,
        hook: impl FnMut(&mut Game, PlayerId, Entity) + Send + 'static,
    ) -> Self {
        self.join.push(Box::new(hook));
        self
    }
    /// Adds a hook that runs before the final character save.
    pub fn on_leave(
        mut self,
        hook: impl FnMut(&mut Game, PlayerId, Entity) + Send + 'static,
    ) -> Self {
        self.leave.push(Box::new(hook));
        self
    }
    /// Selects the character repository.
    pub fn player_store(mut self, store: impl PlayerStore) -> Self {
        self.store = Box::new(store);
        self
    }
    /// Sets the periodic checkpoint interval in ticks.
    pub fn save_every(mut self, ticks: NonZeroU64) -> Self {
        self.save_interval = ticks;
        self
    }

    pub(crate) fn build(self) -> Simulation {
        let mut game = Game {
            world: World::new(),
            items: ItemRegistry::default(),
            time: GameTime::default(),
            rng: DetRng::new(self.seed),
            players: HashMap::new(),
            chat: vec![],
            move_speed: 4.0,
            reach: 2.0,
        };
        for setup in self.setups {
            setup(&mut game);
        }
        let mut builder = Builder::new();
        builder
            .scheduler()
            .add_system(Stage::Update, "movement", gameplay::movement);
        builder
            .scheduler()
            .add_system(Stage::PostUpdate, "npc.respawn", gameplay::respawn);
        for plugin in self.plugins {
            plugin(&mut builder);
        }
        let mut scheduler = builder.build();
        scheduler.run(Lifecycle::Boot, &mut game);
        Simulation {
            game,
            scheduler,
            router: self.router,
            join: self.join,
            leave: self.leave,
            store: self.store,
            save_interval: self.save_interval,
            encoders: self.encoders,
        }
    }
}

pub(crate) struct Simulation {
    pub game: Game,
    scheduler: Scheduler<Game>,
    router: GameRouter,
    join: Vec<Hook>,
    leave: Vec<Hook>,
    store: Box<dyn PlayerStore>,
    save_interval: NonZeroU64,
    pub encoders: std::collections::BTreeMap<&'static str, Encoder>,
}

// Keep leave hooks single-shot if a failed final checkpoint is retried at shutdown.
struct Leaving;

impl Simulation {
    pub fn join(&mut self, player: PlayerId) -> Result<Entity, StoreError> {
        if self.game.players.contains_key(&player) {
            return Err("player already joined".into());
        }
        let (position, bag, skills) = if let Some(character) = self.store.load(player)? {
            if !character.position.0.iter().all(|v| v.is_finite()) {
                return Err("invalid saved position".into());
            }
            let mut bag = realm_gameplay::Inventory::new(character.inventory.capacity);
            for (item, quantity) in character.inventory.stacks {
                bag.add(ItemId(item), quantity, &self.game.items)?;
            }
            (character.position, bag, Skills(character.skills))
        } else {
            (
                Position::default(),
                realm_gameplay::Inventory::new(28),
                Skills::default(),
            )
        };
        let entity = self
            .game
            .world
            .spawn()
            .with(player)
            .with(position)
            .with(Inventory(bag))
            .with(skills)
            .with(Health(realm_gameplay::Health::new(10)))
            .with(CombatStats {
                attack: 4,
                defence: 1,
                max_hit: 3,
            })
            .id();
        self.game.players.insert(player, entity);
        for hook in &mut self.join {
            hook(&mut self.game, player, entity);
        }
        Ok(entity)
    }
    pub fn dispatch(&mut self, player: PlayerId, name: &str, bytes: &[u8]) -> ActionResult {
        let entity = self
            .game
            .player_entity(player)
            .ok_or_else(|| ActionError("unknown player".into()))?;
        self.router.dispatch(
            &mut ActionContext {
                action: name,
                game: &mut self.game,
                player,
                entity,
            },
            bytes,
        )
    }
    fn save(&self, player: PlayerId, entity: Entity) -> Result<(), StoreError> {
        let world = &self.game.world;
        let position = *world
            .get::<Position>(entity)
            .ok_or("missing player position")?;
        let skills = world
            .get::<Skills>(entity)
            .ok_or("missing player skills")?
            .0
            .clone();
        let slots = world
            .get::<Inventory>(entity)
            .ok_or("missing player inventory")?
            .0
            .slots();
        let inventory = SavedInventory {
            capacity: slots.len(),
            stacks: slots
                .iter()
                .flatten()
                .map(|s| (s.item.0, s.quantity))
                .collect(),
        };
        self.store.save(
            player,
            &Character {
                position,
                skills,
                inventory,
            },
        )
    }
    pub fn leave(&mut self, player: PlayerId) -> Result<(), StoreError> {
        if let Some(entity) = self.game.player_entity(player) {
            if self.game.world.get::<Leaving>(entity).is_none() {
                self.game.world.insert(entity, Leaving);
                for hook in &mut self.leave {
                    hook(&mut self.game, player, entity);
                }
            }
            self.save(player, entity)?;
            self.game.players.remove(&player);
            self.game.world.despawn(entity);
        }
        Ok(())
    }
    pub fn tick(&mut self, time: GameTime) -> Result<(), StoreError> {
        self.game.time = time;
        self.game.world.increment_change_tick();
        self.scheduler.run(Lifecycle::Tick, &mut self.game);
        if time.tick.0.is_multiple_of(self.save_interval.get()) {
            for (&player, &entity) in &self.game.players {
                self.save(player, entity)?;
            }
        }
        Ok(())
    }
    pub fn shutdown(&mut self) -> Result<(), StoreError> {
        let mut result = Ok(());
        for player in self.game.players.keys().copied().collect::<Vec<_>>() {
            if let Err(err) = self.leave(player) {
                result = Err(err);
            }
        }
        self.scheduler.run(Lifecycle::Shutdown, &mut self.game);
        result
    }
}
