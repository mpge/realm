# Realm

<h3 align="center">A Rust game engine for building and testing multiplayer worlds with Laravel Rust.</h3>

<p align="center">
  <a href="#quick-start"><b>Quick start</b></a> &nbsp;·&nbsp;
  <a href="docs/adr/0003-package-boundaries.md"><b>Architecture</b></a> &nbsp;·&nbsp;
  <a href="https://github.com/mpge/realm-examples"><b>Play Clearing</b></a> &nbsp;·&nbsp;
  <a href="#packages"><b>Packages</b></a>
</p>

<p align="center">
  <img src="docs/clearing.png" alt="Clearing’s starting meadow, with ribbonwillows to the west, amber seams to the east and a player on the path." width="850">
</p>

## What is Realm?

Realm is a Rust game engine that brings fixed-tick multiplayer simulation, typed actions, character persistence, and headless feature tests to Laravel Rust applications. In Clearing, clicking a willow sends an action to the server. The server checks reach and skill, awards a log and replicates the pack count back to the HUD. [Clearing source and play guide](https://github.com/mpge/realm-examples)

<table>
<tr>
<td width="63%" valign="middle">

### Route a player action

Register a name and a typed handler on `GameRouter`. Actions run against the server’s world, with guards for requirements such as a living player or a per-player cooldown. [Action router](src/router.rs)

</td>
<td width="37%" align="center">

<code>client action → guard</code><br>
<code>typed handler → ECS world</code>

</td>
</tr>
<tr>
<td width="37%" align="center">

<code>POST /realm/token</code><br>
<code>↓ encrypted token</code><br>
<code>game:serve ↔ client</code>

</td>
<td width="63%" valign="middle">

### Sign in, then join the simulation

`RealmServiceProvider` adds the token route, the game command and the character store integration. The Laravel Rust app authenticates the player over HTTP. A separate WebSocket connection carries game messages. [Server integration](docs/adr/0002-laravel-rust-integration.md)

</td>
</tr>
<tr>
<td width="63%" valign="middle">

### Test a fixed number of ticks

`TestGame` runs the same actions and systems with an in-memory player store. Use its two-client localhost fixture when a test needs to observe what another player actually receives. [Multiplayer tests](tests/network.rs)

</td>
<td width="37%" align="center">

<code>spawn → move → step</code><br>
<code>inspect world or client replica</code>

</td>
</tr>
</table>

### Move a player in a headless test

Enable the `testing` feature to use this example. Five ticks at the default 20 Hz move the player one world unit toward the target. [Runnable crate doctest](src/testing.rs)

```rust
use realm::prelude::*;

let mut game = TestGame::new();
let player = game.player().spawn();
player.action("player.move", Position([1.0, 0.0])).unwrap();
game.advance_ticks(5);
game.with_game(|game| {
    assert_eq!(game.world.get::<Position>(player.entity()), Some(&Position([1.0, 0.0])));
});
```

## Features

<table>
<tr>
<td width="33%" valign="top">

**Simulation**

- Fixed ticks and staged plugins
- World setup, join and leave hooks

</td>
<td width="33%" valign="top">

**Actions**

- Serde payloads and route guards
- Movement, interaction and chat

</td>
<td width="33%" valign="top">

**Gameplay**

- Inventory, skills and gathering
- Melee and NPC respawn

</td>
</tr>
<tr>
<td width="33%" valign="top">

**Replication**

- Named components on positioned entities
- Interest-filtered snapshots and interpolated positions

</td>
<td width="33%" valign="top">

**Server integration**

- Encrypted expiring login tokens
- Position, inventory and XP checkpoints

</td>
<td width="33%" valign="top">

**Clients and tests**

- Native 2D views and input
- Manual ticks or two real socket clients

</td>
</tr>
</table>

## Built with

<img src="https://img.shields.io/badge/Rust-294B46?style=for-the-badge&amp;logo=rust&amp;logoColor=white" alt="Rust">

Realm combines the five standalone libraries below. Laravel Rust supplies the application, authentication and database services for the default `server` feature.

## Quick start

With Rust 1.99 or newer and Cargo, create a game and run its generated tests.

```sh
cargo install --git https://github.com/mpge/realm-installer
realm new mossbank
cd mossbank
realm test
```

To play, follow `mossbank/README.md` to migrate the database, create an account and start the two listeners. The [installer guide](https://github.com/mpge/realm-installer) walks through client sign-in.

## Choose a Cargo feature

The Cargo package is `realm-engine`. Import it as `realm` in Rust.

| Feature | What it enables |
| --- | --- |
| `server` (default) | Authoritative simulation, Laravel Rust service provider, token route and database player store. |
| `client` | Native renderer, `ClientApp` and the game connection. Set `default-features = false` for a client-only build. |
| `testing` | `TestGame`, in-memory checkpoints and the localhost network fixture. Can run with the defaults disabled. |

## Packages

| Repository | Use it for |
| --- | --- |
| [realm-runtime](https://github.com/mpge/realm-runtime) | Fixed clock, scheduler and plugins |
| [realm-ecs](https://github.com/mpge/realm-ecs) | Entities, sparse-set queries and change detection |
| [realm-network](https://github.com/mpge/realm-network) | Standalone multiplayer for any game loop or engine |
| [realm-render](https://github.com/mpge/realm-render) | Windowing, 2D drawing, input and PNG output |
| [realm-gameplay](https://github.com/mpge/realm-gameplay) | Inventory, skills, combat and trading |
| [realm-installer](https://github.com/mpge/realm-installer) | The `realm` CLI and project templates |
| [realm-examples](https://github.com/mpge/realm-examples) | Clearing, a playable multiplayer meadow |

## Learn more

| Topic | Reference |
| --- | --- |
| Design decisions | [Library choices](docs/adr/0001-library-choices.md) · [Laravel Rust integration](docs/adr/0002-laravel-rust-integration.md) · [Package boundaries](docs/adr/0003-package-boundaries.md) |
| Working examples | [Headless gameplay](tests/game.rs) · [Token and persistence tests](tests/laravel.rs) · [Client callbacks](src/client.rs) |

## License

[MIT License](LICENSE), copyright © 2026 Matthew Gros.

Realm is an independent project and is not affiliated with or endorsed by Laravel Holdings Inc.
