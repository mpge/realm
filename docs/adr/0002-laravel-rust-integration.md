# 0002. Run the game as a Laravel Rust console command

Accepted.

Register `RealmServiceProvider::<User>::new(game)` in the application's provider list. The `game` factory returns a configured `GameServer`. Configure Laravel's session guard for the same user type, register the game's item definitions during world setup, and run the application's `migrate` command before `game:serve`.

The provider installs `POST /realm/token`. A JSON body with `email` and `password` goes through the application's `Auth<User>::validate`, including its password hashing policy. The endpoint always requires both credentials. It issues a purpose-bound, five-minute encrypted token carrying the verified numeric user ID and expiry. The WebSocket authenticator captures Laravel's configured encrypter, including its key rotation policy. Use HTTPS for credential exchange and a TLS-terminating proxy for public WebSocket traffic.

The `game:serve` command reads `REALM_HOST`, `REALM_PORT` and `REALM_TICK_RATE`. Defaults are `127.0.0.1`, `7777` and `20`. Tokio drives the binary WebSocket listener. A dedicated blocking thread owns the ECS, clock and scheduler. Reverb's Pusher-compatible JSON events serve a different protocol and would add translation to every replicated update.

A character checkpoint is a single upsert keyed by user ID. It includes position, XP by persistent skill name, inventory capacity and occupied stacks, and an update timestamp. Loading rebuilds the inventory through the registered item definitions. Checkpoints run every 100 ticks by default, on leave, and during graceful shutdown. `GameServer::save_every` changes the interval. Database operations complete in simulation order on the captured application connection.

## Not yet

Direct TLS in the leaf WebSocket transport is deferred. The proxy supplies TLS for this slice. Inventory persistence restores quantities and capacity and compacts empty slots because the gameplay crate exposes occupied slots for reading and ordinary item additions for rebuilding.
