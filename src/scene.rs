// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;

use rapier2d::prelude::*;
use crate::entity::components;

pub struct Scene {
    pub ecs_world: hecs::World,
    pub labeled_entities: HashMap<String, hecs::Entity>,
    pub collider_entities: HashMap<ColliderHandle, hecs::Entity>,
    pub physics_world: PhysicsWorld,
}

impl Scene {
    pub fn get_entity_by_label(&mut self, label: &str) -> Option<hecs::Entity> {
        if self.labeled_entities.contains_key(label) {
            return self.labeled_entities.get(label).cloned();
        }

        let entity = self.ecs_world
            .query::<(hecs::Entity, &components::Label)>()
            .iter().find_map(|(entity, l)| (l.0 == label).then_some(entity))?;

        self.labeled_entities.insert(label.to_string(), entity);

        Some(entity)
    }
}
