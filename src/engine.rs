// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use winit::{event_loop::ActiveEventLoop, keyboard::KeyCode, window::Window};

use crate::{
    assets::AssetManager, clock::Clock, renderer::Renderer, scene::Scene, transform::Transform,
};
use rapier2d::prelude::*;

#[derive(Default)]
struct MouseState {
    position: Vec2,
    lmb_is_pressed: bool,
    lmb_was_pressed: bool,
    lmb_was_released: bool,
    rmb_is_pressed: bool,
    rmb_was_pressed: bool,
    rmb_was_released: bool,
}

pub struct Engine {
    pub renderer: Renderer,
    pub asset_manager: AssetManager,

    pub clock: Clock,
    pub scene: Option<Scene>,

    mouse_state: MouseState,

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
            mouse_state: MouseState::default(),
            window,
        })
    }

    pub fn handle_key(&mut self, event_loop: &ActiveEventLoop, code: KeyCode, is_pressed: bool) {
        match (code, is_pressed) {
            (KeyCode::Escape, true) => event_loop.exit(),
            _ => {}
        }
    }

    pub fn handle_mouse(&mut self, button: winit::event::MouseButton, is_pressed: bool) {
        if button == winit::event::MouseButton::Left {
            if self.mouse_state.lmb_is_pressed ^ is_pressed {
                self.mouse_state.lmb_is_pressed = !self.mouse_state.lmb_is_pressed;
                if is_pressed {
                    self.mouse_state.lmb_was_pressed = true;
                } else {
                    self.mouse_state.lmb_was_released = true;
                }
            }
        }
        if button == winit::event::MouseButton::Right {
            if self.mouse_state.rmb_is_pressed ^ is_pressed {
                self.mouse_state.rmb_is_pressed = !self.mouse_state.rmb_is_pressed;
                if is_pressed {
                    self.mouse_state.rmb_was_pressed = true;
                } else {
                    self.mouse_state.rmb_was_released = true;
                }
            }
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
                log::info!("spawning phyics object");
                let (body, collider) = scene
                    .ecs_world
                    .remove::<(RigidBodyBuilder, ColliderBuilder)>(entity)?;

                let initial_transform = scene
                    .ecs_world
                    .get::<&Transform>(entity)
                    .map_or(Transform::IDENTITY, |r| (*r).clone());

                scene
                    .ecs_world
                    .insert_one(entity, initial_transform.clone())?;

                let body = body
                    .translation(initial_transform.position)
                    .rotation(initial_transform.rotation);

                let (body_handle, collider_handle) = scene.physics_world.insert(body, collider);
                scene
                    .ecs_world
                    .insert(entity, (body_handle, collider_handle))?;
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
                self.load_scene_from_template(&scene_template)?;
            }
        }

        Ok(())
    }

    pub fn render(&mut self) -> anyhow::Result<()> {
        self.window.request_redraw();

        self.insert_loaded_sprites()?;

        if let Some(scene) = &self.scene {
            self.renderer.set_viewport(&crate::viewport::Viewport {
                center: Vec2::new(512.0, 512.0),
                width: 256.0,
            });
            self.renderer.update_entities(&scene.ecs_world)?;
        }

        self.renderer.render()?;
        Ok(())
    }

    fn ensure_component<T: Default + Send + Sync + 'static>(
        world: &mut hecs::World,
        entity: hecs::Entity,
    ) -> Result<hecs::RefMut<'_, T>, hecs::ComponentError> {
        if world.get::<&mut T>(entity).is_err() {
            world.insert_one(entity, T::default())?;
        }

        world.get::<&mut T>(entity)
    }

    pub fn add_component_from_template(
        &mut self,
        entity: hecs::Entity,
        component: &crate::assets::ser::Component,
    ) -> anyhow::Result<()> {
        use crate::assets::ser::Component::*;

        use crate::entity::components;

        let Some(Scene {
            ecs_world,
            physics_world: _,
        }) = &mut self.scene
        else {
            anyhow::bail!("a scene is required to build a component");
        };

        match component {
            Label(str) => {
                ecs_world.insert_one(entity, components::Label(str.clone()))?;
            }
            Sprite { filename } => {
                // start loading the file
                self.asset_manager
                    .try_load::<aseprite::AsepriteFile>(filename);
                ecs_world.insert_one(
                    entity,
                    components::SpriteLoading {
                        filename: filename.clone(),
                    },
                )?;
            }

            CollisionShape(shape) => {
                Self::ensure_component::<ColliderBuilder>(ecs_world, entity)?.shape =
                    SharedShape::from(shape.clone());
            }
            RigidBodyType(body_type) => {
                Self::ensure_component::<RigidBodyBuilder>(ecs_world, entity)?.body_type =
                    body_type.clone();
            }
            Friction(friction) => {
                Self::ensure_component::<ColliderBuilder>(ecs_world, entity)?.friction = *friction;
            }
            Bounciness(bounciness) => {
                Self::ensure_component::<ColliderBuilder>(ecs_world, entity)?.restitution =
                    *bounciness;
            }
            Density(density) => {
                Self::ensure_component::<ColliderBuilder>(ecs_world, entity)?.mass_properties =
                    ColliderMassProps::Density(*density);
            }
            Damping { linear, angular } => {
                Self::ensure_component::<RigidBodyBuilder>(ecs_world, entity)?.linear_damping =
                    *linear;
                Self::ensure_component::<RigidBodyBuilder>(ecs_world, entity)?.angular_damping =
                    *angular;
            }

            Inhabitable => {
                ecs_world.insert_one(entity, components::Inhabitable)?;
            }
            InitialTransform(transform) => {
                ecs_world.insert_one(entity, transform.clone())?;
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
        if template.templates.len() > 0 {
            anyhow::bail!("template was not resolved at load time");
        }

        let entity = self.get_scene_mut().unwrap().ecs_world.spawn(());

        for component in &template.components {
            self.add_component_from_template(entity, component)?;
        }

        Ok(entity)
    }

    pub fn load_scene_from_template(
        &mut self,
        template: &crate::assets::ser::Scene,
    ) -> anyhow::Result<()> {
        self.scene = Some(Scene {
            ecs_world: hecs::World::new(),
            physics_world: PhysicsWorld::new(),
        });

        self.get_scene_mut().unwrap().physics_world.gravity = Vec2 { x: 0.0, y: 10.0 };

        for entity_template in &template.entities {
            self.add_entity_from_template(entity_template)?;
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
