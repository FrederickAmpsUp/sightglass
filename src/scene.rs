// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use rapier2d::prelude::*;

pub struct Scene {
    pub ecs_world: hecs::World,
    pub physics_world: PhysicsWorld,

    pub entity_builder: hecs::EntityBuilder,
}
