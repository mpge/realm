# 0001. Libraries for the first multiplayer slice

Accepted.

Realm advances the authoritative world with realm-runtime's fixed clock and realm-ecs's generational entities. A headless test can step those same systems one tick at a time. Gameplay rules use plain Rust values so the simulation and tests share inventory, skill, gathering and combat behavior.

The client uses glam for vector math, winit for the native event loop, wgpu for batched 2D drawing, and font8x8 for HUD glyphs. Tokio drives WebSocket I/O through tokio-tungstenite. Serde and postcard encode typed actions, snapshots and acknowledgements. The network codec bounds each frame and rejects trailing bytes. Library errors use thiserror.

## Not yet

Physics, audio and glTF import are deferred until a game needs them. The first slice only needs fixed-speed 2D movement and simple drawing.
