// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use rapier2d::prelude::*;

pub struct Player {
    pub inhabited_object: Option<(hecs::Entity, RigidBodyHandle)>
}

impl Player {
    pub const INHABIT_LIGHT_THRESHOLD: f32 = 5.0;

    const MOVEMENT_FORCE: f32 = 100000.0;
    const MOVEMENT_TORQUE: f32 = 500000.0;
   
    pub fn new() -> Self {
        Self {
            inhabited_object: None,
        }
    }

    pub fn do_move(&self, physics_world: &mut PhysicsWorld, input_move: Vec2, input_turn: f32) -> anyhow::Result<()>{
        if let Some((_, body_handle)) = self.inhabited_object
            && let Some(body) = physics_world.bodies.get_mut(body_handle) {
            let force_vec = Self::MOVEMENT_FORCE * input_move;
            body.add_force(force_vec, true);

            let torque_vec = -Self::MOVEMENT_TORQUE * input_turn;
            body.add_torque(torque_vec, true);
        }

        Ok(())
    }
}
