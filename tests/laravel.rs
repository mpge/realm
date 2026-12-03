//! Integration tests against Laravel Rust's application, guard, console and SQLite connection.
#![cfg(feature = "server")]
use laravel::{
    auth::{Authenticatable, RememberToken},
    config::database::ConnectionConfig,
    db,
    hash::PasswordHash,
    model::{self, create, model},
    testing::prelude::*,
    time::Timestamp,
};
use realm::{
    Character, GameServer, Position, RealmServiceProvider, SavedInventory,
    integration::{DatabasePlayerStore, Realm, TokenAuthenticator},
    network::{Authenticator, PlayerId},
};
use serde_json::json;
use tokio::runtime::Handle;

#[model]
#[derive(Authenticatable)]
struct User {
    id: i64,
    email: String,
    #[serde(skip)]
    password: PasswordHash,
    #[serde(skip)]
    remember_token: Option<RememberToken>,
    created_at: Timestamp,
    updated_at: Timestamp,
}

fn app() -> Application {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("REALM_TICK_RATE", "25"), ("BCRYPT_ROUNDS", "4")])
        .with_config(|config, _| {
            let mut connection = ConnectionConfig::new("sqlite::memory:");
            connection.max_connections = 1;
            config.database.default = "test".into();
            config.database.add_connection("test", connection);
        })
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_providers(|providers| {
            providers.add(RealmServiceProvider::<User>::new(GameServer::new));
        })
        .create()
}

#[cfg(feature = "testing")]
#[laravel::test(app = app)]
async fn simulation_thread_saves_to_the_application_database_on_shutdown(
    app: Application,
) -> laravel::Result<()> {
    app.command("migrate --force").await.assert_successful();
    let connection = db::default_connection()?;
    let store = DatabasePlayerStore::new(connection.clone(), Handle::current());
    let server = GameServer::new().player_store(store).setup(|_| {
        assert_eq!(laravel::config().section::<Realm>().tick_rate, 25);
    });
    let mut game = realm::testing::NetworkGame::start(server).await.unwrap();
    let id = game.first.player();
    let destination = Position([0.5, 0.0]);
    game.first.action("player.move", destination).unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            game.first.next_event().await.unwrap();
            if game
                .first
                .entities()
                .values()
                .any(|state| state.player == Some(id) && state.position == destination)
            {
                break;
            }
        }
    })
    .await
    .unwrap();
    game.shutdown().await.unwrap();
    let store = DatabasePlayerStore::new(connection, Handle::current());
    assert_eq!(store.read(id).await.unwrap().unwrap().position, destination);
    Ok(())
}

#[laravel::test(app = app)]
async fn a_valid_login_issues_a_token_accepted_by_the_game_authenticator(
    app: Application,
) -> laravel::Result<()> {
    db::default_connection()?
        .schema()
        .create("users", |table| {
            table.id();
            table.string("email").unique();
            table.string("password");
            table.remember_token();
            table.timestamps();
        })
        .await?;
    let user = create!(User {
        email: "rowan@example.test",
        password: "correct-password"
    })
    .await?;
    let response = app
        .post("/realm/token")
        .json(json!({"email":user.email,"password":"correct-password"}))
        .await;
    response.assert_ok();
    let token = response.json()["token"].as_str().unwrap().to_owned();
    let auth = laravel::resolve::<TokenAuthenticator>().await?;
    assert_eq!(
        auth.authenticate(&token).await.unwrap(),
        PlayerId(user.id as u64)
    );
    assert!(auth.authenticate("bad-token").await.is_err());
    for claims in [
        json!({"purpose":"realm-game-login-v1","expires":0,"user":1}),
        json!({"purpose":"other-service","expires":u64::MAX,"user":1}),
    ] {
        assert!(
            auth.authenticate(&laravel::crypt::encrypt(claims)?)
                .await
                .is_err()
        );
    }
    app.post("/realm/token")
        .json(json!({"email":user.email,"password":"wrong-password"}))
        .await
        .assert_status(401);
    Ok(())
}

#[laravel::test(app = app)]
async fn the_provider_registers_the_command_and_migration_and_upserts_characters(
    app: Application,
) -> laravel::Result<()> {
    assert_eq!(laravel::config().section::<Realm>().tick_rate, 25);
    app.command("game:serve --help").await.assert_successful();
    app.command("migrate --force").await.assert_successful();
    let store = DatabasePlayerStore::new(db::default_connection()?, Handle::current());
    let id = PlayerId(17);
    assert!(store.read(id).await.unwrap().is_none());
    let mut character = Character {
        position: Position([13.5, -4.]),
        skills: [("mining".into(), 224)].into(),
        inventory: SavedInventory {
            capacity: 28,
            stacks: vec![(u64::MAX, 5)],
        },
    };
    store.write(id, &character).await.unwrap();
    assert_eq!(store.read(id).await.unwrap().as_ref(), Some(&character));
    character.position = Position([2., 3.]);
    store.write(id, &character).await.unwrap();
    assert_eq!(store.read(id).await.unwrap(), Some(character));
    assert_eq!(db::table("realm_characters").count().await?, 1);
    Ok(())
}
