//! Headless gameplay and router feature tests.
#![cfg(feature = "testing")]
use realm::prelude::*;
use realm::{
    MemoryPlayerStore,
    rules::{Damage, xp_for_level},
};
use std::time::Duration;

struct Woodcutting;
impl Skill for Woodcutting {
    const NAME: &'static str = "woodcutting";
}
struct IronAxe;
impl Item for IronAxe {
    fn definition() -> ItemDefinition {
        ItemDefinition::new("Iron Axe")
    }
}
struct OakLogs;
impl Item for OakLogs {
    fn definition() -> ItemDefinition {
        ItemDefinition::new("Oak Logs").stackable(true)
    }
}
struct Oak;
impl Spawn for Oak {
    fn spawn(game: &mut Game) -> Entity {
        let item = game.items.register::<OakLogs>().unwrap();
        let definition = ResourceNodeDefinition::new::<Woodcutting>(
            15,
            ItemStack { item, quantity: 1 },
            40,
            100,
            Duration::from_secs(1),
        )
        .unwrap();
        game.world
            .spawn()
            .with(Position([8.0, 0.0]))
            .with(ResourceNode::new::<Woodcutting>(definition).unwrap())
            .id()
    }
}
#[test]
fn woodcutting_awards_logs_and_xp_and_respawns_on_simulation_time() {
    let mut game = TestGame::new();
    let player = game
        .player()
        .skill::<Woodcutting>(15)
        .give::<IronAxe>(1)
        .spawn();
    let oak = game.spawn::<Oak>();
    assert!(player.interact(oak).is_err());
    player.move_near(oak);
    player.interact(oak).unwrap();
    player.assert_has_item::<OakLogs>(1);
    assert!(player.interact(oak).is_err());
    game.advance_ticks(20);
    player.interact(oak).unwrap();
    player.assert_has_item::<OakLogs>(2);
    game.with_game(|g| {
        assert_eq!(
            g.world
                .get::<Skills>(player.entity())
                .unwrap()
                .xp::<Woodcutting>(),
            xp_for_level(15) + 80
        )
    });
}

#[test]
fn failed_gathering_checks_preserve_the_tree_inventory_and_xp() {
    let mut game = TestGame::new();
    let oak = game.spawn::<Oak>();
    let novice = game.player().spawn();
    novice.move_near(oak);
    assert!(novice.interact(oak).unwrap_err().0.contains("skill"));
    let full = game
        .player()
        .skill::<Woodcutting>(15)
        .give::<IronAxe>(28)
        .spawn();
    full.move_near(oak);
    assert!(full.interact(oak).unwrap_err().0.contains("space"));
    game.with_game(|g| {
        assert!(
            g.world
                .get::<ResourceNode>(oak)
                .unwrap()
                .instance()
                .is_available(g.time.elapsed)
        );
        assert_eq!(
            g.world
                .get::<Skills>(full.entity())
                .unwrap()
                .xp::<Woodcutting>(),
            xp_for_level(15)
        );
    });
}

#[test]
fn typed_routes_reject_bad_payloads_unknown_actions_and_failed_guards() {
    fn rename(ctx: &mut ActionContext<'_>, name: String) -> ActionResult {
        ctx.game.world.insert(ctx.entity, name);
        Ok(())
    }
    let mut game = TestGame::with_server(GameServer::new().router(|game| {
        game.action("player.name", rename).guard(MustBeAlive);
    }));
    let player = game.player().spawn();
    player.action("player.name", "Rowan").unwrap();
    assert!(
        player
            .action("player.name", ())
            .unwrap_err()
            .0
            .contains("payload")
    );
    assert!(
        player
            .action("missing", ())
            .unwrap_err()
            .0
            .contains("unknown")
    );
    assert!(
        player
            .action("player.move", Position([f32::NAN, 0.]))
            .unwrap_err()
            .0
            .contains("finite")
    );
    game.with_game(|g| {
        assert_eq!(g.world.get::<String>(player.entity()).unwrap(), "Rowan");
        g.world
            .get_mut::<Health>(player.entity())
            .unwrap()
            .0
            .take_damage(Damage(20));
    });
    assert!(
        player
            .action("player.name", "Other")
            .unwrap_err()
            .0
            .contains("alive")
    );
}

#[test]
fn route_cooldowns_use_the_simulation_clock_and_are_private_to_each_player() {
    let mut game = TestGame::with_server(GameServer::new().router(|router| {
        router
            .action("wave", |_, (): ()| Ok(()))
            .guard(Cooldown(3.try_into().unwrap()));
    }));
    let first = game.player().spawn();
    let second = game.player().spawn();
    first.action("wave", ()).unwrap();
    second.action("wave", ()).unwrap();
    game.advance_ticks(2);
    assert!(first.action("wave", ()).unwrap_err().0.contains("cooldown"));
    game.advance_ticks(1);
    first.action("wave", ()).unwrap();
}

#[test]
fn character_checkpoints_and_final_leave_survive_a_fresh_game() {
    let store = MemoryPlayerStore::default();
    let server = || {
        GameServer::new()
            .setup(|g| {
                g.items.register::<IronAxe>().unwrap();
            })
            .save_every(2.try_into().unwrap())
            .player_store(store.clone())
    };
    let mut game = TestGame::with_server(server());
    let player = game
        .player()
        .skill::<Woodcutting>(15)
        .give::<IronAxe>(1)
        .spawn();
    player.action("player.move", Position([1., 0.])).unwrap();
    game.advance_ticks(1);
    assert!(store.load(player.id()).unwrap().is_none());
    game.advance_ticks(1);
    assert_eq!(
        store.load(player.id()).unwrap().unwrap().position,
        Position([0.4, 0.])
    );
    game.advance_ticks(3);
    game.disconnect(player.id()).unwrap();
    assert_eq!(
        store.load(player.id()).unwrap().unwrap().position,
        Position([1., 0.])
    );
    drop(game);
    let game = TestGame::with_server(server());
    let restored = game.reconnect(player.id()).unwrap();
    restored.assert_has_item::<IronAxe>(1);
    game.with_game(|g| {
        assert_eq!(
            g.world.get::<Position>(restored.entity()),
            Some(&Position([1., 0.]))
        );
        assert_eq!(
            g.world
                .get::<Skills>(restored.entity())
                .unwrap()
                .level::<Woodcutting>(),
            15
        );
    });
}

#[test]
fn melee_requires_a_live_target_and_respawns_at_home() {
    let mut game = TestGame::new();
    let player = game.player().spawn();
    let npc = game.with_game(|g| {
        let e = Npc::spawn(
            &mut g.world,
            Position([9., 0.]),
            NpcDefinition::new("Sprite")
                .health(1)
                .level(0)
                .respawn_after(2u64.ticks(TickRate::new(20).unwrap())),
        );
        g.world
            .get_mut::<realm::rules::CombatStats>(e)
            .unwrap()
            .defence = 0;
        e
    });
    assert!(player.interact(npc).is_err());
    player.move_near(npc);
    player.interact(npc).unwrap();
    game.advance_ticks(1);
    assert!(player.interact(npc).is_err());
    game.advance_ticks(1);
    player.interact(npc).unwrap();
}

#[test]
fn scheduler_plugins_receive_lifecycle_and_fixed_ticks() {
    struct Counter;
    impl Plugin<Game> for Counter {
        fn build(&self, b: &mut realm::runtime::Builder<Game>) {
            b.scheduler().on(realm::runtime::Lifecycle::Boot, |g| {
                g.world.insert_resource(0u64);
            });
            b.scheduler().add_system(Stage::Update, "count", |g| {
                *g.world.resource_mut::<u64>().unwrap() += 1
            });
        }
    }
    let game = TestGame::with_server(GameServer::new().plugin(Counter));
    game.advance_ticks(9);
    game.with_game(|g| assert_eq!(g.world.resource::<u64>(), Some(&9)));
}

#[test]
fn a_failed_leave_checkpoint_keeps_the_character_and_retries_without_repeating_hooks() {
    use realm::{Character, StoreError};
    use std::sync::atomic::{AtomicBool, Ordering};

    struct FailOnce {
        fail: AtomicBool,
        saved: MemoryPlayerStore,
    }
    impl PlayerStore for FailOnce {
        fn load(&self, player: PlayerId) -> Result<Option<Character>, StoreError> {
            self.saved.load(player)
        }
        fn save(&self, player: PlayerId, character: &Character) -> Result<(), StoreError> {
            if self.fail.swap(false, Ordering::Relaxed) {
                return Err("transient write failure".into());
            }
            self.saved.save(player, character)
        }
    }
    let saved = MemoryPlayerStore::default();
    let mut game = TestGame::with_server(
        GameServer::new()
            .player_store(FailOnce {
                fail: AtomicBool::new(true),
                saved: saved.clone(),
            })
            .on_leave(|g, _, e| g.world.get_mut::<Position>(e).unwrap().0[0] += 1.0),
    );
    let player = game.player().spawn();
    assert!(game.disconnect(player.id()).is_err());
    game.with_game(|g| assert!(g.world.is_alive(player.entity())));
    game.disconnect(player.id()).unwrap();
    assert_eq!(
        saved.load(player.id()).unwrap().unwrap().position,
        Position([1.0, 0.0])
    );
}
