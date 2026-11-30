// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use winit::{event_loop::ActiveEventLoop, keyboard::KeyCode, window::Window};

use crate::{assets::AssetManager, clock::Clock, renderer::Renderer, scene::Scene};

use rapier2d::prelude::*;

pub struct Engine {
    pub renderer: Renderer,
    pub asset_manager: AssetManager,

    pub physics_world: PhysicsWorld,
    pub ball_body_handle: RigidBodyHandle,

    pub clock: Clock,
    pub scene: Option<Scene>,

    pub window: Arc<Window>,
}

impl Engine {
    pub async fn new(window: Arc<Window>) -> anyhow::Result<Self> {
        let asset_manager = AssetManager::new();

        let mut physics_world = PhysicsWorld::new();

        physics_world.gravity = Vec2 { x: 0.0, y: -5.0 };

        physics_world.insert_collider(
            ColliderBuilder::cuboid(1024.0, 16.0)
                .translation(Vec2 { x: 512.0, y: 488.0 })
                .restitution(1.0),
            None,
        );

        let (ball_body_handle, _) = physics_world.insert(
            RigidBodyBuilder::dynamic().translation(Vector::new(512.0, 576.0)),
            ColliderBuilder::ball(8.0).restitution(1.0),
        );

        Ok(Self {
            renderer: Renderer::new(window.clone()).await?,
            asset_manager,
            physics_world,
            ball_body_handle,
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

    pub fn update(&mut self) -> anyhow::Result<()> {
        let (time, dt) = self.clock.tick();

        self.renderer.set_time(time);
        if self.scene.is_none() {
            if let Some(scene_template) = self.asset_manager.try_load("test_scene.ron") {
                self.scene = Some(Scene::from_template(self, &scene_template)?);
            }
        }

        self.physics_world.integration_parameters.dt = dt;
        self.physics_world.step();

        if let Some(scene) = &mut self.scene {
            scene.game_objects[0].transform.position =
                self.physics_world.bodies[self.ball_body_handle].translation();
        }

        Ok(())
    }

    pub fn render(&mut self) -> anyhow::Result<()> {
        self.window.request_redraw();

        if let Some(scene) = &self.scene {
            self.renderer.set_viewport(&scene.viewport);
            self.renderer.update_gameobjects(&scene.game_objects)?;
        }

        self.renderer.render()?;
        Ok(())
    }
}
