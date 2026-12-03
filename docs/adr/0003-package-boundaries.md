# 0003. Keep the leaf crates standalone

Accepted.

Only the flagship composes the runtime, ECS, network, rendering and gameplay crates. The network crate accepts application-defined messages, entity keys and state. It can serve a different engine or a handwritten game loop. The renderer consumes drawing commands. Gameplay rules accept explicit time, item definitions and random draws. None requires the flagship's world or Laravel application.

The flagship's default `server` feature owns the provider, HTTP route, console command and database repository. The `client` feature supplies the renderer and client loop. Build a graphical client with `default-features = false` and `features = ["client"]`. The `testing` feature can run by itself and shares production simulation, router and wire types.

Use ordinary `#[test]` functions for `TestGame::new()` and Tokio tests for the two-client localhost fixture. Both can configure the same `GameServer` as the application. An application can install runtime plugins and use `replicate::<T>()` to expose serde components by stable names. Position and player identity are included for positioned entities within 128 game units of each observer.

## Not yet

A custom game test attribute is deferred because the standard Rust and Tokio test attributes already cover both fixtures.
