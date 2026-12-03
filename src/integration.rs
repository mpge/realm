//! Laravel Rust service provider, token exchange, database repository and console command.
use crate::{Character, GameServer, PlayerStore, Position, StoreError};
use laravel::{
    auth::{Auth, Authenticatable},
    config::{Config, Env, Section},
    console::{Console, command},
    container::{Inject, Registrar},
    crypt::Encrypter,
    db::{self, AnyConnection},
    foundation::ServiceProvider,
    hash::Password,
    http::{Json, middleware::PreventRequestForgery},
    time::Timestamp,
};
use realm_network::{AuthenticationError, Authenticator, PlayerId, async_trait};
use realm_runtime::TickRate;
use serde::{Deserialize, Serialize};
use std::{
    marker::PhantomData,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::runtime::Handle;

/// Game listener settings discovered when the provider is registered.
#[derive(Clone, Debug, Section)]
pub struct Realm {
    /// Listener interface or hostname.
    #[env("REALM_HOST", default = "127.0.0.1")]
    pub host: String,
    /// Binary WebSocket listener port.
    #[env("REALM_PORT", default = 7777)]
    pub port: u16,
    /// Authoritative updates per second.
    #[env("REALM_TICK_RATE", default = 20)]
    pub tick_rate: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "purpose")]
enum Claims {
    #[serde(rename = "realm-game-login-v1")]
    Game { user: i64, expires: u64 },
}

/// Verifies game credentials with the application's configured cipher and keys.
#[derive(Clone)]
pub struct TokenAuthenticator(Encrypter);
impl TokenAuthenticator {
    /// Creates an authenticator from Laravel's configured encrypter.
    pub fn new(encrypter: Encrypter) -> Self {
        Self(encrypter)
    }
    fn issue(&self, user: u64) -> laravel::Result<String> {
        let user = i64::try_from(user).map_err(internal)?;
        let expires = unix_seconds()?
            .checked_add(300)
            .ok_or_else(|| laravel::abort(500))?;
        self.0
            .encrypt(Claims::Game { user, expires })
            .map_err(internal)
    }
}
fn unix_seconds() -> laravel::Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(internal)?
        .as_secs())
}
fn internal(error: impl std::fmt::Display) -> laravel::Error {
    laravel::abort_with(500, error.to_string())
}
#[async_trait]
impl Authenticator for TokenAuthenticator {
    async fn authenticate(&self, token: &str) -> Result<PlayerId, AuthenticationError> {
        let Claims::Game { user, expires } =
            self.0.decrypt(token).map_err(|_| AuthenticationError)?;
        let id = u64::try_from(user).map_err(|_| AuthenticationError)?;
        (unix_seconds().map_err(|_| AuthenticationError)? < expires)
            .then_some(PlayerId(id))
            .ok_or(AuthenticationError)
    }
}

/// JSON credentials posted to the token endpoint.
#[laravel::input]
pub struct Login {
    /// Login identifier understood by the application's user provider.
    pub email: String,
    /// Plaintext password submitted over the protected HTTP connection.
    pub password: Password,
}
/// JSON response containing a five-minute WebSocket handshake credential.
#[derive(Serialize, Deserialize)]
pub struct Token {
    /// Encrypted, purpose-bound game token.
    pub token: String,
}
/// Validates credentials through the application's session guard and issues a game token.
pub async fn token<U: Authenticatable>(
    auth: Auth<U>,
    keys: Inject<TokenAuthenticator>,
    Json(login): Json<Login>,
) -> laravel::Result<Json<Token>>
where
    U::Id: TryInto<u64>,
{
    let user = auth
        .validate(&login.email, &login.password)
        .await?
        .ok_or_else(|| laravel::abort(401))?;
    let id = user
        .auth_id()
        .try_into()
        .map_err(|_| laravel::abort_with(500, "user ID outside player ID range"))?;
    Ok(Json(Token {
        token: keys.issue(id)?,
    }))
}

#[derive(Clone)]
struct Factory(Arc<dyn Fn() -> GameServer + Send + Sync>);

/// Registers Realm for the application's own authenticated user type and game factory.
pub struct RealmServiceProvider<U> {
    factory: Factory,
    user: PhantomData<fn() -> U>,
}
impl<U> RealmServiceProvider<U> {
    /// The factory configures entities, plugins, routes and join hooks for `game:serve`.
    pub fn new(factory: impl Fn() -> GameServer + Send + Sync + 'static) -> Self {
        Self {
            factory: Factory(Arc::new(factory)),
            user: PhantomData,
        }
    }
}
impl<U: Authenticatable> ServiceProvider for RealmServiceProvider<U>
where
    U::Id: TryInto<u64>,
{
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }
    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
        app.instance(self.factory.clone());
        app.singleton(async |app| {
            Ok(TokenAuthenticator::new(
                Encrypter::from_config(&app.config().app).map_err(internal)?,
            ))
        });
        app.routing().web(|r| {
            // This JSON exchange always verifies a password, even with a logged-in session.
            r.post("/realm/token", token::<U>)
                .without_middleware::<PreventRequestForgery>();
        });
        app.migrations().add(db::migrations!("database/migrations"));
    }
}

/// Runs the game's binary WebSocket listener until the console requests shutdown.
#[command("game:serve", long_running)]
async fn serve(
    console: &mut Console,
    factory: Inject<Factory>,
    keys: Inject<TokenAuthenticator>,
) -> laravel::Result<()> {
    let shutdown = console.trap_shutdown()?;
    let config = laravel::config();
    let settings = config.section::<Realm>();
    let rate = TickRate::new(settings.tick_rate)
        .ok_or_else(|| laravel::abort_with(500, "invalid REALM_TICK_RATE"))?;
    let store = DatabasePlayerStore::new(db::default_connection()?, Handle::current());
    let mut server = (factory.0)()
        .tick_rate(rate)
        .player_store(store)
        .listen((settings.host.as_str(), settings.port), (*keys).clone())
        .await
        .map_err(internal)?;
    console.info(format!("Game listening on {}", server.local_addr()));
    tokio::select! {
        result = server.wait() => result.map_err(internal),
        () = shutdown.wait() => { server.request_stop(); server.wait().await.map_err(internal) }
    }
}

/// Character repository on a Laravel database connection.
pub struct DatabasePlayerStore {
    connection: AnyConnection,
    runtime: Handle,
}
impl DatabasePlayerStore {
    /// Captures the app connection and its running Tokio executor for use on the simulation thread.
    pub fn new(connection: AnyConnection, runtime: Handle) -> Self {
        Self {
            connection,
            runtime,
        }
    }
    /// Loads one character through the asynchronous query builder.
    pub async fn read(&self, player: PlayerId) -> Result<Option<Character>, StoreError> {
        #[derive(db::FromRow)]
        struct Row {
            x: f64,
            y: f64,
            skills: serde_json::Value,
            inventory: serde_json::Value,
        }
        let row = self
            .connection
            .table("realm_characters")
            .use_write_connection()
            .filter(db::col("user_id").eq(i64::try_from(player.0)?))
            .first::<Row>()
            .await?;
        row.map(|row| {
            Ok(Character {
                position: Position([row.x as f32, row.y as f32]),
                skills: serde_json::from_value(row.skills)?,
                inventory: serde_json::from_value(row.inventory)?,
            })
        })
        .transpose()
    }
    /// Atomically upserts the character in a single database statement.
    pub async fn write(&self, player: PlayerId, character: &Character) -> Result<(), StoreError> {
        let [x, y] = character.position.0;
        let row = db::values! {
            user_id: i64::try_from(player.0)?,
            x: f64::from(x),
            y: f64::from(y),
            skills: db::Value::json(&character.skills),
            inventory: db::Value::json(&character.inventory),
            updated_at: Timestamp::now(),
        };
        self.connection
            .table("realm_characters")
            .upsert(
                [row],
                ["user_id"],
                ["x", "y", "skills", "inventory", "updated_at"],
            )
            .await?;
        Ok(())
    }
}
impl PlayerStore for DatabasePlayerStore {
    fn load(&self, player: PlayerId) -> Result<Option<Character>, StoreError> {
        self.runtime.block_on(self.read(player))
    }
    fn save(&self, player: PlayerId, character: &Character) -> Result<(), StoreError> {
        self.runtime.block_on(self.write(player, character))
    }
}
