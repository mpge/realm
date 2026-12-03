use crate::{ActionContext, ActionError, ActionResult, EntityKey, Game, Position};
use realm_ecs::{Entity, World};
use realm_gameplay as gp;
use realm_runtime::{DetRng, math::DVec2};
use std::{collections::BTreeMap, ops::Range, time::Duration};

/// Destination for fixed-speed movement.
#[derive(Clone, Copy, Debug)]
pub struct MoveTarget(
    /// Desired world position.
    pub Position,
);

/// Character inventory using the standalone game's stacking rules.
#[derive(Clone, Debug)]
pub struct Inventory(
    /// Fixed-slot gameplay inventory.
    pub gp::Inventory,
);

/// Current and maximum hit points.
#[derive(Clone, Copy, Debug)]
pub struct Health(
    /// Gameplay health, including maximum hit points.
    pub gp::Health,
);

/// Persistent XP totals keyed by the game's stable skill names.
#[derive(Clone, Default, Debug)]
pub struct Skills(pub(crate) BTreeMap<String, u64>);

impl Skills {
    /// Total XP in a skill.
    pub fn xp<S: gp::Skill>(&self) -> u64 {
        self.0.get(S::NAME).copied().unwrap_or_default()
    }

    fn project<S: gp::Skill>(&self) -> gp::Skills {
        let mut skill = gp::Skills::default();
        skill.gain::<S>(self.xp::<S>());
        skill
    }

    /// Current level according to the standalone gameplay curve.
    pub fn level<S: gp::Skill>(&self) -> u8 {
        self.project::<S>().level::<S>()
    }

    /// Grants XP, returning each crossed threshold.
    pub fn gain<S: gp::Skill>(&mut self, amount: u64) -> Vec<gp::LevelUp> {
        let mut skill = self.project::<S>();
        let levels = skill.gain::<S>(amount);
        self.0.insert(S::NAME.into(), skill.xp::<S>());
        levels
    }
}

type Gather = fn(
    &mut gp::ResourceNode,
    Duration,
    &mut Skills,
    &mut Inventory,
    &gp::ItemRegistry,
    &mut DetRng,
) -> Result<(), gp::GatherError>;

/// A resource instance with its own depletion timer and typed skill adapter.
#[derive(Clone)]
pub struct ResourceNode {
    node: gp::ResourceNode,
    gather: Gather,
}

impl ResourceNode {
    /// Constructs an available instance. The definition must name skill `S`.
    pub fn new<S: gp::Skill>(definition: gp::ResourceNodeDefinition) -> Result<Self, ActionError> {
        if definition.requirement().0 != S::NAME {
            return Err(ActionError(
                "resource skill does not match its definition".into(),
            ));
        }
        Ok(Self {
            node: gp::ResourceNode::new(definition),
            gather: |node, now, skills, inventory, items, rng| {
                let mut skill = skills.project::<S>();
                gp::gather(node, now, &mut skill, &mut inventory.0, items, |range| {
                    draw(rng, range)
                })?;
                skills.0.insert(S::NAME.into(), skill.xp::<S>());
                Ok(())
            },
        })
    }
    /// Current depletion and yield rules for inspection.
    pub fn instance(&self) -> &gp::ResourceNode {
        &self.node
    }
}

/// Non-player character definition and respawn state.
pub struct Npc {
    /// Gameplay rules for this NPC.
    pub definition: gp::NpcDefinition,
    home: Position,
    defeated: Option<Duration>,
}

impl Npc {
    /// Spawns the NPC with health, combat stats and a home position.
    pub fn spawn(world: &mut World, position: Position, definition: gp::NpcDefinition) -> Entity {
        world
            .spawn()
            .with(position)
            .with(Health(gp::Health::new(definition.health)))
            .with(gp::CombatStats {
                attack: definition.attack,
                defence: definition.level,
                max_hit: definition.attack,
            })
            .with(Self {
                definition,
                home: position,
                defeated: None,
            })
            .id()
    }
}

/// A named, game-defined entity fixture or world object.
pub trait Spawn {
    /// Creates the object and returns its live ECS entity.
    fn spawn(game: &mut Game) -> Entity;
}

fn draw(rng: &mut DetRng, range: Range<u64>) -> u64 {
    let width = range.end - range.start;
    let threshold = width.wrapping_neg() % width;
    loop {
        let value = (u64::from(rng.next_u32()) << 32) | u64::from(rng.next_u32());
        if value >= threshold {
            return range.start + value % width;
        }
    }
}

pub(crate) fn move_to(ctx: &mut ActionContext<'_>, position: Position) -> ActionResult {
    if !position.0.iter().all(|v| v.is_finite()) {
        return Err(ActionError("destination must be finite".into()));
    }
    ctx.game.world.insert(ctx.entity, MoveTarget(position));
    Ok(())
}

pub(crate) fn movement(game: &mut Game) {
    let step = game.time.delta.as_secs_f64() * game.move_speed;
    let mut arrived = Vec::new();
    for (entity, (position, target)) in game.world.query::<(&mut Position, &MoveTarget)>() {
        let from = vector(*position);
        let to = vector(target.0);
        let delta = to - from;
        if delta.length() <= step {
            *position = target.0;
            arrived.push(entity);
        } else {
            position.0 = (from + delta.normalize() * step).as_vec2().to_array();
        }
    }
    for entity in arrived {
        game.world.remove::<MoveTarget>(entity);
    }
}
fn vector(position: Position) -> DVec2 {
    DVec2::from_array(position.0.map(f64::from))
}

pub(crate) fn interact(ctx: &mut ActionContext<'_>, key: EntityKey) -> ActionResult {
    let game = &mut *ctx.game;
    let origin = game
        .world
        .get::<Position>(ctx.entity)
        .copied()
        .ok_or_else(|| ActionError("missing player position".into()))?;
    let (target, _) = game
        .world
        .query::<&Position>()
        .find(|(e, _)| EntityKey::from(*e) == key)
        .filter(|(_, pos)| vector(**pos).distance(vector(origin)) <= game.reach)
        .ok_or_else(|| ActionError("target is out of reach".into()))?;
    if let Some(mut node) = game.world.get::<ResourceNode>(target).cloned() {
        let mut skills = game
            .world
            .get::<Skills>(ctx.entity)
            .cloned()
            .ok_or_else(|| ActionError("missing skills".into()))?;
        let inventory = game
            .world
            .get_mut::<Inventory>(ctx.entity)
            .ok_or_else(|| ActionError("missing inventory".into()))?;
        (node.gather)(
            &mut node.node,
            game.time.elapsed,
            &mut skills,
            inventory,
            &game.items,
            &mut game.rng,
        )
        .map_err(|e| ActionError(e.to_string()))?;
        game.world.insert(ctx.entity, skills);
        game.world.insert(target, node);
        return Ok(());
    }
    if game.world.get::<Npc>(target).is_none() {
        return Err(ActionError("target has no interaction".into()));
    }
    let attacker = game
        .world
        .get::<gp::CombatStats>(ctx.entity)
        .ok_or_else(|| ActionError("missing combat stats".into()))?;
    let defender = game
        .world
        .get::<gp::CombatStats>(target)
        .ok_or_else(|| ActionError("missing target stats".into()))?;
    if !game
        .world
        .get::<Health>(target)
        .is_some_and(|h| h.0.is_alive())
    {
        return Err(ActionError("target has been defeated".into()));
    }
    let damage = gp::resolve_attack(attacker, defender, |range| draw(&mut game.rng, range));
    let health = game.world.get_mut::<Health>(target).expect("checked above");
    health.0.take_damage(damage);
    if !health.0.is_alive() {
        game.world
            .get_mut::<Npc>(target)
            .expect("checked above")
            .defeated = Some(game.time.elapsed);
        game.world.remove::<MoveTarget>(target);
    }
    Ok(())
}

pub(crate) fn respawn(game: &mut Game) {
    for (_, (npc, health, pos)) in game.world.query::<(&mut Npc, &mut Health, &mut Position)>() {
        if let (Some(death), Some(delay)) = (npc.defeated, npc.definition.respawn_after)
            && game.time.elapsed.saturating_sub(death) >= delay
        {
            *health = Health(gp::Health::new(npc.definition.health));
            *pos = npc.home;
            npc.defeated = None;
        }
    }
}
