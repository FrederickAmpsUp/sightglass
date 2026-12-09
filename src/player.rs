// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use rapier2d::prelude::*;

pub struct Player {
    pub inhabited_body: Option<RigidBodyHandle>
}

impl Player {
    const MOVEMENT_FORCE: f32 = 100000.0;
    
    pub fn do_move(&self, physics_world: &mut PhysicsWorld, input: Vec2) -> anyhow::Result<()>{
        if let Some(body_handle) = self.inhabited_body 
            && let Some(body) = physics_world.bodies.get_mut(body_handle) {
            let force_vec = Self::MOVEMENT_FORCE * input;
            body.add_force(force_vec, true);
        }

        Ok(())
    }
}
