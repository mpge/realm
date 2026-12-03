//! Multiplayer integration over independently authenticated WebSockets.
#![cfg(feature = "testing")]
use realm::{prelude::*, testing::NetworkGame};
use serde::{Deserialize, Serialize};
use std::time::Duration;

async fn until(
    client: &mut GameConnection,
    mut matches: impl FnMut(&GameConnection, &ClientEvent) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let event = client.next_event().await.unwrap();
            if matches(client, &event) {
                break;
            }
        }
    })
    .await
    .expect("client did not observe the expected update");
}

#[tokio::test]
async fn two_players_see_each_other_move_and_receive_their_own_action_results() {
    let mut game = TestGame::networked().await.unwrap();
    game.first
        .action("player.move", Position([1., 0.]))
        .unwrap();
    game.second
        .action("player.move", Position([-1., 0.]))
        .unwrap();
    let moved = |client: &GameConnection, _: &ClientEvent| {
        [(PlayerId(1), 1.), (PlayerId(2), -1.)]
            .into_iter()
            .all(|(id, x)| {
                client.entities().iter().any(|(key, state)| {
                    state.player == Some(id)
                        && state.position == Position([x, 0.])
                        && client.position(*key).is_some()
                })
            })
    };
    tokio::join!(
        until(&mut game.first, moved),
        until(&mut game.second, moved)
    );
    game.first.action("unknown", ()).unwrap();
    until(
        &mut game.first,
        |_, ev| matches!(ev,ClientEvent::Error(msg) if msg.contains("unknown")),
    )
    .await;
    game.first.action("chat.send", "hello").unwrap();
    until(&mut game.second, |_, ev| {
        assert!(!matches!(ev, ClientEvent::Error(_)));
        *ev == ClientEvent::Chat(PlayerId(1), "hello".into())
    })
    .await;
    game.shutdown().await.unwrap();
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Badge(u8);
impl Replicate for Badge {
    const NAME: &'static str = "badge";
}

#[tokio::test]
async fn registered_components_replicate_add_change_and_remove() {
    let server = GameServer::new()
        .replicate::<Badge>()
        .on_join(|g, _, entity| {
            g.world.insert(entity, Badge(1));
        })
        .router(|router| {
            router.action("badge", |ctx, value: Option<u8>| {
                if let Some(n) = value {
                    ctx.game.world.insert(ctx.entity, Badge(n));
                } else {
                    ctx.game.world.remove::<Badge>(ctx.entity);
                }
                Ok(())
            });
        });
    let mut game = NetworkGame::start(server).await.unwrap();
    for value in [Some(1), Some(5), None] {
        if value != Some(1) {
            game.first.action("badge", value).unwrap();
        }
        until(&mut game.second, |client, _| {
            client.entities().values().any(|s| {
                s.player == Some(PlayerId(1)) && s.component::<Badge>().unwrap() == value.map(Badge)
            })
        })
        .await;
    }
    game.shutdown().await.unwrap();
}
