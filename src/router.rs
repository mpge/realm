use crate::{Game, Health};
use realm_ecs::Entity;
use realm_network::{Codec, PlayerId};
use serde::de::DeserializeOwned;
use std::{collections::HashMap, num::NonZeroU64};

/// A rejected action. Its message is visible to the requesting player.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ActionError(
    /// Player-facing reason for rejecting the action.
    pub String,
);

/// Outcome of an action handler or guard.
pub type ActionResult = Result<(), ActionError>;

/// Authoritative state and authenticated sender for this dispatch.
pub struct ActionContext<'a> {
    /// Registered action being dispatched.
    pub action: &'a str,
    /// Simulation that owns this action.
    pub game: &'a mut Game,
    /// Player identity established by the transport or test harness.
    pub player: PlayerId,
    /// Player's current ECS entity.
    pub entity: Entity,
}

/// Middleware evaluated before an action's payload is dispatched.
pub trait ActionGuard: Send + 'static {
    /// Accepts the request or supplies a player-facing rejection.
    fn check(&self, ctx: &mut ActionContext<'_>) -> ActionResult;
}

impl<F: Fn(&mut ActionContext<'_>) -> ActionResult + Send + 'static> ActionGuard for F {
    fn check(&self, ctx: &mut ActionContext<'_>) -> ActionResult {
        self(ctx)
    }
}

/// Rejects senders without positive hit points.
pub struct MustBeAlive;
impl ActionGuard for MustBeAlive {
    fn check(&self, ctx: &mut ActionContext<'_>) -> ActionResult {
        if ctx
            .game
            .world
            .get::<Health>(ctx.entity)
            .is_some_and(|h| h.0.is_alive())
        {
            Ok(())
        } else {
            Err(ActionError("player is not alive".into()))
        }
    }
}

/// Requires this many simulation ticks between attempts by one character on one route.
pub struct Cooldown(
    /// Minimum interval between attempts, in ticks.
    pub NonZeroU64,
);

#[derive(Default)]
struct LastAttempt(HashMap<String, u64>);

impl ActionGuard for Cooldown {
    fn check(&self, ctx: &mut ActionContext<'_>) -> ActionResult {
        let world = &mut ctx.game.world;
        if world.get::<LastAttempt>(ctx.entity).is_none() {
            world.insert(ctx.entity, LastAttempt::default());
        }
        let attempts = world
            .get_mut::<LastAttempt>(ctx.entity)
            .ok_or_else(|| ActionError("player has left".into()))?;
        let tick = ctx.game.time.tick.0;
        if attempts
            .0
            .get(ctx.action)
            .is_some_and(|last| tick.saturating_sub(*last) < self.0.get())
        {
            return Err(ActionError("action is on cooldown".into()));
        }
        attempts.0.insert(ctx.action.into(), tick);
        Ok(())
    }
}

type Handler = Box<dyn Fn(&mut ActionContext<'_>, &[u8]) -> ActionResult + Send>;
/// One registered action and its ordered guard chain.
pub struct ActionRoute {
    handler: Handler,
    guards: Vec<Box<dyn ActionGuard>>,
}
impl ActionRoute {
    /// Appends a guard to this action.
    pub fn guard(&mut self, guard: impl ActionGuard) -> &mut Self {
        self.guards.push(Box::new(guard));
        self
    }
}

/// Named, typed action handlers. The last registration of a name replaces its route.
#[derive(Default)]
pub struct GameRouter {
    routes: HashMap<String, ActionRoute>,
}

impl GameRouter {
    /// Creates an empty router.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a handler and returns its route for guard configuration.
    pub fn action<P: DeserializeOwned, F>(&mut self, name: &str, handler: F) -> &mut ActionRoute
    where
        F: Fn(&mut ActionContext<'_>, P) -> ActionResult + Send + 'static,
    {
        let route = ActionRoute {
            guards: vec![],
            handler: Box::new(move |ctx, bytes| {
                let payload = Codec::default()
                    .decode(bytes)
                    .map_err(|_| ActionError("invalid action payload".into()))?;
                handler(ctx, payload)
            }),
        };
        self.routes
            .entry(name.into())
            .insert_entry(route)
            .into_mut()
    }

    /// Checks the route's guards and decodes exactly one postcard payload.
    pub fn dispatch(&self, ctx: &mut ActionContext<'_>, bytes: &[u8]) -> ActionResult {
        let route = self
            .routes
            .get(ctx.action)
            .ok_or_else(|| ActionError("unknown action".into()))?;
        for guard in &route.guards {
            guard.check(ctx)?;
        }
        (route.handler)(ctx, bytes)
    }
}
