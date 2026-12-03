// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use winit::{event_loop::ActiveEventLoop, keyboard::KeyCode, window::Window};

use crate::{
    assets::AssetManager, clock::Clock, renderer::Renderer, scene::Scene, transform::Transform,
};
use rapier2d::prelude::*;

pub struct Engine {
    pub renderer: Renderer,
    pub asset_manager: AssetManager,

    pub clock: Clock,
    pub scene: Option<Scene>,

    pub window: Arc<Window>,
}

impl Engine {
    pub async fn new(window: Arc<Window>) -> anyhow::Result<Self> {
        let asset_manager = AssetManager::new();

        Ok(Self {
            renderer: Renderer::new(window.clone()).await?,
            asset_manager,
            clock: Clock::new(),
            scene: None,
            window,
        })
    }

    pub fn handle_key(&self, event_loop: &ActiveEventLoop, code: KeyCode, is_pressed: bool) {
        match (code, is_pressed) {
            (KeyCode::Escape, true) => event_loop.exit(),
            _ => {}
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.renderer.resize(width, height)
    }

    fn spawn_physics_objects(&mut self) -> anyhow::Result<()> {
        if let Some(scene) = &mut self.scene {
            let entities: Vec<_> = scene
                .ecs_world
                .query::<(hecs::Entity, (&RigidBodyBuilder, &ColliderBuilder))>()
                .iter()
                .map(|(entity, _)| entity)
                .collect();

            for entity in entities {
                let (body, collider) = scene
                    .ecs_world
                    .remove::<(RigidBodyBuilder, ColliderBuilder)>(entity)?;

                let initial_transform = scene
                    .ecs_world
                    .get::<&Transform>(entity)
                    .map_or(Transform::IDENTITY, |r| (*r).clone());

                scene
                    .ecs_world
                    .insert_one(entity, initial_transform.clone());

                let body = body
                    .translation(initial_transform.position)
                    .rotation(initial_transform.rotation);

                let (body_handle, collider_handle) = scene.physics_world.insert(body, collider);
                scene
                    .ecs_world
                    .insert(entity, (body_handle, collider_handle));
            }
        }

        Ok(())
    }

    fn insert_loaded_sprites(&mut self) -> anyhow::Result<()> {
        if let Some(scene) = &mut self.scene {
            use crate::entity::components;

            let mut cb = hecs::CommandBuffer::new();

            // update any nonloaded sprites to loaded
            for (entity, components::SpriteLoading { filename }) in scene
                .ecs_world
                .query::<(hecs::Entity, &components::SpriteLoading)>()
                .iter()
            {
                // the file has loaded
                if let Some(sprite_file) = self
                    .asset_manager
                    .try_load::<aseprite::AsepriteFile>(filename)
                {
                    let id = self.renderer.sprite_atlas.sprite(
                        Some(filename),
                        &sprite_file,
                        &self.renderer.queue,
                    )?;
                    cb.insert_one(entity, id);
                    cb.remove_one::<components::SpriteLoading>(entity);
                }
            }
            cb.run_on(&mut scene.ecs_world);
        }

        Ok(())
    }

    fn update_physics(&mut self, dt: f32) -> anyhow::Result<()> {
        if let Some(scene) = &mut self.scene {
            scene.physics_world.integration_parameters.dt = dt;
            scene.physics_world.step();

            let mut cb = hecs::CommandBuffer::new();
            for (entity, (body_handle, _)) in scene
                .ecs_world
                .query_mut::<(hecs::Entity, (&mut RigidBodyHandle, &mut Transform))>()
            {
                let Some(body) = scene.physics_world.bodies.get(*body_handle) else {
                    anyhow::bail!("failed to retrieve rigidbody");
                };
                let transform = Transform {
                    position: Vec2::new(body.translation().x, body.translation().y),
                    rotation: body.rotation().angle(),
                };
                cb.insert_one(entity, transform);
            }
            cb.run_on(&mut scene.ecs_world);
        }

        Ok(())
    }

    pub fn update(&mut self) -> anyhow::Result<()> {
        let (time, dt) = self.clock.tick();

        self.spawn_physics_objects()?;
        self.update_physics(dt)?;

        self.renderer.set_time(time);
        if self.scene.is_none() {
            if let Some(scene_template) = self.asset_manager.try_load("test_scene.Scene.ron") {
                self.load_scene_from_template(&scene_template);
            }
        }

        Ok(())
    }

    pub fn render(&mut self) -> anyhow::Result<()> {
        self.window.request_redraw();

        self.insert_loaded_sprites()?;

        if let Some(scene) = &self.scene {
            //self.renderer.set_viewport(&scene.viewport);
            //self.renderer.update_gameobjects(&scene.game_objects)?;
        }

        self.renderer.render()?;
        Ok(())
    }

    pub fn add_component_from_template(
        &mut self,
        component: &crate::assets::ser::Component,
    ) -> anyhow::Result<()> {
        use crate::assets::ser::Component::*;

        use crate::entity::components;

        let Some(Scene {
            ecs_world: _,
            physics_world: _,
            entity_builder: builder,
        }) = &mut self.scene
        else {
            anyhow::bail!("a scene is required to build a component");
        };

        match component {
            Label(str) => {
                builder.add(components::Label(str.clone()));
            }
            Sprite { filename } => {
                // start loading the file
                self.asset_manager
                    .try_load::<aseprite::AsepriteFile>(filename);
                builder.add(components::SpriteLoading {
                    filename: filename.clone(),
                });
            }
            RigidBody(body_type, collider) => {
                let body = RigidBodyBuilder::new(*body_type);
                builder.add(body);
                builder.add(collider.clone());
            }
            Inhabitable => {
                builder.add(components::Inhabitable);
            }
            InitialTransform(transform) => {
                builder.add(transform.clone());
            }

            _ => todo!(),
        }

        Ok(())
    }

    pub fn add_entity_from_template(
        &mut self,
        template: &crate::assets::ser::EntityTemplate,
    ) -> anyhow::Result<hecs::Entity> {
        if self.scene.is_none() {
            anyhow::bail!("a scene is required to add an entity");
        }
        if let Some(_) = template.template {
            anyhow::bail!("template was not resolved at load time");
        }

        // just make sure it's clear
        self.get_scene_mut().unwrap().entity_builder.clear();

        for component in &template.components {
            self.add_component_from_template(component)?;
        }

        let scene = self.get_scene_mut().unwrap();
        Ok(scene.ecs_world.spawn(scene.entity_builder.build()))
    }

    pub fn load_scene_from_template(
        &mut self,
        template: &crate::assets::ser::Scene,
    ) -> anyhow::Result<()> {
        self.scene = Some(Scene {
            ecs_world: hecs::World::new(),
            physics_world: PhysicsWorld::new(),
            entity_builder: hecs::EntityBuilder::new(),
        });

        for entity_template in &template.entities {
            let _ = self.add_entity_from_template(entity_template);
        }

        Ok(())
    }

    pub fn get_scene(&self) -> Option<&Scene> {
        self.scene.as_ref()
    }

    pub fn get_scene_mut(&mut self) -> Option<&mut Scene> {
        self.scene.as_mut()
    }
}
